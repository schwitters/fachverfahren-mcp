//! Server entry point; configuration comes from environment variables.

use std::env;
use std::error::Error;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use fachverfahren_server::{MCP_PATH, Script, ScriptedEvaluator, Services, app};

/// Address to listen on, e.g. `127.0.0.1:8750`.
const LISTEN_VARIABLE: &str = "FACHVERFAHREN_LISTEN";
const DEFAULT_LISTEN: &str = "127.0.0.1:8750";
/// Optional path of a script with fixed answers for `evaluate`.
const SCRIPT_VARIABLE: &str = "FACHVERFAHREN_EVALUATE_SCRIPT";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let listen = env::var(LISTEN_VARIABLE).unwrap_or_else(|_| DEFAULT_LISTEN.to_owned());
    let address: SocketAddr = listen
        .parse()
        .map_err(|error| format!("{LISTEN_VARIABLE}={listen}: {error}"))?;
    let evaluator = match env::var_os(SCRIPT_VARIABLE) {
        Some(path) => Some(Arc::new(ScriptedEvaluator::new(Script::load(Path::new(
            &path,
        ))?))),
        None => None,
    };
    let services = Services {
        today: || chrono::Local::now().date_naive(),
        evaluator,
    };

    let listener = tokio::net::TcpListener::bind(address).await?;
    eprintln!("listening on http://{}{MCP_PATH}", listener.local_addr()?);
    axum::serve(listener, app(services))
        .with_graceful_shutdown(shutdown_requested())
        .await?;
    Ok(())
}

async fn shutdown_requested() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("cannot listen for the interrupt signal: {error}");
        // Without the signal there is nothing to wait for; keep serving.
        std::future::pending::<()>().await;
    }
}
