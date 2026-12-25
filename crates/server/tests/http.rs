//! The server as an MCP client sees it, over HTTP on the loopback interface.

#![cfg(test)]

use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, NaiveDate};
use fachverfahren_rules::Ruleset;
use fachverfahren_server::{CaseStore, Evaluator, ServiceCatalog, Services, app};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct Client {
    port: u16,
}

impl Client {
    async fn start() -> Self {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../doc/hundesteuer-calw-regelsatz.yaml");
        let services = ServiceCatalog::new(vec![Ruleset::load(&path).unwrap()]);
        let store = CaseStore::in_memory().unwrap();
        let services = Services {
            today: || NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(),
            now: || DateTime::UNIX_EPOCH,
            evaluator: Arc::new(Evaluator::new(services, store)),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app(services)).await });
        Self { port }
    }

    /// Sends one request and returns the status line and the body.
    async fn post(&self, extra_header: &str, body: &Value) -> (String, String) {
        let body = body.to_string();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             MCP-Protocol-Version: 2025-06-18\r\nContent-Length: {}\r\nConnection: close\r\n{extra_header}\r\n{body}",
            self.port,
            body.len()
        );
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        (head.lines().next().unwrap().to_owned(), body.to_owned())
    }

    async fn request(&self, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let (status, body) = self.post("", &body).await;
        assert!(status.contains("200"), "{status}: {body}");
        serde_json::from_str(&body).unwrap()
    }

    /// Calls a tool; returns whether it failed, and its answer.
    async fn call(&self, tool: &str, arguments: Value) -> (bool, Value) {
        let params = json!({"name": tool, "arguments": arguments});
        let response = self.request("tools/call", params).await;
        let result = &response["result"];
        (
            result["isError"].as_bool().unwrap(),
            result["structuredContent"].clone(),
        )
    }

    async fn evaluate(&self, case_id: Option<&Value>, inputs: Value) -> (bool, Value) {
        let mut arguments = json!({"service": "calw.hundesteuer", "inputs": inputs});
        if let Some(case_id) = case_id {
            arguments["case_id"] = case_id.clone();
        }
        self.call("evaluate", arguments).await
    }
}

fn tool_names(response: &Value) -> Vec<&str> {
    let tools = response["result"]["tools"].as_array().unwrap();
    tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn a_client_initializes_and_lists_the_tools() {
    let client = Client::start().await;
    let params = json!({
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"},
    });
    let response = client.request("initialize", params).await;
    assert_eq!(
        response["result"]["serverInfo"]["name"],
        "fachverfahren-mcp"
    );
    let response = client.request("tools/list", json!({})).await;
    assert_eq!(
        tool_names(&response),
        ["evaluate", "calculate", "calculate_date"]
    );
}

#[tokio::test]
async fn a_client_calls_both_calculation_tools() {
    let client = Client::start().await;
    let (failed, answer) = client
        .call("calculate", json!({"expression": "300 EUR / 12"}))
        .await;
    assert!(!failed);
    assert_eq!(answer["answer_text"], "Das Ergebnis ist 25 Euro.");

    let (failed, answer) = client
        .call("calculate_date", json!({"operation": "today"}))
        .await;
    assert!(!failed);
    assert_eq!(answer["result"], "2026-12-25");

    let (failed, answer) = client.call("calculate", json!({"expression": "1 +"})).await;
    assert!(failed);
    assert_eq!(answer["error"], "invalid_expression");
}

#[tokio::test]
async fn unknown_tools_and_foreign_hosts_are_refused() {
    let client = Client::start().await;
    let params = json!({"name": "submit", "arguments": {}});
    let response = client.request("tools/call", params).await;
    assert!(response["error"].is_object());

    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let (status, _) = client.post("Origin: https://example.com\r\n", &list).await;
    assert!(status.contains("403"), "{status}");
}

#[tokio::test]
async fn evaluate_asks_one_question_at_a_time_until_computed() {
    let client = Client::start().await;
    let (failed, answer) = client
        .evaluate(
            None,
            json!({"steuerjahr": 2026, "hunde": 2, "hunde[0].rasse": "Pudel"}),
        )
        .await;
    assert!(!failed);
    assert_eq!(answer["status"], "inputs_missing");
    assert_eq!(
        answer["next_question"]["field"],
        "halter_ist_natuerliche_person"
    );
    let case_id = answer["case_id"].clone();

    let (_, answer) = client
        .evaluate(
            Some(&case_id),
            json!({
                "halter_ist_natuerliche_person": true,
                "hauptwohnung_in_calw": "true",
                "hunde[0].haltung_beginn": "2020-05-01",
                "hunde[0].geburtsdatum": "2019-11-20",
            }),
        )
        .await;
    assert_eq!(answer["next_question"]["field"], "hunde[1].rasse");
    let question = answer["next_question"]["question"].as_str().unwrap();
    assert!(question.starts_with("Hund 2: "), "{question}");

    let (_, answer) = client
        .evaluate(
            Some(&case_id),
            json!({
                "hunde[1].rasse": "Labrador",
                "hunde[1].haltung_beginn": "2026-03-15",
                "hunde[1].geburtsdatum": "2024-01-01",
            }),
        )
        .await;
    assert_eq!(answer["status"], "computed");
    assert_eq!(answer["result"]["jahressteuer"], 300);
    assert_eq!(
        answer["answer_text"],
        "Für 2026 beträgt die Hundesteuer 300 Euro. Das ist eine unverbindliche Berechnung. \
         Verbindlich ist der Steuerbescheid."
    );
    assert_eq!(
        answer["derived"],
        json!({
            "steuerpflicht_beginn": ["2020-05-01", "2026-04-01"],
            "steuerpflicht_ende": [null, null],
            "ist_kampfhund": [false, false],
            "steuerbefreit": [false, false],
        })
    );
    assert_eq!(answer["deadlines"][0]["until"], "2026-04-15");
    assert_eq!(answer["deadlines"][0]["element"], "hunde[1]");
    assert_eq!(answer["assumptions"][0]["question"], "F1");
    assert_eq!(answer["version"], "calw.hundesteuer@2026-01-01");
    assert_eq!(answer["today"], "2026-12-25");
    assert_eq!(answer["case_id"], case_id);
}

#[tokio::test]
async fn a_vague_date_is_refused_but_other_inputs_are_kept() {
    let client = Client::start().await;
    let (failed, error) = client
        .evaluate(
            None,
            json!({"hunde": 1, "hunde[0].rasse": "Pudel", "hunde[0].haltung_beginn": "Mitte März"}),
        )
        .await;
    assert!(failed);
    assert_eq!(error["error"], "invalid_format");
    assert_eq!(error["field"], "hunde[0].haltung_beginn");
    assert_eq!(error["received"], "Mitte März");

    let (_, answer) = client.evaluate(Some(&error["case_id"]), json!({})).await;
    assert_eq!(
        answer["inputs_so_far"],
        json!({"hunde": 1, "hunde[0].rasse": "Pudel"})
    );
}

#[tokio::test]
async fn sloppy_but_unambiguous_inputs_are_accepted() {
    let client = Client::start().await;
    let (failed, answer) = client
        .evaluate(
            None,
            json!({
                "steuerjahr": "2026",
                "hunde": [{"rasse": "Pudel"}, {"rasse": "unbekannt"}],
                "\"hunde[1].geburtsdatum\"": "2024-01-01",
            }),
        )
        .await;
    assert!(!failed, "{answer}");
    assert_eq!(
        answer["inputs_so_far"],
        json!({
            "steuerjahr": 2026,
            "hunde": 2,
            "hunde[0].rasse": "Pudel",
            "hunde[1].geburtsdatum": "2024-01-01",
        })
    );
}

#[tokio::test]
async fn unknown_fields_are_reported_but_do_not_stop_the_dialog() {
    let client = Client::start().await;
    let inputs = json!({"steuerjahr": 2026, "hund_1": "Pudel", "hunde[0].farbe": "braun"});
    let (failed, answer) = client.evaluate(None, inputs).await;
    assert!(!failed);
    assert_eq!(
        answer["ignored_fields"],
        json!(["hund_1", "hunde[0].farbe"])
    );
    assert_eq!(answer["inputs_so_far"], json!({"steuerjahr": 2026}));
    assert_eq!(answer["status"], "inputs_missing");
    assert!(answer["hint"].as_str().unwrap().contains("\"hunde\""));
}

#[tokio::test]
async fn evaluate_errors_name_code_and_next_step() {
    let client = Client::start().await;
    let (_, start) = client
        .evaluate(None, json!({"hunde": 2, "hunde[1].rasse": "Pudel"}))
        .await;
    let case_id = &start["case_id"];
    for (inputs, code) in [
        (json!({"hunde": 1}), "list_conflict"),
        (json!({"hunde[2].rasse": "Pudel"}), "list_conflict"),
        (json!({"hunde": 5000}), "invalid_format"),
        (
            json!({"hauptwohnung_in_calw": "vielleicht"}),
            "invalid_format",
        ),
        (json!({"steuerjahr": 2025}), "invalid_format"),
        (json!({"steuerjahr": 2026.5}), "invalid_format"),
        (json!({"steuerjahr": "2.026"}), "invalid_format"),
        (json!({"hunde[0].rasse": "x".repeat(201)}), "invalid_format"),
        (
            json!({"hunde[0].befreiung_beantragt": "blindenhund"}),
            "value_not_allowed",
        ),
        (
            json!({"hunde[0].gefaehrlich_nach_verhalten": false}),
            "field_not_allowed",
        ),
        (json!({"zuchtbuch_eintrag": true}), "field_not_allowed"),
    ] {
        let (failed, error) = client.evaluate(Some(case_id), inputs.clone()).await;
        assert!(failed, "{inputs}");
        assert_eq!(error["error"], code, "{inputs}");
        assert!(!error["hint"].as_str().unwrap().is_empty());
    }
    let (_, error) = client.evaluate(Some(&json!("c_123")), json!({})).await;
    assert_eq!(error["error"], "unknown_case");
    let (_, error) = client.call("evaluate", json!({"service": "x"})).await;
    assert_eq!(error["error"], "unknown_service");
}

#[tokio::test]
async fn case_ids_differ_and_are_long() {
    let client = Client::start().await;
    let (_, first) = client.evaluate(None, json!({})).await;
    let (_, second) = client.evaluate(None, json!({})).await;
    assert_ne!(first["case_id"], second["case_id"]);
    assert_eq!(first["case_id"].as_str().unwrap().len(), 22);
}

const COMPLETE: &str = r#"{
    "steuerjahr": 2026, "halter_ist_natuerliche_person": "ja", "hauptwohnung_in_calw": true,
    "hunde": 1, "hunde[0].geburtsdatum": "2022-04-10", "hunde[0].haltung_beginn": "2022-07-01"
}"#;

#[tokio::test]
async fn an_ambiguous_wording_is_left_to_the_staff_and_can_be_corrected() {
    let client = Client::start().await;
    let mut inputs: Value = serde_json::from_str(COMPLETE).unwrap();
    inputs["hunde[0].rasse"] = json!("Staffordshire-Mischling");
    let (failed, answer) = client.evaluate(None, inputs).await;
    assert!(!failed);
    assert_eq!(answer["status"], "human_decides");
    assert_eq!(answer["field"], "hunde[0].rasse");
    assert!(
        answer["legal_ref"]
            .as_str()
            .unwrap()
            .starts_with("§ 5 Abs. 3")
    );
    assert_eq!(
        answer["answer_text"],
        "Die Angabe „Staffordshire-Mischling“ lässt sich nicht eindeutig zuordnen. \
         Das entscheidet die Sachbearbeitung."
    );
    let changes = json!({"hunde[0].rasse": "Amstaff"});
    let (_, answer) = client.evaluate(Some(&answer["case_id"]), changes).await;
    assert_eq!(answer["result"]["jahressteuer"], 600);
    assert_eq!(answer["inputs_so_far"]["hunde[0].rasse"], "Amstaff");
}

#[tokio::test]
async fn internal_values_are_no_wordings_and_null_clears_an_input() {
    let client = Client::start().await;
    let mut inputs: Value = serde_json::from_str(COMPLETE).unwrap();
    inputs["hunde[0].rasse"] = json!("kreuzung_andere_listenrasse");
    let (_, answer) = client.evaluate(None, inputs).await;
    assert_eq!(answer["status"], "human_decides");

    let changes = json!({"hunde[0].rasse": "Pudel", "hunde[0].geburtsdatum": null});
    let (_, answer) = client.evaluate(Some(&answer["case_id"]), changes).await;
    assert_eq!(answer["status"], "inputs_missing");
    assert_eq!(answer["next_question"]["field"], "hunde[0].geburtsdatum");
    assert_eq!(answer["next_question"]["example"], "2025-11-02");
}

#[tokio::test]
async fn dates_beyond_the_calendar_do_not_break_the_server() {
    let client = Client::start().await;
    let mut inputs: Value = serde_json::from_str(COMPLETE).unwrap();
    inputs["hunde[0].rasse"] = json!("Pudel");
    inputs["hunde[0].geburtsdatum"] = json!("9999-12-31");
    let (failed, error) = client.evaluate(None, inputs).await;
    assert!(failed);
    assert_eq!(error["error"], "internal");
    assert!(error["case_id"].is_string());
}

#[tokio::test]
async fn fields_without_position_go_to_the_element_that_was_asked_about() {
    let client = Client::start().await;
    let inputs = json!({
        "steuerjahr": 2026, "halter_ist_natuerliche_person": true, "hauptwohnung_in_calw": true,
        "hunde": 2,
    });
    let (_, answer) = client.evaluate(None, inputs).await;
    let case_id = answer["case_id"].clone();
    let dog = |breed: &str| json!({"rasse": breed, "haltung_beginn": "2020-05-01", "geburtsdatum": "2019-11-20"});
    let (_, answer) = client
        .evaluate(Some(&case_id), json!({"hunde": dog("Pudel")}))
        .await;
    assert_eq!(answer["next_question"]["field"], "hunde[1].rasse");
    // A list with one element must not overwrite the first dog.
    let (_, answer) = client
        .evaluate(Some(&case_id), json!({"hunde": [dog("Amstaff")]}))
        .await;
    assert_eq!(answer["result"]["jahressteuer"], 840);
    assert_eq!(answer["inputs_so_far"]["hunde[0].rasse"], "Pudel");

    // Nothing is being asked now, so the position is unknown.
    let (failed, error) = client
        .evaluate(Some(&case_id), json!({"hunde": dog("Mops")}))
        .await;
    assert!(failed);
    assert_eq!(error["error"], "list_conflict");
    let changes = json!({"hunde": {"1": {"rasse": "Mops"}}});
    let (_, answer) = client.evaluate(Some(&case_id), changes).await;
    assert_eq!(answer["result"]["jahressteuer"], 360);
}

#[tokio::test]
async fn keys_are_recognized_in_other_spellings() {
    let client = Client::start().await;
    let inputs = json!({
        "hunde": 2, "Steuerjahr": 2026, "hunde__1__rasse": "Mops", "hunde.0.haltung-beginn": "2020-05-01",
    });
    let (_, answer) = client.evaluate(None, inputs).await;
    assert_eq!(
        answer["inputs_so_far"],
        json!({
            "hunde": 2,
            "steuerjahr": 2026,
            "hunde[1].rasse": "Mops",
            "hunde[0].haltung_beginn": "2020-05-01",
        })
    );
    // Without a number, it is unclear which dog is meant.
    let (_, answer) = client
        .evaluate(Some(&answer["case_id"]), json!({"rasse": "Pudel"}))
        .await;
    assert_eq!(answer["ignored_fields"], json!(["rasse"]));
}
