//! The MCP layer: lists the tools and dispatches calls.

use rmcp::model::{
    CallToolRequestMethod, CallToolRequestParams, CallToolResponse, CallToolResult, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::json;

use crate::Services;
use crate::tools::{calculate, calculate_date, evaluate};

const SERVER_NAME: &str = "fachverfahren-mcp";

const INSTRUCTIONS: &str = "Du vermittelst zwischen einer Person und diesem Server. \
Du rechnest, deutest und entscheidest nicht selbst. \
Gib Angaben der Person im Wortlaut weiter und Antworten des Servers mit unveränderten Zahlen und Daten.";

#[derive(Clone)]
pub(crate) struct McpServer {
    services: Services,
}

impl McpServer {
    pub(crate) fn new(services: Services) -> Self {
        Self { services }
    }

    fn tools(&self) -> Vec<Tool> {
        let calculation = || ToolAnnotations::new().read_only(true).open_world(false);
        let mut tools = vec![
            calculate::definition().with_annotations(calculation()),
            calculate_date::definition().with_annotations(calculation()),
        ];
        if let Some(evaluator) = &self.services.evaluator {
            let annotations = ToolAnnotations::new()
                .read_only(false)
                .destructive(false)
                .open_world(false);
            tools.push(evaluate::definition(&evaluator.script).with_annotations(annotations));
        }
        tools
    }
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let input = request.arguments.unwrap_or_default();
        let today = (self.services.today)();
        let outcome = match (request.name.as_ref(), &self.services.evaluator) {
            (calculate::NAME, _) => calculate::call(input),
            (calculate_date::NAME, _) => calculate_date::call(input, today),
            (evaluate::NAME, Some(evaluator)) => evaluate::call(input, evaluator, today),
            _ => return Err(ErrorData::method_not_found::<CallToolRequestMethod>()),
        };
        let result = match outcome {
            Ok(answer) => CallToolResult::structured(answer),
            Err(error) => CallToolResult::structured_error(json!(error)),
        };
        Ok(result.into())
    }
}
