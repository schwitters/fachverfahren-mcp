//! The chat server between an invented model and an invented MCP server.

#![cfg(test)]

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
        _ if request["params"]["name"] == "add" => {
            json!({"isError": false, "structuredContent": {"sum": request["params"]["arguments"]["a"]}})
        }
        _ if request["params"]["name"] == "list_entities" => {
            json!({"structuredContent": {"caller": {"title": code}}})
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
    let (_, caller) = send(port, "/login", &json!({"code": "gut"})).await;
    assert_eq!(caller["title"], "Bearer gut");
    for code in ["falsch", "", "gut\r\nX: y"] {
        let (status, _) = send(port, "/login", &json!({"code": code})).await;
        assert!(status.contains("401"), "{code:?}: {status}");
    }
    let messages = json!([{"role": "user", "content": "add"}]);
    let (status, answer) = send(port, "/step", &json!({"messages": messages, "code": "gut"})).await;
    assert!(status.contains("200"), "{status}");
    assert!(!answer.to_string().contains("gut"));
    let (status, _) = send(
        port,
        "/step",
        &json!({"messages": messages, "code": "falsch"}),
    )
    .await;
    assert!(status.contains("401"), "{status}");
}
