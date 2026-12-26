//! The MCP layer: lists the tools and dispatches calls.

use axum::http::request::Parts;
use rmcp::model::{
    CallToolRequestMethod, CallToolRequestParams, CallToolResponse, CallToolResult, DiscoverResult,
    Implementation, InitializeRequestParams, InitializeResult, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};

use crate::Services;
use crate::caller::Caller;
use crate::tools::{calculate, calculate_date, cases, entities, evaluate, propose};

const SERVER_NAME: &str = "fachverfahren-mcp";

const INSTRUCTIONS: &str = "Du vermittelst zwischen einer Person und diesem Server. \
Du rechnest, deutest und entscheidest nicht selbst. \
Gib Angaben der Person im Wortlaut weiter und Antworten des Servers mit unveränderten Zahlen und Daten.";

/// Metadata of a call: the service the person chose themselves on a page.
const CHOSEN_SERVICE: &str = "fachverfahren/chosen-service";

#[derive(Clone)]
pub(crate) struct McpServer {
    services: Services,
}

impl McpServer {
    pub(crate) fn new(services: Services) -> Self {
        Self { services }
    }

    fn tools(&self, caller: Caller) -> Vec<Tool> {
        let reading = || ToolAnnotations::new().read_only(true).open_world(false);
        let writing = || {
            ToolAnnotations::new()
                .read_only(false)
                .destructive(false)
                .open_world(false)
        };
        let services = &self.services.evaluator.services;
        let today = (self.services.today)();
        let mut tools = vec![
            evaluate::definition(services, caller).with_annotations(writing()),
            calculate::definition().with_annotations(reading()),
            calculate_date::definition().with_annotations(reading()),
        ];
        for tool in entities::definitions(services, caller, today) {
            tools.push(tool.with_annotations(reading()));
        }
        if caller != Caller::Anonymous {
            tools.push(cases::definition().with_annotations(reading()));
        }
        if caller == Caller::Citizen {
            tools.push(propose::definition().with_annotations(writing()));
        }
        tools
    }

    fn config(&self, caller: Caller) -> ServerConfig {
        let instructions = format!("{INSTRUCTIONS} {}", caller.instructions());
        self.get_info().with_instructions(instructions)
    }
}

/// The caller established by [`crate::caller::identify`]. Whoever got here
/// without it has no rights beyond those of an anonymous caller.
fn caller(context: &RequestContext<RoleServer>) -> Caller {
    let parts = context.extensions.get::<Parts>();
    let caller = parts.and_then(|parts| parts.extensions.get::<Caller>());
    caller.copied().unwrap_or(Caller::Anonymous)
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        context.peer.set_peer_info(request.clone());
        let mut result = self.negotiate_initialize(&request)?;
        result.instructions = self.config(caller(&context)).instructions;
        Ok(result)
    }

    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        let versions = self.supported_protocol_versions().into_owned();
        let config = self.config(caller(&context));
        Ok(DiscoverResult::from_server_info(versions, config))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = self.tools(caller(&context));
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let caller = caller(&context);
        let input = request.arguments.unwrap_or_default();
        let arguments = input.clone();
        let today = (self.services.today)();
        let services = &self.services.evaluator.services;
        let outcome = match request.name.as_ref() {
            calculate::NAME => calculate::call(input),
            calculate_date::NAME => calculate_date::call(input, today),
            entities::LIST => Ok(entities::list(caller)),
            entities::DESCRIBE => entities::describe(input, services, caller, today),
            entities::EXPLAIN => entities::explain(input, services, today),
            entities::FIND if cases::are_meant(&input) => {
                cases::find(input, &self.services, caller, today)
            }
            cases::GET => cases::get(input, &self.services, caller, today),
            entities::FIND => entities::find(input, services, today),
            evaluate::NAME => {
                let chosen = context.meta.get(CHOSEN_SERVICE).and_then(Value::as_str);
                evaluate::call(input, &self.services, caller, today, chosen)
            }
            propose::NAME => propose::call(input, &self.services, caller, today),
            _ => return Err(ErrorData::method_not_found::<CallToolRequestMethod>()),
        };
        let (failed, answer) = match outcome {
            Ok(answer) => (false, answer),
            Err(error) => (true, json!(error)),
        };
        let now = (self.services.now)();
        self.services
            .audit
            .record(now, caller, &request.name, &arguments, &answer);
        let result = if failed {
            CallToolResult::structured_error(answer)
        } else {
            CallToolResult::structured(answer)
        };
        Ok(result.into())
    }
}
