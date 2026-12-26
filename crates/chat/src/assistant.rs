//! One step of a conversation: ask the model, run the tools it calls.

use serde::Serialize;
use serde_json::{Value, json};

use crate::http_client::{HttpError, post_json};

const PROTOCOL_VERSION: &str = "2025-06-18";
const TEMPERATURE: f64 = 0.7;
const MAX_ANSWER_TOKENS: u32 = 3_000;

const MAX_CODE_LENGTH: usize = 64;

/// Tells the MCP server which service the person chose on the page.
const CHOSEN_SERVICE: &str = "fachverfahren/chosen-service";

const ROLE: &str = "Du bist der Assistent einer Behörde. \
Antworte kurz und auf Deutsch. ";

/// Where the model and the MCP server are found.
#[derive(Debug, Clone)]
pub struct Assistant {
    /// Base address of an OpenAI-compatible interface, ending in `/v1`.
    pub model_url: String,
    /// The name of the model.
    pub model: String,
    /// The address of the MCP server.
    pub mcp_url: String,
}

/// Why a step failed.
#[derive(Debug, thiserror::Error)]
pub enum StepError {
    /// The model or the server could not be reached.
    #[error(transparent)]
    Http(#[from] HttpError),
    /// The MCP server refused a request.
    #[error("the MCP server refused {method}: {error}")]
    Mcp {
        /// The method.
        method: &'static str,
        /// The error it sent.
        error: Value,
    },
    /// The MCP server does not know the code.
    #[error("Der Code ist falsch")]
    WrongCode,
    /// The model's answer lacks the expected parts.
    #[error("the model sent an answer without a message")]
    NoMessage,
}

/// A tool call with its answer.
#[derive(Debug, Serialize)]
pub struct ToolCall {
    name: String,
    /// As the model wrote them; text if they are not valid JSON.
    arguments: Value,
    failed: bool,
    answer: Value,
}

/// A procedure the MCP server offers.
#[derive(Debug, Serialize)]
pub struct Service {
    id: String,
    name: String,
    /// Questions to begin with.
    examples: Vec<String>,
}

/// What one step added to the conversation.
#[derive(Debug, Serialize)]
pub struct Step {
    /// New messages, to be sent along with the next step.
    messages: Vec<Value>,
    /// The tools called in this step; if there are none, the turn is over.
    calls: Vec<ToolCall>,
}

impl Assistant {
    /// Lists the procedures the MCP server offers.
    ///
    /// # Errors
    ///
    /// Returns a [`StepError`] if the MCP server fails.
    pub async fn services(&self) -> Result<Vec<Service>, StepError> {
        let arguments = json!({"entity": "service"});
        let found = self.entity("find_records", arguments).await?;
        let mut services = Vec::new();
        for record in list_at(&found, "/records") {
            let id = text_at(record, "/id").to_owned();
            let arguments = json!({"entity": "service", "id": id});
            let service = self.entity("explain_entity", arguments).await?;
            let examples = list_at(&service, "/examples").iter();
            services.push(Service {
                name: match text_at(&service, "/name") {
                    "" => id.clone(),
                    name => name.to_owned(),
                },
                examples: examples
                    .filter_map(|one| Some(one.as_str()?.to_owned()))
                    .collect(),
                id,
            });
        }
        Ok(services)
    }

    /// Lists the tools the MCP server offers somebody with this code.
    ///
    /// # Errors
    ///
    /// Returns a [`StepError`] if the MCP server fails.
    pub async fn tools(&self, code: Option<&str>) -> Result<Vec<Value>, StepError> {
        let listed = self.mcp("tools/list", json!({}), code).await?;
        Ok(list_at(&listed, "/tools").to_vec())
    }

    /// The wording of a provision, or `None` if the server does not have it.
    ///
    /// # Errors
    ///
    /// Returns a [`StepError`] if the MCP server fails.
    pub async fn law(&self, service: &str, legal_ref: &str) -> Result<Option<String>, StepError> {
        let id = format!("{service}/{legal_ref}");
        let arguments = json!({"entity": "provision", "id": id});
        let found = self.entity("explain_entity", arguments).await?;
        let text = text_at(&found, "/answer_text");
        Ok((!text.is_empty()).then(|| text.to_owned()))
    }

    async fn entity(&self, tool: &str, arguments: Value) -> Result<Value, StepError> {
        let params = json!({"name": tool, "arguments": arguments});
        let result = self.mcp("tools/call", params, None).await?;
        let answer = result.get("structuredContent");
        Ok(answer.cloned().unwrap_or(Value::Null))
    }

    /// Asks the model once and runs the tools it calls.
    ///
    /// # Errors
    ///
    /// Returns a [`StepError`] if the model or the MCP server fails.
    pub async fn step(
        &self,
        conversation: &[Value],
        code: Option<&str>,
        service: Option<&str>,
    ) -> Result<Step, StepError> {
        let client = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "fachverfahren-chat", "version": env!("CARGO_PKG_VERSION")},
        });
        let server = self.mcp("initialize", client, code).await?;
        let instructions = text_at(&server, "/instructions");
        let tools = self.mcp("tools/list", json!({}), code).await?;

        let chosen = service.map(chosen).unwrap_or_default();
        let system = format!("{ROLE}{chosen}{instructions}");
        let mut messages = vec![json!({"role": "system", "content": system})];
        messages.extend_from_slice(conversation);
        let answer = self.ask_model(&messages, &tools).await?;
        let message = answer
            .pointer("/choices/0/message")
            .ok_or(StepError::NoMessage)?;
        let requested = message
            .get("tool_calls")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut reply = json!({"role": "assistant", "content": text_at(message, "/content")});
        if !requested.is_empty()
            && let Some(reply) = reply.as_object_mut()
        {
            reply.insert("tool_calls".to_owned(), json!(requested));
        }
        let mut step = Step {
            messages: vec![reply],
            calls: Vec::new(),
        };
        for request in &requested {
            let call = self.run_tool(request, code, service).await?;
            step.messages.push(json!({
                "role": "tool",
                "tool_call_id": text_at(request, "/id"),
                "content": call.answer.to_string(),
            }));
            step.calls.push(call);
        }
        Ok(step)
    }

    async fn ask_model(&self, messages: &[Value], tools: &Value) -> Result<Value, StepError> {
        let functions: Vec<Value> = tools
            .get("tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|tool| {
                json!({"type": "function", "function": {
                    "name": tool.get("name"),
                    "description": tool.get("description"),
                    "parameters": tool.get("inputSchema"),
                }})
            })
            .collect();
        let body = json!({
            "model": self.model,
            "messages": messages,
            "tools": functions,
            "temperature": TEMPERATURE,
            "max_tokens": MAX_ANSWER_TOKENS,
            "chat_template_kwargs": {"enable_thinking": false},
        });
        let url = format!("{}/chat/completions", self.model_url.trim_end_matches('/'));
        Ok(post_json(&url, &[], &body).await?)
    }

    async fn run_tool(
        &self,
        request: &Value,
        code: Option<&str>,
        service: Option<&str>,
    ) -> Result<ToolCall, StepError> {
        let name = text_at(request, "/function/name").to_owned();
        let written = text_at(request, "/function/arguments");
        let Ok(arguments) = serde_json::from_str::<Value>(written) else {
            return Ok(ToolCall {
                name,
                arguments: json!(written),
                failed: true,
                answer: json!({"error": "invalid_format", "hint": "Die Argumente sind kein gültiges JSON."}),
            });
        };
        let mut params = json!({"name": name, "arguments": arguments});
        // The server need not ask which service is meant.
        if let (Some(service), Some(params)) = (service, params.as_object_mut()) {
            params.insert("_meta".to_owned(), json!({CHOSEN_SERVICE: service}));
        }
        let (failed, answer) = match self.mcp("tools/call", params, code).await {
            Ok(result) => (
                result.get("isError") == Some(&json!(true)),
                result.get("structuredContent").cloned().unwrap_or(result),
            ),
            // An unknown tool is the model's mistake; it must learn about it.
            Err(StepError::Mcp { error, .. }) => (true, error),
            Err(error) => return Err(error),
        };
        Ok(ToolCall {
            name,
            arguments,
            failed,
            answer,
        })
    }

    async fn mcp(
        &self,
        method: &'static str,
        params: Value,
        code: Option<&str>,
    ) -> Result<Value, StepError> {
        let version = format!("MCP-Protocol-Version: {PROTOCOL_VERSION}");
        let mut headers = vec!["Accept: application/json, text/event-stream", &version];
        let authorization;
        if let Some(code) = code {
            // Line breaks in the code would add headers of their own.
            let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
            if code.is_empty() || code.len() > MAX_CODE_LENGTH || !code.chars().all(is_plain) {
                return Err(StepError::WrongCode);
            }
            authorization = format!("Authorization: Bearer {code}");
            headers.push(&authorization);
        }
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let answer = match post_json(&self.mcp_url, &headers, &body).await {
            Err(HttpError::Status { status, .. }) if status.contains(" 401 ") => {
                return Err(StepError::WrongCode);
            }
            other => other?,
        };
        match (answer.get("result"), answer.get("error")) {
            (Some(result), _) => Ok(result.clone()),
            (None, error) => Err(StepError::Mcp {
                method,
                error: error.cloned().unwrap_or(Value::Null),
            }),
        }
    }
}

/// Tells the model which procedure the person has chosen on the page. Cases of
/// other procedures must stay accessible, so it is only the default.
fn chosen(service: &str) -> String {
    format!(
        "Die Person hat auf der Seite das Fachverfahren {service} gewählt; darauf beziehen sich ihre \
         Fragen, solange sie nichts anderes sagt. "
    )
}

/// The list at a JSON pointer, or an empty list.
fn list_at<'a>(value: &'a Value, pointer: &str) -> &'a [Value] {
    let list = value.pointer(pointer).and_then(Value::as_array);
    list.map(Vec::as_slice).unwrap_or_default()
}

/// The text at a JSON pointer, or an empty text.
fn text_at<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
}
