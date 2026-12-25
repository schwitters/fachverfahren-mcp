//! Entry point of the chat page; configuration comes from the environment.

use std::env;
use std::error::Error;
use std::net::SocketAddr;

use fachverfahren_chat::{Assistant, app};

/// Address of an OpenAI-compatible interface, e.g. `http://localhost:8080/v1`.
const MODEL_URL_VARIABLE: &str = "CHAT_MODEL_URL";
const MODEL_VARIABLE: &str = "CHAT_MODEL";
const DEFAULT_MODEL: &str = "gemma-4-12b-qat";
const MCP_URL_VARIABLE: &str = "CHAT_MCP_URL";
const DEFAULT_MCP_URL: &str = "http://127.0.0.1:8750/mcp";
const LISTEN_VARIABLE: &str = "CHAT_LISTEN";
/// Reachable from the local network, so that others can try it out.
const DEFAULT_LISTEN: &str = "0.0.0.0:8760";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let setting = |name: &str, default: &str| env::var(name).unwrap_or_else(|_| default.to_owned());
    let assistant = Assistant {
        model_url: env::var(MODEL_URL_VARIABLE)
            .map_err(|_| format!("set {MODEL_URL_VARIABLE}, e.g. http://localhost:8080/v1"))?,
        model: setting(MODEL_VARIABLE, DEFAULT_MODEL),
        mcp_url: setting(MCP_URL_VARIABLE, DEFAULT_MCP_URL),
    };
    let listen = setting(LISTEN_VARIABLE, DEFAULT_LISTEN);
    let address: SocketAddr = listen
        .parse()
        .map_err(|error| format!("{LISTEN_VARIABLE}={listen}: {error}"))?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    eprintln!("open http://{}/", listener.local_addr()?);
    axum::serve(listener, app(assistant)).await?;
    Ok(())
}
