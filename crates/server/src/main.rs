//! Server entry point; configuration comes from environment variables.

use std::env;
use std::error::Error;
use std::future::IntoFuture;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use fachverfahren_rules::{Catalog, Ruleset};
use fachverfahren_server::{
    AuditLog, CaseStore, Evaluator, MCP_PATH, Registers, ServiceCatalog, Services, app,
    approval_app,
};

/// Address to listen on, e.g. `127.0.0.1:8750`.
const LISTEN_VARIABLE: &str = "FACHVERFAHREN_LISTEN";
const DEFAULT_LISTEN: &str = "127.0.0.1:8750";
/// Directory whose `*.yaml` files, at any depth, are the rulesets.
const RULESETS_VARIABLE: &str = "FACHVERFAHREN_RULESETS";
const DEFAULT_RULESETS: &str = "verfahren";
/// Directory with the semantic model and the registers bound to it.
const MODEL_VARIABLE: &str = "FACHVERFAHREN_MODEL";
const DEFAULT_MODEL: &str = "model";
/// Database file for cases; created if it does not exist.
const DATABASE_VARIABLE: &str = "FACHVERFAHREN_DATABASE";
const DEFAULT_DATABASE: &str = "fachverfahren.db";
/// Log of all tool calls; created if it does not exist.
const LOG_VARIABLE: &str = "FACHVERFAHREN_LOG";
const DEFAULT_LOG: &str = "protokoll.jsonl";
/// Address of the approval page. Citizens open it in their own browser, so
/// unlike the MCP endpoint it is reachable from the network.
const APPROVAL_LISTEN_VARIABLE: &str = "FACHVERFAHREN_APPROVAL_LISTEN";
const DEFAULT_APPROVAL_LISTEN: &str = "0.0.0.0:8770";
/// The same address as citizens reach it, e.g. `http://192.0.2.1:8770`.
const APPROVAL_URL_VARIABLE: &str = "FACHVERFAHREN_APPROVAL_URL";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let address = address(LISTEN_VARIABLE, DEFAULT_LISTEN)?;
    let approval_address = self::address(APPROVAL_LISTEN_VARIABLE, DEFAULT_APPROVAL_LISTEN)?;
    let approval_url = env::var(APPROVAL_URL_VARIABLE)
        .unwrap_or_else(|_| format!("http://127.0.0.1:{}", approval_address.port()));
    let rulesets = env::var_os(RULESETS_VARIABLE).unwrap_or_else(|| DEFAULT_RULESETS.into());
    let rulesets = load_rulesets(Path::new(&rulesets))?;
    let model = env::var_os(MODEL_VARIABLE).unwrap_or_else(|| DEFAULT_MODEL.into());
    let registers = load_registers(Path::new(&model), &rulesets)?;
    let database = env::var_os(DATABASE_VARIABLE).unwrap_or_else(|| DEFAULT_DATABASE.into());
    let store = CaseStore::open(Path::new(&database))?;
    let log = env::var_os(LOG_VARIABLE).unwrap_or_else(|| DEFAULT_LOG.into());
    let log = Path::new(&log);
    let audit = AuditLog::open(log)
        .map_err(|error| format!("{LOG_VARIABLE}={}: {error}", log.display()))?;
    let services = Services {
        audit: Arc::new(audit),
        today: || chrono::Local::now().date_naive(),
        now: chrono::Utc::now,
        evaluator: Arc::new(Evaluator::new(
            ServiceCatalog::new(rulesets),
            store,
            registers,
        )),
        approval_url: approval_url.trim_end_matches('/').into(),
    };

    let listener = tokio::net::TcpListener::bind(address).await?;
    eprintln!("listening on http://{}{MCP_PATH}", listener.local_addr()?);
    let approval_listener = tokio::net::TcpListener::bind(approval_address).await?;
    eprintln!("approval page at {approval_url}/");
    let approval = axum::serve(approval_listener, approval_app(services.clone()))
        .with_graceful_shutdown(shutdown_requested());
    let mcp = axum::serve(listener, app(services)).with_graceful_shutdown(shutdown_requested());
    tokio::try_join!(mcp.into_future(), approval.into_future())?;
    Ok(())
}

fn address(variable: &str, default: &str) -> Result<SocketAddr, String> {
    let address = env::var(variable).unwrap_or_else(|_| default.to_owned());
    let parsed = address.parse();
    parsed.map_err(|error| format!("{variable}={address}: {error}"))
}

/// Loads and tests all rulesets. A faulty one is reported and left out;
/// without any usable one, the server does not start.
fn load_rulesets(directory: &Path) -> Result<Vec<Ruleset>, Box<dyn Error>> {
    let place = format!("{RULESETS_VARIABLE}={}", directory.display());
    let catalog = Catalog::load(directory).map_err(|error| format!("{place}: {error}"))?;
    for (path, error) in &catalog.refused {
        eprintln!("refused {}: {error}", path.display());
    }
    for ruleset in &catalog.rulesets {
        let tests = ruleset.passed_tests;
        eprintln!("loaded {}, {tests} test cases passed", ruleset.version());
    }
    if catalog.rulesets.is_empty() {
        return Err(format!("{place}: no usable ruleset").into());
    }
    Ok(catalog.rulesets)
}

/// Loads the registers. One that is missing is reported and left out: the
/// server then asks for what it could have looked up.
fn load_registers(directory: &Path, rulesets: &[Ruleset]) -> Result<Registers, Box<dyn Error>> {
    let place = format!("{MODEL_VARIABLE}={}", directory.display());
    let registers = Registers::load(directory).map_err(|error| format!("{place}: {error}"))?;
    for (path, error) in &registers.refused {
        eprintln!("refused {}: {error}", path.display());
    }
    for (title, objects) in registers.overview() {
        eprintln!("loaded {title}, {objects} objects");
    }
    for ruleset in rulesets {
        let checked = registers.check(ruleset);
        checked.map_err(|error| format!("{place}: {}: {error}", ruleset.version()))?;
    }
    Ok(registers)
}

async fn shutdown_requested() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("cannot listen for the interrupt signal: {error}");
        // Without the signal there is nothing to wait for; keep serving.
        std::future::pending::<()>().await;
    }
}
