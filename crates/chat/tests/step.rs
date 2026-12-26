//! The chat server between an invented model and an invented MCP server.

#![cfg(test)]

use std::path::Path;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use fachverfahren_chat::{Assistant, app};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn serve(router: Router) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, router).await });
    port
}

/// Calls a tool first and repeats the tool's answer afterwards.
async fn model(Json(request): Json<Value>) -> Json<Value> {
    let last = request["messages"].as_array().unwrap().last().unwrap();
    let message = if last["role"] == "tool" {
        json!({"content": last["content"]})
    } else {
        assert_eq!(request["tools"][0]["function"]["name"], "add");
        let system = request["messages"][0]["content"].as_str().unwrap();
        assert!(system.ends_with("Nur vermitteln."));
        assert_eq!(last["content"] == "chosen", system.contains("amt.gebuehr"));
        let call = json!({"name": last["content"], "arguments": "{\"a\": 1}"});
        json!({"content": null, "tool_calls": [{"id": "x", "function": call}]})
    };
    Json(json!({"choices": [{"message": message}]}))
}

async fn mcp(headers: HeaderMap, Json(request): Json<Value>) -> Response {
    let code = headers
        .get("authorization")
        .map(|value| value.to_str().unwrap());
    if code.is_some_and(|code| code != "Bearer gut") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let result = match request["method"].as_str().unwrap() {
        "initialize" => json!({"instructions": "Nur vermitteln."}),
        "tools/list" => json!({"tools": [{"name": "add", "description": "", "inputSchema": {}}]}),
        _ if request["params"]["name"] == "find_records" => {
            json!({"structuredContent": {"records": [{"id": "amt.gebuehr"}, {"id": "amt.steuer"}]}})
        }
        _ if request["params"]["arguments"]["id"] == "amt.gebuehr" => {
            json!({"structuredContent": {"name": "Gebühr", "examples": ["Was kostet es?"]}})
        }
        _ if request["params"]["arguments"]["id"] == "amt.gebuehr/§ 4 Abs. 1" => {
            json!({"structuredContent": {"answer_text": "Der Wortlaut."}})
        }
        _ if request["params"]["name"] == "explain_entity" => json!({"structuredContent": {}}),
        _ if request["params"]["name"] == "add" => {
            json!({"isError": false, "structuredContent": {"sum": request["params"]["arguments"]["a"]}})
        }
        _ if request["params"]["name"] == "chosen" => {
            json!({"isError": false, "structuredContent": request["params"]["_meta"]})
        }
        _ => return Json(json!({"error": {"code": -32601}})).into_response(),
    };
    Json(json!({"result": result})).into_response()
}

async fn step(port: u16, messages: &Value) -> (String, Value) {
    send(port, "/step", &json!({"messages": messages})).await
}

async fn send(port: u16, path: &str, body: &Value) -> (String, Value) {
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.0\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    exchange(port, &request).await
}

async fn exchange(port: u16, request: &str) -> (String, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.lines().next().unwrap().to_owned();
    (status, serde_json::from_str(body).unwrap())
}

async fn start(model_port: Option<u16>) -> u16 {
    let model_port = match model_port {
        Some(port) => port,
        None => serve(Router::new().route("/v1/chat/completions", post(model))).await,
    };
    let mcp_port = serve(Router::new().route("/mcp", post(mcp))).await;
    serve(app(Assistant {
        model_url: format!("http://127.0.0.1:{model_port}/v1"),
        model: "test".to_owned(),
        mcp_url: format!("http://127.0.0.1:{mcp_port}/mcp"),
    }))
    .await
}

#[tokio::test]
async fn a_turn_runs_tools_until_the_model_answers() {
    let port = start(None).await;
    let mut messages = vec![json!({"role": "user", "content": "add"})];
    let (_, first) = step(port, &json!(messages)).await;
    assert_eq!(first["calls"][0]["answer"], json!({"sum": 1}));
    assert_eq!(first["calls"][0]["failed"], false);
    messages.extend(first["messages"].as_array().unwrap().clone());
    let (_, second) = step(port, &json!(messages)).await;
    assert_eq!(second["calls"], json!([]));
    assert_eq!(second["messages"][0]["content"], "{\"sum\":1}");
}

#[tokio::test]
async fn the_model_learns_that_a_tool_does_not_exist() {
    let port = start(None).await;
    let messages = json!([{"role": "user", "content": "submit"}]);
    let (_, answer) = step(port, &messages).await;
    assert_eq!(answer["calls"][0]["failed"], true);
    assert_eq!(answer["messages"][1]["role"], "tool");
}

#[tokio::test]
async fn an_unreachable_model_is_reported() {
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = unused.local_addr().unwrap().port();
    drop(unused);
    let port = start(Some(closed_port)).await;
    let messages = json!([{"role": "user", "content": "add"}]);
    let (status, answer) = step(port, &messages).await;
    assert!(status.contains("502"), "{status}");
    assert!(
        answer["error"]
            .as_str()
            .unwrap()
            .contains("cannot be reached")
    );
}

#[tokio::test]
async fn a_code_reaches_only_the_mcp_server() {
    let port = start(None).await;
    let messages = json!([{"role": "user", "content": "add"}]);
    let with_code = |code: &str| json!({"messages": messages, "code": code});
    let (status, answer) = send(port, "/step", &with_code("gut")).await;
    assert!(status.contains("200"), "{status}");
    assert!(!answer.to_string().contains("gut"));
    for code in ["falsch", "", "gut\r\nX: y"] {
        let (status, _) = send(port, "/step", &with_code(code)).await;
        assert!(status.contains("401"), "{code:?}: {status}");
    }
}

#[tokio::test]
async fn the_page_learns_the_procedures_and_the_model_the_choice() {
    let port = start(None).await;
    let (status, services) = exchange(port, "GET /services HTTP/1.0\r\n\r\n").await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(
        services,
        json!([
            {"id": "amt.gebuehr", "name": "Gebühr", "examples": ["Was kostet es?"]},
            {"id": "amt.steuer", "name": "amt.steuer", "examples": []},
        ])
    );
    // The invented model checks what it is told.
    let messages = json!([{"role": "user", "content": "chosen"}]);
    let body = json!({"messages": messages, "service": "amt.gebuehr"});
    let (status, answer) = send(port, "/step", &body).await;
    assert!(status.contains("200"), "{status}");
    let told = &answer["calls"][0]["answer"]["fachverfahren/chosen-service"];
    assert_eq!(told, "amt.gebuehr");
}

#[tokio::test]
async fn the_wording_of_a_provision_comes_from_the_mcp_server() {
    let port = start(None).await;
    for (legal_ref, text) in [
        ("§ 4 Abs. 1", json!("Der Wortlaut.")),
        ("§ 99", json!(null)),
    ] {
        let body = json!({"service": "amt.gebuehr", "legal_ref": legal_ref});
        let (status, answer) = send(port, "/law", &body).await;
        assert!(status.contains("200"), "{status}");
        assert_eq!(answer, json!({"text": text}));
    }
}

#[tokio::test]
async fn the_help_lists_the_tools_of_the_mcp_server() {
    let port = start(None).await;
    let (status, tools) = send(port, "/tools", &json!({"code": "gut"})).await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(tools[0]["name"], "add");
    let (status, _) = send(port, "/tools", &json!({"code": "falsch"})).await;
    assert!(status.contains("401"), "{status}");
}

/// Examples in the help come from real rulesets, so they must not go stale.
#[test]
fn the_help_quotes_the_rulesets_word_for_word() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
    let help = std::fs::read_to_string(folder.join("src/help.html")).unwrap();
    let mut quotes = 0;
    for quote in help.split("<pre data-source=\"").skip(1) {
        let (file, rest) = quote.split_once("\"><code>").unwrap();
        let (lines, _) = rest.split_once("</code>").unwrap();
        let ruleset = std::fs::read_to_string(folder.join("../../verfahren").join(file)).unwrap();
        let known: Vec<&str> = ruleset.lines().collect();
        for line in lines.lines().filter(|line| !line.is_empty()) {
            assert!(known.contains(&line), "{file}: {line}");
        }
        quotes += 1;
    }
    assert_eq!(quotes, 5);
}
