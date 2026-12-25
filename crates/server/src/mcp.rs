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
use crate::tools::{calculate, calculate_date, entities, evaluate};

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
        let reading = || ToolAnnotations::new().read_only(true).open_world(false);
        let evaluation = ToolAnnotations::new()
            .read_only(false)
            .destructive(false)
            .open_world(false);
        let services = &self.services.evaluator.services;
        let today = (self.services.today)();
        let mut tools = vec![
            evaluate::definition(services).with_annotations(evaluation),
            calculate::definition().with_annotations(reading()),
            calculate_date::definition().with_annotations(reading()),
        ];
        for tool in entities::definitions(services, today) {
            tools.push(tool.with_annotations(reading()));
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
        let services = &self.services.evaluator.services;
        let outcome = match request.name.as_ref() {
            calculate::NAME => calculate::call(input),
            calculate_date::NAME => calculate_date::call(input, today),
            entities::LIST => Ok(entities::list()),
            entities::DESCRIBE => entities::describe(input, services, today),
            entities::EXPLAIN => entities::explain(input, services, today),
            entities::FIND => entities::find(input, services, today),
            evaluate::NAME => evaluate::call(input, &self.services, today),
            _ => return Err(ErrorData::method_not_found::<CallToolRequestMethod>()),
        };
        let result = match outcome {
            Ok(answer) => CallToolResult::structured(answer),
            Err(error) => CallToolResult::structured_error(json!(error)),
        };
        Ok(result.into())
    }
}
