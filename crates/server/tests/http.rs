//! The server as an MCP client sees it, over HTTP on the loopback interface.

#![cfg(test)]

#[path = "http/approval.rs"]
mod approval;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, NaiveDate};
use fachverfahren_rules::{Catalog, Ruleset};
use fachverfahren_server::{
    AuditLog, CASEWORKER_CODE, CITIZEN_CODE, CaseStore, Evaluator, Registers, ServiceCatalog,
    Services, app, approval_app,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const INVENTED: &str = include_str!("../../rules/tests/fixtures/kita.yaml");

fn dog_tax() -> Ruleset {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verfahren/hundesteuer/2026/regelsatz.yaml");
    Ruleset::load(&path).unwrap()
}

fn log_path(port: u16) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("log-{port}.jsonl"))
}

struct Client {
    port: u16,
    /// The port of the approval page.
    approval_port: u16,
    /// Header line that identifies the caller, if any.
    authorization: String,
}

impl Client {
    async fn start() -> Self {
        Self::with(vec![dog_tax()]).await
    }

    async fn with(rulesets: Vec<Ruleset>) -> Self {
        Self::with_store(rulesets, CaseStore::in_memory().unwrap()).await
    }

    async fn with_store(rulesets: Vec<Ruleset>, store: CaseStore) -> Self {
        let services = ServiceCatalog::new(rulesets);
        let approval_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let approval_port = approval_listener.local_addr().unwrap().port();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(log_path(port), "").unwrap();
        let services = Services {
            audit: Arc::new(AuditLog::open(&log_path(port)).unwrap()),
            today: || NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(),
            now: || DateTime::UNIX_EPOCH,
            evaluator: Arc::new(Evaluator::new(services, store, Registers::default())),
            approval_url: "http://approval.test".into(),
        };
        let page = approval_app(services.clone());
        tokio::spawn(async move { axum::serve(approval_listener, page).await });
        tokio::spawn(async move { axum::serve(listener, app(services)).await });
        Self {
            port,
            approval_port,
            authorization: String::new(),
        }
    }

    /// Another client of the same server.
    fn with_code(&self, code: &str) -> Self {
        Self {
            port: self.port,
            approval_port: self.approval_port,
            authorization: format!("Authorization: Bearer {code}\r\n"),
        }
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
        let (status, body) = self.post(&self.authorization, &body).await;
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

    /// Answers the last question in the person's words.
    async fn answer(&self, last: &Value, words: &str) -> (bool, Value) {
        let case_id = &last["case_id"];
        // Errors do not name the version.
        let version = last["version"].as_str().unwrap_or("calw.hundesteuer");
        let service = version.split('@').next();
        let arguments = json!({"service": service, "case_id": case_id, "answer": words});
        self.call("evaluate", arguments).await
    }

    /// Confirms the assumptions, which must be the open question.
    async fn confirm(&self, last: &Value) -> Value {
        assert_eq!(last["next_question"]["field"], "annahmen", "{last}");
        self.answer(last, "Ja, das stimmt.").await.1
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
        [
            "evaluate",
            "calculate",
            "calculate_date",
            "list_entities",
            "describe_entity",
            "explain_entity",
            "find_records"
        ]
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
    let first = json!({"steuerjahr": 2026, "hunde": 2, "hunde[0].rasse": "Pudel"});
    let (failed, answer) = client.evaluate(None, first).await;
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
                "haltung_in_calw": "true",
                "haltung_in_weiterer_gemeinde": "false",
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
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["status"], "computed");
    assert_eq!(answer["result"]["jahressteuer"], 300);
    assert_eq!(
        answer["answer_text"],
        "Für 2026 beträgt die Hundesteuer 300 Euro. Das ist eine unverbindliche Berechnung. \
         Verbindlich ist der Steuerbescheid. Angenommen ist dabei: Die Haltung dauert an. \
         Es ist keine Steuerbefreiung beantragt. Es ist keine Zwingersteuer beantragt."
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
            json!({"hunde": 1, "hunde[0].rasse": "Pudel", "hunde[0].haltung_beginn": "vor Kurzem"}),
        )
        .await;
    assert!(failed);
    assert_eq!(error["error"], "invalid_format");
    assert_eq!(error["field"], "hunde[0].haltung_beginn");
    assert_eq!(error["received"], "vor Kurzem");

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
    assert!(answer["hint"].as_str().unwrap().contains("answer"));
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
        (json!({"haltung_in_calw": "vielleicht"}), "invalid_format"),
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

async fn case_with_a_dog(client: &Client) -> Value {
    let mut inputs: Value = serde_json::from_str(COMPLETE).unwrap();
    inputs["hunde[0].rasse"] = json!("Dackel");
    client.evaluate(None, inputs).await.1
}

#[tokio::test]
async fn assumptions_are_confirmed_before_the_first_result() {
    let client = Client::start().await;
    let answer = case_with_a_dog(&client).await;
    assert_eq!(answer["status"], "inputs_missing");
    assert_eq!(answer["next_question"]["type"], "bool");
    assert_eq!(
        answer["next_question"]["question"],
        "Ich gehe davon aus: Die Haltung dauert an. Es ist keine Steuerbefreiung beantragt. \
         Es ist keine Zwingersteuer beantragt. Stimmt das?"
    );
    assert!(answer.get("result").is_none());
    let (failed, error) = client.answer(&answer, "Mal sehen").await;
    assert!(failed);
    assert_eq!(error["field"], "annahmen");

    let answer = case_with_a_dog(&client).await;
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["result"]["jahressteuer"], 120);
    let assumed = answer["not_given"].as_array().unwrap();
    assert_eq!(assumed.len(), 3);
    assert_eq!(assumed[0]["field"], "hunde[0].haltung_ende");
    assert_eq!(assumed[0]["assumed"], "Die Haltung dauert an.");

    // A later correction needs no second confirmation of the rest. A small
    // model sends the quotes of the keys along.
    let nested = json!({"hunde": {"\"0\"": {"\"haltung_ende\"": "2026-06-10"}}});
    let (_, answer) = client.evaluate(Some(&answer["case_id"]), nested).await;
    assert_eq!(answer["result"]["jahressteuer"], 60, "{answer}");

    let text = json!({"hunde": r#"{"0": {"haltung_ende": "2026-07-10"}}"#});
    let (_, answer) = client.evaluate(Some(&answer["case_id"]), text).await;
    assert_eq!(answer["result"]["jahressteuer"], 70, "{answer}");
}

#[tokio::test]
async fn a_plain_yes_outweighs_corrections_of_the_model() {
    let client = Client::start().await;
    let answer = case_with_a_dog(&client).await;
    let arguments = |words: &str| {
        json!({
            "service": "calw.hundesteuer",
            "case_id": answer["case_id"],
            "answer": words,
            "inputs": {"hunde[0].haltung_ende": "2026-06-10"},
        })
    };
    let (_, confirmed) = client.call("evaluate", arguments("Ja, genau.")).await;
    assert_eq!(confirmed["result"]["jahressteuer"], 120, "{confirmed}");

    let (_, corrected) = client
        .call("evaluate", arguments("Er ist am 10. Juni 2026 gestorben."))
        .await;
    assert_eq!(corrected["result"]["jahressteuer"], 60, "{corrected}");
}

#[tokio::test]
async fn a_wrong_assumption_is_replaced_by_the_answer() {
    let client = Client::start().await;
    let answer = case_with_a_dog(&client).await;
    let (_, answer) = client.answer(&answer, "Ja, aber der Hund ist tot.").await;
    let options = answer["next_question"]["options"].as_array().unwrap();
    assert_eq!(options.len(), 4);
    for unclear in ["Der Hund ist tot", "Das stimmt alles nicht."] {
        let (failed, error) = client.answer(&answer, unclear).await;
        assert!(failed);
        assert_eq!(error["error"], "value_not_allowed");
        assert_eq!(error["field"], "falsche_annahme");
    }

    let (_, answer) = client.answer(&answer, "Die Haltung dauert an").await;
    assert_eq!(answer["next_question"]["field"], "hunde[0].haltung_ende");
    assert_eq!(answer["next_question"]["type"], "date");
    let (failed, _) = client.answer(&answer, "im Sommer").await;
    assert!(failed);
    let (_, answer) = client.answer(&answer, "Am 10. August 2026.").await;
    let question = answer["next_question"]["question"].as_str().unwrap();
    assert!(!question.contains("dauert an"), "{question}");
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["result"]["jahressteuer"], 80);
    let steps = answer["explanation"].as_array().unwrap();
    let steps: Vec<&str> = steps
        .iter()
        .map(|step| step["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        steps,
        [
            "Der Hund gilt nicht als Kampfhund.",
            "Die Steuerpflicht besteht seit dem 1. August 2022.",
            "Die Haltung endete am 10. August 2026. Die Steuerpflicht endet mit Ablauf dieses \
             Monats, am 31. August 2026.",
            "Steuerpflichtige Monate im Jahr 2026: 8.",
            "Der Jahressatz für den ersten Hund beträgt 120 Euro.",
            "Je steuerpflichtigem Monat wird ein Zwölftel des Jahressatzes fällig: \
             8 × 10 Euro = 80 Euro.",
        ]
    );
    assert_eq!(answer["explanation"][2]["legal_ref"], "§ 3 Abs. 2");
}

#[tokio::test]
async fn synonyms_of_the_ruleset_tell_which_assumption_is_wrong() {
    let client = Client::start().await;
    for (words, field) in [
        ("Nein, er ist im Sommer gestorben.", "hunde[0].haltung_ende"),
        (
            "Nein, das mit der Befreiung.",
            "hunde[0].befreiung_beantragt",
        ),
        ("Nein, das mit der Zwingersteuer", "zwinger_beantragt"),
        (
            "Nein, verkauft, und die Befreiung fehlt.",
            "falsche_annahme",
        ),
        ("Nein.", "falsche_annahme"),
    ] {
        let answer = case_with_a_dog(&client).await;
        let (_, answer) = client.answer(&answer, words).await;
        assert_eq!(answer["next_question"]["field"], field, "{words}");
    }

    // The way back for somebody who was misunderstood.
    let answer = case_with_a_dog(&client).await;
    let (_, answer) = client.answer(&answer, "Nein, nicht verkauft.").await;
    let (_, answer) = client.answer(&answer, "Die Haltung dauert an.").await;
    client.confirm(&answer).await;

    let dog =
        json!({"rasse": "Pudel", "haltung_beginn": "2020-05-01", "geburtsdatum": "2019-11-20"});
    let mut inputs: Value = serde_json::from_str(COMPLETE).unwrap();
    inputs["hunde"] = json!([dog, dog]);
    inputs
        .as_object_mut()
        .unwrap()
        .retain(|key, _| !key.contains('['));
    let (_, answer) = client.evaluate(None, inputs).await;
    let (_, answer) = client.answer(&answer, "Nein, einer ist gestorben.").await;
    assert_eq!(answer["next_question"]["field"], "falsche_annahme");
    let (_, answer) = client.answer(&answer, "Hund 2 ist gestorben.").await;
    assert_eq!(answer["next_question"]["field"], "hunde[1].haltung_ende");
}

#[tokio::test]
async fn a_correction_sent_along_with_the_answer_counts() {
    let client = Client::start().await;
    // Repeating an assumption does not confirm it.
    let answer = case_with_a_dog(&client).await;
    let unasked = json!({"hunde[0].befreiung_beantragt": "keine", "zwinger_beantragt": false});
    let (_, answer) = client.evaluate(Some(&answer["case_id"]), unasked).await;
    assert_eq!(answer["next_question"]["field"], "annahmen");
    assert_eq!(answer["not_given"].as_array().unwrap().len(), 3);

    let answer = case_with_a_dog(&client).await;
    let arguments = json!({
        "service": "calw.hundesteuer", "case_id": answer["case_id"], "answer": "gestorben",
        "inputs": {"hunde[0].haltung_ende": "am 10. August 2026"},
    });
    let (_, answer) = client.call("evaluate", arguments).await;
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["result"]["jahressteuer"], 80);
}

/// Works without a line of code that knows anything about fees.
#[tokio::test]
async fn a_second_statute_is_served_next_to_the_first() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verfahren/verwaltungsgebuehren/2025/regelsatz.yaml");
    let client = Client::with(vec![dog_tax(), Ruleset::load(&path).unwrap()]).await;
    let service = "calw.verwaltungsgebuehren";
    let arguments = json!({"service": service, "inputs": {"leistung": "Kopien"}});
    let (_, answer) = client.call("evaluate", arguments).await;
    assert_eq!(answer["next_question"]["options"][0], "A4");
    let mut answer = answer;
    for words in ["A4", "Nein, schwarz-weiß.", "Sieben Stück."] {
        let case_id = &answer["case_id"];
        let arguments = json!({"service": service, "case_id": case_id, "answer": words});
        answer = client.call("evaluate", arguments).await.1;
    }
    assert_eq!(answer["result"]["gebuehr"], 3.5, "{answer}");
    assert_eq!(
        answer["explanation"][1]["text"],
        "Gerechnet wird je Kopie: 7 × 0,50 Euro = 3,50 Euro."
    );
    let text = answer["answer_text"].as_str().unwrap();
    assert!(
        text.contains("3,50 Euro (Gebührenverzeichnis Nr. 3.1)"),
        "{text}"
    );

    let arguments = json!({"entity": "term", "id": "Gebührenrahmen"});
    let (_, answer) = client.call("explain_entity", arguments).await;
    assert_eq!(answer["legal_ref"], "§ 4 Abs. 2");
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
    "steuerjahr": 2026, "halter_ist_natuerliche_person": "ja", "haltung_in_calw": true, "haltung_in_weiterer_gemeinde": false,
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
    let answer = client.confirm(&answer).await;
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
    assert_eq!(answer["next_question"]["example"], "2. November 2025");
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
        "steuerjahr": 2026, "halter_ist_natuerliche_person": true, "haltung_in_calw": true, "haltung_in_weiterer_gemeinde": false,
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
    let answer = client.confirm(&answer).await;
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

#[tokio::test]
async fn terms_are_explained_by_name_synonym_or_wording() {
    let client = Client::start().await;
    for id in ["kampfhund", "Kampfhund", "Listenhund", "gefährlicher Hund"] {
        let arguments = json!({"entity": "term", "id": id});
        let (failed, answer) = client.call("explain_entity", arguments).await;
        assert!(!failed, "{id}: {answer}");
        assert_eq!(answer["id"], "kampfhund");
        assert_eq!(answer["legal_ref"], "§ 5 Abs. 3");
        assert_eq!(answer["version"], "calw.hundesteuer@2026-01-01");
        let text = answer["answer_text"].as_str().unwrap();
        assert!(
            text.starts_with("Hund, bei dem nach seinem Verhalten"),
            "{text}"
        );
        assert!(
            text.ends_with("Fundstelle: § 5 Abs. 3, Satzung über die Erhebung der Hundesteuer (gültig ab 1. Januar 2026)."),
            "{text}"
        );
    }
    let arguments = json!({"entity": "service", "id": "Hundesteuer"});
    let (_, answer) = client.call("explain_entity", arguments).await;
    assert_eq!(answer["id"], "calw.hundesteuer");
    assert_eq!(answer["issuer"], "Stadt Calw, Gemeinderat");
}

#[tokio::test]
async fn unknown_and_ambiguous_records_name_the_candidates() {
    let client = Client::start().await;
    let explain = |id: &str| client.call("explain_entity", json!({"entity": "term", "id": id}));
    let (failed, error) = explain("Leinenpflicht").await;
    assert!(failed);
    assert_eq!(error["error"], "unknown_record");
    assert!(error["expected"].as_str().unwrap().contains("kampfhund"));
    let (_, error) = explain("").await;
    assert_eq!(error["error"], "unknown_record");
    let (_, error) = client
        .call("explain_entity", json!({"entity": "case", "id": "x"}))
        .await;
    assert_eq!(error["error"], "invalid_format");

    let other = Ruleset::parse(&INVENTED.replace("terms:\n  kind:", "terms:\n  halter:")).unwrap();
    let client = Client::with(vec![dog_tax(), other]).await;
    let explain = |id: &str| client.call("explain_entity", json!({"entity": "term", "id": id}));
    let (_, error) = explain("halter").await;
    assert_eq!(
        error["expected"],
        "calw.hundesteuer/halter, test.kita/halter"
    );
    let (failed, answer) = explain("test.kita/halter").await;
    assert!(!failed);
    assert_eq!(answer["service"], "test.kita");
}

#[tokio::test]
async fn answers_belong_to_the_question_of_the_version_that_applies() {
    let rulesets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren");
    let load = |year| Ruleset::load(&rulesets.join(format!("markt/{year}/regelsatz.yaml")));
    let client = Client::with(vec![load(2025).unwrap(), load(2027).unwrap()]).await;
    let message = "Was kostet ein Stand auf dem Weihnachtsmarkt?";
    let start = json!({"service": "calw.markt", "message": message});
    let (_, mut answer) = client.call("evaluate", start).await;
    let case_id = answer["case_id"].clone();
    // The version of 2027 asks for the kind of provider first.
    for (field, said) in [
        ("markttag", "10. Dezember 2026"),
        ("angebot", "Speisen und Getränke"),
        ("frontmeter", "3 Meter"),
        ("anbieter", "Ich weiß nicht so recht"),
        ("anbieter", "Verein"),
        ("annahmen", "Ja"),
    ] {
        assert_eq!(answer["next_question"]["field"], field, "{answer}");
        if field == "anbieter" {
            assert_eq!(answer["next_question"]["options"][0], "gewerblich");
        }
        let arguments = json!({"service": "calw.markt", "case_id": case_id, "answer": said});
        (_, answer) = client.call("evaluate", arguments).await;
    }
    assert_eq!(answer["status"], "computed", "{answer}");
    assert_eq!(answer["version"], "calw.markt@2025-08-01");
    assert!(answer["answer_text"].as_str().unwrap().contains("90 Euro"));
}

/// A client of a server with all rulesets of the project.
async fn with_all_services() -> Client {
    let rulesets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren");
    let catalog = Catalog::load(&rulesets).unwrap();
    assert!(catalog.refused.is_empty());
    Client::with(catalog.rulesets).await
}

#[tokio::test]
async fn all_services_are_listed() {
    let client = with_all_services().await;
    let arguments = json!({"entity": "service"});
    let (_, found) = client.call("find_records", arguments).await;
    let count = found["records"].as_array().unwrap().len();
    assert!(count > 10, "{count}");
    assert_eq!(found["total"], count);
}

#[tokio::test]
async fn an_ambiguous_word_is_asked_about() {
    let client = with_all_services().await;
    let message = "Was kostet die Betreuung für mein Kind im Jahr 2027?";
    let start = json!({"service": "calw.kita", "message": message});
    let (_, asked) = client.call("evaluate", start).await;
    let question = &asked["next_question"];
    assert_eq!(question["field"], "service", "{asked}");
    assert_eq!(question["options"].as_array().unwrap().len(), 2);

    // Unclear words are asked about again; the service of the model counts
    // only if it changes.
    let (_, again) = client
        .call(
            "evaluate",
            json!({"service": "calw.kita", "case_id": asked["case_id"], "answer": "weiß nicht"}),
        )
        .await;
    assert_eq!(again["next_question"]["field"], "service");

    let name = question["options"][1].clone();
    let answer = |case_id: &Value, words: &Value| json!({"service": "calw.kita", "case_id": case_id, "answer": words});
    let (failed, chosen) = client
        .call("evaluate", answer(&asked["case_id"], &name))
        .await;
    assert!(!failed, "{chosen}");
    let version = chosen["version"].as_str().unwrap();
    assert!(version.starts_with("calw.schulkindbetreuung@"), "{version}");
    assert_eq!(chosen["case_id"], asked["case_id"]);
    // The model may go on sending the first service.
    let (failed, next) = client
        .call("evaluate", answer(&asked["case_id"], &json!("weiß nicht")))
        .await;
    assert!(failed || next["version"] == version, "{next}");
    assert_ne!(next["error"], "unknown_case");
}

#[tokio::test]
async fn what_no_service_covers_is_said_clearly() {
    let client = with_all_services().await;
    let service = "calw.verwaltungsgebuehren";
    let start = |message: &'static str| {
        let arguments = json!({"service": service, "message": message});
        client.call("evaluate", arguments)
    };
    let (failed, answer) = start("Was kostet ein neuer Reisepass?").await;
    assert!(!failed, "{answer}");
    assert_eq!(answer["status"], "not_covered");
    let text = answer["answer_text"].as_str().unwrap();
    assert!(
        text.contains("kein Verfahren") && text.contains("Hundesteuer"),
        "{text}"
    );
    assert!(answer["case_id"].is_null() && answer["next_question"].is_null());

    let (_, copy) = start("Was kostet eine Kopie meines Reisepasses?").await;
    assert_eq!(copy["inputs_so_far"]["leistung"], "Kopie", "{copy}");

    for words in ["Etwas anderes", "Ein Jagdschein"] {
        let (_, asked) = start("Was kostet das bei der Stadt?").await;
        let options = asked["next_question"]["options"].as_array().unwrap();
        assert_eq!(options.last().unwrap(), "Etwas anderes");
        let (failed, answer) = client.answer(&asked, words).await;
        assert!(!failed, "{answer}");
        assert_eq!(answer["status"], "not_covered", "{words}");
    }

    let search = json!({"entity": "term", "search": "Raumfahrt"});
    let (_, found) = client.call("find_records", search).await;
    let told = found["answer_text"].as_str().unwrap();
    assert!(
        told.contains("keine Auskunft") && told.contains("Hundesteuer"),
        "{told}"
    );
}

#[tokio::test]
async fn clear_words_and_own_choices_are_not_questioned() {
    let client = with_all_services().await;
    for message in [
        "Was kostet die Betreuung in der Kita?",
        "Was kostet ein Platz im Kindergarten?",
    ] {
        let start = json!({"service": "calw.kita", "message": message});
        let (_, answer) = client.call("evaluate", start).await;
        assert_ne!(answer["next_question"]["field"], "service", "{message}");
    }
    let params = json!({
        "name": "evaluate",
        "arguments": {"service": "calw.kita", "message": "Was kostet die Betreuung?"},
        "_meta": {"fachverfahren/chosen-service": "calw.kita"},
    });
    let response = client.request("tools/call", params).await;
    let answer = &response["result"]["structuredContent"];
    assert_ne!(answer["next_question"]["field"], "service", "{answer}");
}

#[tokio::test]
async fn only_assumptions_that_matter_are_confirmed() {
    let rulesets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren");
    let halls = Ruleset::load(&rulesets.join("hallen/2021/regelsatz.yaml")).unwrap();
    let client = Client::with(vec![halls]).await;
    let hall = |hall: &'static str| {
        let inputs = json!({"halle": hall, "zweck": "Hochzeit", "tage": 1});
        json!({"service": "calw.hallen", "inputs": inputs})
    };
    let (_, aula) = client.call("evaluate", hall("Aula")).await;
    let (_, cellar) = client.call("evaluate", hall("Klosterkeller")).await;
    let asked = |answer: &Value| answer["next_question"]["question"].to_string();
    assert!(asked(&aula).contains("Küche") && asked(&aula).contains("Klavier"));
    assert!(!asked(&cellar).contains("Küche") && !asked(&cellar).contains("Klavier"));
    assert!(asked(&cellar).contains("Haftpflicht"), "{cellar}");

    let training = json!({
        "halle": "Turnhalle Hirsau", "zweck": "Training", "gruppe": "Verein",
        "stunden": 2, "hallenteile": 1,
    });
    let arguments = json!({"service": "calw.hallen", "inputs": training});
    let (_, answer) = client.call("evaluate", arguments).await;
    assert_eq!(answer["status"], "computed", "{answer}");
    assert!(answer.get("not_given").is_none(), "{answer}");
}

#[tokio::test]
async fn a_search_that_names_a_service_stays_within_it() {
    let rulesets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren");
    let load = |name| Ruleset::load(&rulesets.join(name)).unwrap();
    let client = Client::with(vec![
        load("musikschule/2025/regelsatz.yaml"),
        load("vergnuegungssteuer/2019/regelsatz.yaml"),
        load("vergnuegungssteuer/2027/regelsatz.yaml"),
    ])
    .await;
    for (entity, wanted) in [("term", "anmeldung_und_zahlung"), ("provision", "")] {
        let arguments = json!({"entity": entity, "search": "Vergnügungssteuer Anmeldung"});
        let (_, found) = client.call("find_records", arguments).await;
        let ids: Vec<&str> = found["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| one["id"].as_str().unwrap())
            .collect();
        assert!(!ids.contains(&"Nr. 5"), "{entity}: {found}");
        assert!(wanted.is_empty() || ids.contains(&wanted), "{found}");
    }
}

#[tokio::test]
async fn a_provision_is_found_with_its_law_in_words() {
    let client = with_all_services().await;
    let explain = |id: &str| {
        let arguments = json!({"entity": "provision", "id": id});
        client.call("explain_entity", arguments)
    };
    let (_, exact) = explain("calw.hundesteuer/§ 9 Abs. 1").await;
    let wanted = exact["answer_text"].as_str().unwrap();
    assert!(wanted.contains("innerhalb eines Monats"), "{exact}");
    for id in [
        "§ 9 Abs. 1 Hundesteuersatzung",
        "§ 9 Abs. 1 der Hundesteuersatzung der Stadt Calw",
        "Hundesteuersatzung § 9 Abs. 1",
    ] {
        let (failed, found) = explain(id).await;
        assert!(!failed, "{id}: {found}");
        assert_eq!(found["answer_text"], wanted, "{id}");
    }
    for id in [
        "§ 9 Abs. 1",
        "§ 9 Abs. 7 Hundesteuersatzung",
        "§ 99 Hundesteuersatzung",
        "§ 9 Bauordnung",
    ] {
        assert!(explain(id).await.0, "{id}");
    }
}

#[tokio::test]
async fn a_search_among_the_wrong_kind_leads_to_the_provision() {
    let client = Client::start().await;
    let arguments = json!({"entity": "term", "search": "Steuermarke"});
    let (_, found) = client.call("find_records", arguments).await;
    assert_eq!(found["total"], 0);
    let is_provision = |lead: &Value| lead["entity"] == "provision" && lead["id"] == "§ 11";
    let leads = found["elsewhere"].as_array().unwrap();
    assert!(leads.iter().any(is_provision), "{found}");

    let arguments = json!({"entity": "term", "id": "Steuermarke"});
    let (failed, error) = client.call("explain_entity", arguments).await;
    assert!(failed);
    assert!(
        error["expected"].as_str().unwrap().contains("§ 11"),
        "{error}"
    );

    let arguments = json!({"entity": "service", "id": "calw.hundesteuer"});
    let (_, service) = client.call("explain_entity", arguments).await;
    let provisions = service["provisions"].as_array().unwrap();
    let marks = json!("calw.hundesteuer/§ 11 Hundesteuermarken");
    assert!(provisions.contains(&marks), "{service}");
    let arguments = json!({"entity": "provision", "id": marks});
    let (failed, answer) = client.call("explain_entity", arguments).await;
    assert!(!failed, "{answer}");
}

#[tokio::test]
async fn records_are_found_with_the_best_match_first() {
    let client = Client::with(vec![dog_tax(), Ruleset::parse(INVENTED).unwrap()]).await;
    let (_, all) = client
        .call("find_records", json!({"entity": "service"}))
        .await;
    assert_eq!(all["total"], 2);
    let arguments = json!({"entity": "service", "search": "Was kostet die Hundesteuer?"});
    let (_, answer) = client.call("find_records", arguments).await;
    assert_eq!(answer["total"], 1);
    assert_eq!(answer["records"][0]["id"], "calw.hundesteuer");

    let arguments = json!({"entity": "term", "search": "Zucht", "limit": 1});
    let (_, answer) = client.call("find_records", arguments).await;
    assert_eq!(answer["records"].as_array().unwrap().len(), 1);
    assert_eq!(answer["records"][0]["id"], "zwinger");
    assert_eq!(answer["records"][0]["legal_ref"], "§ 7");

    let arguments = json!({"entity": "term", "search": "Fischereischein"});
    let (failed, answer) = client.call("find_records", arguments).await;
    assert!(!failed);
    assert_eq!(answer["records"], json!([]));
    assert!(answer["hint"].as_str().unwrap().contains("kampfhund"));
}

#[tokio::test]
async fn a_service_is_described_without_the_inputs_of_the_staff() {
    let client = Client::start().await;
    let arguments = json!({"entity": "service", "id": "calw.hundesteuer"});
    let (_, answer) = client.call("describe_entity", arguments).await;
    let fields = answer["fields"].as_array().unwrap();
    let find = |path: &str| fields.iter().find(|field| field["field"] == path);
    assert_eq!(find("hunde[0].rasse").unwrap()["type"], "text");
    let breeds = find("hunde[0].rasse").unwrap()["options"]
        .as_array()
        .unwrap();
    assert!(!breeds.contains(&json!("andere")), "{breeds:?}");
    assert_eq!(
        find("hunde[0].haltung_ende").unwrap()["empty_means"],
        "Die Haltung dauert an."
    );
    assert!(find("hunde[0].gefaehrlich_nach_verhalten").is_none());
    assert!(find("zuchtbuch_eintrag").is_none());
    let text = answer["answer_text"].as_str().unwrap();
    assert!(text.contains("Welche Rasse hat der Hund?"));
    assert!(!text.contains("Wann hat die Haltung geendet?"));

    let (_, answer) = client.call("list_entities", json!({})).await;
    assert_eq!(answer["entities"][1]["entity"], "term");
}

#[tokio::test]
async fn answers_in_the_persons_words_need_no_field_names() {
    let client = Client::start().await;
    let (_, mut answer) = client.evaluate(None, json!({})).await;
    let case_id = answer["case_id"].clone();
    let send = |text: &str| {
        let arguments = json!({"service": "calw.hundesteuer", "case_id": case_id, "answer": text});
        client.call("evaluate", arguments)
    };
    for (field, text) in [
        ("steuerjahr", "Für 2026."),
        ("hunde", "Zwei"),
        ("halter_ist_natuerliche_person", "Ja, privat."),
        ("haltung_in_calw", "ja"),
        ("haltung_in_weiterer_gemeinde", "Nein, nur hier."),
        ("hunde[0].rasse", "Meinen Pudel."),
        ("hunde[1].rasse", "Labrador"),
        ("hunde[0].haltung_beginn", "Seit dem 1. Mai 2020."),
        ("hunde[0].geburtsdatum", "20.11.2019"),
        ("hunde[1].haltung_beginn", "2026-03-15"),
    ] {
        assert_eq!(answer["next_question"]["field"], field);
        (_, answer) = send(text).await;
    }
    let (failed, error) = send("Etwa Anfang Januar 2024").await;
    assert!(failed);
    assert_eq!(error["field"], "hunde[1].geburtsdatum");
    let (_, answer) = send("3. Januar 2024").await;
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["result"]["jahressteuer"], 300);
    let (failed, error) = send("ja").await;
    assert!(failed);
    assert_eq!(error["field"], "answer");
}

#[tokio::test]
async fn provisions_are_given_in_their_original_wording() {
    let client = Client::start().await;
    let explain =
        |id: &str| client.call("explain_entity", json!({"entity": "provision", "id": id}));
    let (failed, answer) = explain("§ 10 Abs. 2").await;
    assert!(!failed, "{answer}");
    assert_eq!(
        answer["answer_text"],
        "§ 10 Abs. 2 (Anzeigepflicht): (2) Endet die Hundehaltung oder entfallen die \
         Voraussetzungen für eine gewährte Steuervergünstigung, so ist dies der Stadt innerhalb \
         eines Monats schriftlich anzuzeigen.\n\
         Satzung über die Erhebung der Hundesteuer, gültig ab 1. Januar 2026."
    );
    for id in ["§ 13", "§13", "calw.hundesteuer/§ 13", "Inkrafttreten"] {
        let (failed, answer) = explain(id).await;
        assert!(!failed, "{id}: {answer}");
        assert!(
            answer["answer_text"]
                .as_str()
                .unwrap()
                .contains("Diese Satzung tritt am")
        );
    }
    let (failed, error) = explain("§ 14").await;
    assert!(failed);
    assert!(
        error["expected"]
            .as_str()
            .unwrap()
            .contains("§ 10 Anzeigepflicht")
    );

    let arguments = json!({"entity": "provision", "search": "Ersatzmarke"});
    let (_, answer) = client.call("find_records", arguments).await;
    assert_eq!(answer["records"][0]["id"], "§ 11");

    let arguments = json!({"entity": "term", "id": "kampfhund"});
    let (_, answer) = client.call("explain_entity", arguments).await;
    assert_eq!(answer["law"][0]["legal_ref"], "§ 5 Abs. 3");
    assert!(
        answer["law"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Tosa Inu")
    );
}

#[tokio::test]
async fn the_same_section_of_two_laws_is_ambiguous() {
    let mut other = Ruleset::parse(INVENTED).unwrap();
    other.law = dog_tax().law;
    let client = Client::with(vec![dog_tax(), other]).await;
    let explain =
        |id: &str| client.call("explain_entity", json!({"entity": "provision", "id": id}));
    let (failed, error) = explain("§ 13").await;
    assert!(failed);
    assert_eq!(error["expected"], "calw.hundesteuer/§ 13, test.kita/§ 13");
    let (failed, answer) = explain("test.kita/§ 13").await;
    assert!(!failed);
    assert_eq!(answer["service"], "test.kita");
}

/// A case whose breed only the staff can classify.
async fn undecided_case(client: &Client) -> Value {
    let inputs = json!({
        "steuerjahr": 2026, "halter_ist_natuerliche_person": true, "haltung_in_calw": true,
        "haltung_in_weiterer_gemeinde": false, "hunde": 1, "hunde[0].rasse": "Staffordshire",
        "hunde[0].haltung_beginn": "2020-05-01", "hunde[0].geburtsdatum": "2019-11-20",
    });
    let (_, answer) = client.evaluate(None, inputs).await;
    assert_eq!(answer["status"], "human_decides");
    answer["case_id"].clone()
}

#[tokio::test]
async fn the_staff_decide_and_the_citizen_sees_the_result() {
    let citizen = Client::start().await.with_code(CITIZEN_CODE);
    let staff = citizen.with_code(CASEWORKER_CODE);
    let case_id = undecided_case(&citizen).await;
    let (_, waiting) = staff
        .call(
            "find_records",
            json!({"entity": "case", "search": "human_decides"}),
        )
        .await;
    assert_eq!(waiting["total"], 1);
    assert_eq!(waiting["records"][0]["id"], case_id);
    assert_eq!(waiting["records"][0]["wording"], "Staffordshire");

    let (_, case) = staff
        .call("get_record", json!({"entity": "case", "id": case_id}))
        .await;
    assert_eq!(case["owner"], "citizen");
    assert_eq!(case["next_question"]["field"], "hunde[0].rasse");
    let options = case["next_question"]["options"].as_array().unwrap();
    assert!(options.contains(&json!("staffordshire_bullterrier")));
    assert_eq!(case["law"][0]["legal_ref"], "§ 5 Abs. 3");

    let arguments = json!({
        "service": "calw.hundesteuer", "case_id": case_id, "answer": "Amstaff-Mischling",
        "inputs": {"hunde[0].rasse": "bullterrier", "hunde__0__rasse": "mastiff"},
    });
    let (_, answer) = staff.call("evaluate", arguments).await;
    assert_eq!(
        answer["inputs_so_far"]["hunde[0].rasse"], "kreuzung_bull_pitbull_amstaff",
        "the person's words win"
    );

    let case_id = undecided_case(&citizen).await;
    let decide = |answer: &str| {
        let arguments =
            json!({"service": "calw.hundesteuer", "case_id": case_id, "answer": answer});
        staff.call("evaluate", arguments)
    };
    let (failed, error) = decide("irgendwas").await;
    assert!(failed);
    assert!(error["expected"].as_str().unwrap().contains("andere"));
    let (_, decided) = decide("Staffordshire Bullterrier").await;
    assert_eq!(decided["result"]["jahressteuer"], 600);

    let (_, seen) = citizen.evaluate(Some(&case_id), json!({})).await;
    let seen = citizen.confirm(&seen).await;
    assert_eq!(seen["result"]["jahressteuer"], 600);
    for change in [
        json!({"hunde[0].rasse": "Pudel"}),
        json!({"hunde[0]": null}),
        json!({"hunde": null}),
    ] {
        let (failed, error) = citizen.evaluate(Some(&case_id), change).await;
        assert!(failed);
        assert_eq!(error["error"], "field_not_allowed");
    }
}

#[tokio::test]
async fn a_decision_that_names_two_breeds_is_not_guessed() {
    let citizen = Client::start().await.with_code(CITIZEN_CODE);
    let staff = citizen.with_code(CASEWORKER_CODE);
    let arguments = json!({
        "service": "calw.hundesteuer",
        "case_id": undecided_case(&citizen).await,
        "answer": "Die Mutter ist ein Bullterrier. Ordne ihn als Amstaff-Mischling ein.",
    });
    let (failed, error) = staff.call("evaluate", arguments).await;
    assert!(failed);
    assert_eq!(error["error"], "value_not_allowed");
    let hint = error["hint"].as_str().unwrap();
    assert!(hint.contains("nur die Bezeichnung"), "{hint}");
}

#[tokio::test]
async fn only_the_staff_may_enter_findings() {
    let client = Client::start().await;
    let finding = json!({"hunde": 1, "hunde[0].gefaehrlich_nach_verhalten": true});
    for client in [&client, &client.with_code(CITIZEN_CODE)] {
        let (failed, error) = client.evaluate(None, finding.clone()).await;
        assert!(failed);
        assert_eq!(error["error"], "field_not_allowed");
    }
    let staff = client.with_code(CASEWORKER_CODE);
    let (failed, answer) = staff.evaluate(None, finding).await;
    assert!(!failed);
    assert_eq!(
        answer["inputs_so_far"]["hunde[0].gefaehrlich_nach_verhalten"],
        true
    );
    let case_id = answer["case_id"].clone();
    let path = "hunde[0].gefaehrlich_nach_verhalten";
    let (_, answer) = staff.evaluate(Some(&case_id), json!({path: false})).await;
    assert!(
        answer["inputs_so_far"].get(path).is_none(),
        "the default is no finding"
    );
    let arguments = json!({"entity": "service", "id": "calw.hundesteuer"});
    let (_, answer) = staff.call("describe_entity", arguments).await;
    assert!(answer.to_string().contains("zuchtbuch_eintrag"));
}

#[tokio::test]
async fn cases_are_visible_to_their_owner_and_the_staff() {
    let anonymous = Client::start().await;
    let citizen = anonymous.with_code(CITIZEN_CODE);
    let staff = anonymous.with_code(CASEWORKER_CODE);
    let (_, answer) = staff.evaluate(None, json!({"steuerjahr": 2026})).await;
    let of_staff = answer["case_id"].clone();
    let (_, answer) = citizen.evaluate(None, json!({"steuerjahr": 2026})).await;
    let of_citizen = answer["case_id"].clone();

    for (client, case_id) in [(&citizen, &of_staff), (&anonymous, &of_citizen)] {
        let (failed, error) = client.evaluate(Some(case_id), json!({"hunde": 2})).await;
        assert!(failed);
        assert_eq!(error["error"], "unknown_case");
    }
    let get = json!({"entity": "case", "id": of_staff});
    let (_, error) = citizen.call("get_record", get.clone()).await;
    assert_eq!(error["error"], "unknown_record");
    let (_, listed) = citizen
        .call("find_records", json!({"entity": "case"}))
        .await;
    assert_eq!(listed["total"], 1);
    let (_, listed) = staff.call("find_records", json!({"entity": "case"})).await;
    assert_eq!(listed["total"], 2);

    for (tool, arguments) in [
        ("get_record", get),
        ("find_records", json!({"entity": "case"})),
    ] {
        let (failed, error) = anonymous.call(tool, arguments).await;
        assert!(failed);
        assert_eq!(error["error"], "key_required");
    }
    let listed = anonymous.request("tools/list", json!({})).await;
    assert!(!tool_names(&listed).contains(&"get_record"));
    let listed = citizen.request("tools/list", json!({})).await;
    assert!(tool_names(&listed).contains(&"get_record"));
}

#[tokio::test]
async fn a_wrong_code_is_refused() {
    let client = Client::start().await;
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}});
    for value in [
        "Bearer falsch",
        "Bearer",
        "Basic buerger-demo",
        "buerger-demo",
    ] {
        let header = format!("Authorization: {value}\r\n");
        let (status, body) = client.post(&header, &body).await;
        assert!(status.contains("401"), "{value}: {status}");
        assert!(body.contains("key_invalid"));
    }
}

#[tokio::test]
async fn the_log_names_fields_but_no_values() {
    let client = Client::start().await.with_code(CITIZEN_CODE);
    let inputs =
        json!({"steuerjahr": 2026, "hunde": 1, "hunde[0].rasse": "Labrador", "Geheimnis": "x"});
    let (_, answer) = client.evaluate(None, inputs).await;
    client.call("calculate", json!({"expression": "1 +"})).await;
    let log = std::fs::read_to_string(log_path(client.port)).unwrap();
    let entries: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        entries[0],
        json!({
            "time": "1970-01-01T00:00:00Z",
            "role": "citizen",
            "tool": "evaluate",
            "case_id": answer["case_id"],
            "version": "calw.hundesteuer@2026-01-01",
            "status": "inputs_missing",
            "fields": ["hunde", "hunde[0].rasse", "steuerjahr"],
        })
    );
    assert_eq!(entries[1]["status"], "invalid_expression");
    assert!(!log.contains("Labrador") && !log.contains("Geheimnis"));
}

async fn start_with(client: &Client, service: &str, message: &str) -> Value {
    let arguments = json!({"service": service, "message": message});
    client.call("evaluate", arguments).await.1
}

#[tokio::test]
async fn the_first_message_saves_questions_and_is_confirmed() {
    let client = Client::start().await;
    let message = "Mein Dackel ist am 10. August 2026 gestorben. Was zahle ich noch für 2026?";
    let mut answer = start_with(&client, "calw.hundesteuer", message).await;
    for (field, words) in [
        ("halter_ist_natuerliche_person", "Ja, privat."),
        ("haltung_in_calw", "Ja."),
        ("haltung_in_weiterer_gemeinde", "Nein."),
        (
            "hunde[0].haltung_beginn",
            "Seit dem 1. Juli 2022, geboren am 10. April 2022.",
        ),
    ] {
        assert_eq!(answer["next_question"]["field"], field, "{answer}");
        answer = client.answer(&answer, words).await.1;
    }
    // A repeated message changes nothing any more.
    let arguments = json!({
        "service": "calw.hundesteuer", "case_id": answer["case_id"],
        "message": "Ich habe zwei Hunde. Was zahle ich für 2027?",
    });
    let (_, answer) = client.call("evaluate", arguments).await;
    let question = answer["next_question"]["question"].as_str().unwrap();
    assert_eq!(
        question,
        "Ich habe verstanden: Es geht um das Kalenderjahr 2026. Zahl der Hunde: 1. \
         Geburtsdatum des Hundes: 10. April 2022. \
         Beginn der Haltung: 1. Juli 2022. Ende der Haltung: 10. August 2026. \
         Rasse des Hundes: Dackel. Ich gehe davon aus: Es ist keine Steuerbefreiung beantragt. \
         Es ist keine Zwingersteuer beantragt. Stimmt das?"
    );

    // Something understood is put right in passing and confirmed again.
    let (_, answer) = client
        .answer(&answer, "Nein, mein Hund war ein Beagle.")
        .await;
    assert_eq!(answer["inputs_so_far"]["hunde[0].rasse"], "Beagle");
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["result"]["jahressteuer"], 80);
    let told = answer["answer_text"].as_str().unwrap();
    assert!(!told.contains("Beagle"), "{told}");
}

#[tokio::test]
async fn a_remark_without_a_day_is_asked_about_before_the_result() {
    let client = Client::start().await;
    let message = "Mein Hund ist vor Kurzem gestorben. Was zahle ich für 2026?";
    let answer = start_with(&client, "calw.hundesteuer", message).await;
    let mut inputs: Value = serde_json::from_str(COMPLETE).unwrap();
    inputs["hunde[0].rasse"] = json!("Beagle");
    let (_, answer) = client.evaluate(Some(&answer["case_id"]), inputs).await;
    assert_eq!(
        answer["next_question"]["field"], "hunde[0].haltung_ende",
        "{answer}"
    );
}

#[tokio::test]
async fn a_service_is_found_in_a_sentence_or_asked_for_once_more() {
    let fees = "../../verfahren/verwaltungsgebuehren/2025/regelsatz.yaml";
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(fees);
    let client = Client::with(vec![Ruleset::load(&path).unwrap()]).await;
    let start = |message| start_with(&client, "calw.verwaltungsgebuehren", message);

    let answer = start("Ich möchte ein Gewerbe anmelden. Was kostet das bei der Stadt?").await;
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["result"]["gebuehr"], 28, "{answer}");

    let answer = start("Was kostet eine Kopie meiner Meldebescheinigung?").await;
    assert_eq!(answer["next_question"]["field"], "leistung");
    let (failed, error) = client
        .answer(&answer, "Eine Kopie meiner Meldebescheinigung.")
        .await;
    assert!(failed);
    let hint = error["hint"].as_str().unwrap();
    assert!(hint.contains("Kopie oder Meldebescheinigung?"), "{hint}");
    // The second time a human has to decide.
    let (_, answer) = client.answer(&answer, "Na, die beglaubigte.").await;
    assert_eq!(answer["status"], "human_decides");
}

/// A dog kept since 2022, of which only the end is still open.
async fn ended(client: &Client, end: &str) -> Value {
    let mut inputs: Value = serde_json::from_str(COMPLETE).unwrap();
    inputs["hunde[0].rasse"] = json!("Beagle");
    inputs["hunde[0].haltung_ende"] = json!(end);
    client.evaluate(None, inputs).await.1
}

#[tokio::test]
async fn a_rough_date_suffices_if_every_day_gives_the_same_result() {
    let client = Client::start().await;
    // Any day in August ends the tax with that month.
    let answer = ended(&client, "im August 2026").await;
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["result"]["jahressteuer"], 80, "{answer}");
    let steps = answer["explanation"].to_string();
    let end = "Die Haltung endete am 1. August 2026 oder später (spätestens 31. August 2026).";
    assert!(steps.contains(end), "{steps}");
    // The deadline depends on the day and is left out.
    let deadlines = answer["deadlines"].to_string();
    assert!(!deadlines.contains("anzeige_ende"), "{deadlines}");
    let exact = ended(&client, "2026-08-10").await;
    let exact = client.confirm(&exact).await;
    assert!(exact["deadlines"].to_string().contains("anzeige_ende"));

    let answer = ended(&client, "zwischen Juli und August").await;
    assert_eq!(answer["error"], "invalid_format");

    // Here it matters.
    let answer = ended(&client, "2026-07-20/2026-08-05").await;
    let next = &answer["next_question"];
    assert_eq!(next["field"], "hunde[0].haltung_ende", "{answer}");
    let question = next["question"].as_str().unwrap();
    assert!(question.starts_with("Hier kommt es auf den genauen Tag an."));
    let (_, answer) = client.answer(&answer, "Am 3. August 2026.").await;
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["result"]["jahressteuer"], 80);
}

#[tokio::test]
async fn an_application_needs_the_exact_day() {
    let client = Client::start().await.with_code(CITIZEN_CODE);
    let answer = ended(&client, "im August 2026").await;
    let answer = client.confirm(&answer).await;
    let arguments = json!({"case_id": answer["case_id"]});
    let (failed, error) = client.call("propose_submission", arguments).await;
    assert!(failed);
    assert_eq!(error["field"], "hunde[0].haltung_ende");
}

#[tokio::test]
async fn the_help_explains_every_tool_and_argument() {
    let help = include_str!("../../chat/src/help.html");
    let client = with_all_services().await.with_code(CITIZEN_CODE);
    let response = client.request("tools/list", json!({})).await;
    let tools = response["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 9);
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let start = format!("<h3 id=\"werkzeug-{name}\">");
        let (_, rest) = help.split_once(&start).unwrap_or_else(|| panic!("{name}"));
        let (section, _) = rest.split_once("data-tool").unwrap();
        let arguments = tool["inputSchema"]["properties"].as_object().unwrap();
        for argument in arguments.keys() {
            let shown = format!("<code>{argument}</code>");
            assert!(section.contains(&shown), "{name}: {argument}");
        }
    }
}

#[tokio::test]
async fn a_breed_is_chosen_or_told_in_own_words() {
    let client = Client::start().await;
    let ask = || async {
        let message = "Wie viel Hundesteuer zahle ich 2026 für einen Hund?";
        let arguments = json!({"service": "calw.hundesteuer", "message": message});
        let mut asked = client.call("evaluate", arguments).await.1;
        while asked["next_question"]["type"] == "bool" {
            asked = client.answer(&asked, "Ja.").await.1;
        }
        assert_eq!(asked["next_question"]["field"], "hunde[0].rasse", "{asked}");
        asked
    };
    let asked = ask().await;
    let options = asked["next_question"]["options"].as_array().unwrap();
    assert!(options.contains(&json!("Dackel")));
    let other = options.last().unwrap().as_str().unwrap();
    assert_eq!(other, "Andere Rasse oder Mischling");
    let (failed, answer) = client.answer(&asked, "Dackel").await;
    assert!(!failed, "{answer}");
    assert_eq!(answer["inputs_so_far"]["hunde[0].rasse"], "Dackel");

    for (words, status) in [
        ("Bullterrier", "inputs_missing"),
        ("Staffordshire-Mischling", "human_decides"),
    ] {
        let (_, again) = client.answer(&ask().await, other).await;
        assert_eq!(again["next_question"]["field"], "hunde[0].rasse", "{again}");
        assert!(again["next_question"].get("options").is_none(), "{again}");
        let (failed, answer) = client.answer(&again, words).await;
        assert!(!failed, "{answer}");
        assert_eq!(answer["inputs_so_far"]["hunde[0].rasse"], words);
        assert_eq!(answer["status"], status, "{answer}");
    }
}

/// What the police ordinance says to a first message and the answers to it.
async fn ordinance(client: &Client, message: &str, answers: &[(&str, &str)]) -> Value {
    let start = json!({"service": "calw.polizeiverordnung", "message": message});
    let (failed, mut answer) = client.call("evaluate", start).await;
    assert!(!failed, "{answer}");
    let case_id = answer["case_id"].clone();
    for (field, said) in answers {
        assert_eq!(answer["next_question"]["field"], *field, "{answer}");
        let arguments = json!({
            "service": "calw.polizeiverordnung", "case_id": case_id, "answer": said,
        });
        (_, answer) = client.call("evaluate", arguments).await;
    }
    answer
}

#[tokio::test]
async fn a_time_of_day_is_understood() {
    let client = with_all_services().await;
    let saturday = "Darf ich am Samstag um 19 Uhr bohren?";
    let asked = ordinance(&client, saturday, &[]).await;
    let question = asked["next_question"]["question"].as_str().unwrap();
    assert!(question.contains("19:00 Uhr"), "{asked}");
    let answer = ordinance(&client, saturday, &[("annahmen", "Ja")]).await;
    assert_eq!(answer["status"], "computed", "{answer}");
    let text = answer["answer_text"].as_str().unwrap();
    assert!(
        text.contains("Um 19:00 Uhr") && text.contains("erlaubt"),
        "{text}"
    );

    let evening = [
        ("tag", "Am Freitag"),
        ("uhrzeit", "bis abends"),
        ("uhrzeit", "Um 9 Uhr abends."),
        ("annahmen", "Ja"),
    ];
    let answer = ordinance(&client, "Darf ich noch bohren?", &evening).await;
    let text = answer["answer_text"].as_str().unwrap();
    assert!(
        text.contains("verboten") && !text.contains("erlaubt nach"),
        "{text}"
    );
    assert_eq!(answer["inputs_so_far"]["uhrzeit"], "21:00", "{answer}");

    // On a Sunday the time makes no difference.
    let sunday = [("annahmen", "Ja")];
    let answer = ordinance(&client, "Darf ich sonntags den Rasen mähen?", &sunday).await;
    assert_eq!(answer["result"]["bewertung"], "verboten", "{answer}");
}

#[tokio::test]
async fn the_answer_has_only_the_sentences_that_apply() {
    let client = with_all_services().await;
    let yes = [("annahmen", "Ja")];
    let answer = ordinance(&client, "Was kostet eine weggeworfene Kippe?", &yes).await;
    let text = answer["answer_text"].as_str().unwrap();
    assert!(text.contains("Verwarnungsgeld beträgt 30 Euro"), "{text}");
    assert!(!text.contains("Leine") && !text.contains("  "), "{text}");

    let answer = ordinance(&client, "Muss mein Hund im Park an die Leine?", &yes).await;
    let text = answer["answer_text"].as_str().unwrap();
    assert!(
        text.contains("an die Leine") && !text.contains("Verwarnungsgeld"),
        "{text}"
    );

    let answer = ordinance(&client, "Die Kneipe nebenan ist zu laut.", &yes).await;
    let text = answer["answer_text"].as_str().unwrap();
    assert!(text.contains("beurteilt die Ortspolizeibehörde"), "{text}");
    assert_eq!(answer["result"]["bewertung"], "einzelfall", "{answer}");
}

#[tokio::test]
async fn a_provision_with_a_letter_is_found() {
    let client = with_all_services().await;
    let arguments = json!({"entity": "provision", "id": "§ 16 Abs. 1a Polizeiverordnung"});
    let (failed, answer) = client.call("explain_entity", arguments).await;
    assert!(!failed, "{answer}");
    assert!(answer.to_string().contains("Tabakwaren"), "{answer}");
}
