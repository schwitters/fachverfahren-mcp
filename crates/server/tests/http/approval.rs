//! Drafts and their approval, which only the approval page can give.

use std::path::Path;

use fachverfahren_rules::Ruleset;
use fachverfahren_server::{APPROVAL_CODE, CASEWORKER_CODE, CITIZEN_CODE, CaseStore};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{Client, dog_tax, log_path, tool_names, undecided_case};

/// A browser on the approval page.
struct Browser {
    port: u16,
    cookie: String,
}

impl Browser {
    /// Returns the whole response, headers included.
    async fn send(&self, method: &str, path: &str, origin: &str, form: &str) -> String {
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {origin}\r\n\
             Cookie: {}\r\nContent-Type: application/x-www-form-urlencoded\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{form}",
            self.port,
            self.cookie,
            form.len()
        );
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    }

    async fn get(&self, path: &str) -> String {
        self.send("GET", path, "", "").await
    }

    async fn post(&self, path: &str, form: &str) -> String {
        let origin = format!("http://127.0.0.1:{}", self.port);
        self.send("POST", path, &origin, form).await
    }

    fn anonymous(client: &Client) -> Self {
        Self {
            port: client.approval_port,
            cookie: String::new(),
        }
    }

    async fn signed_in(client: &Client) -> Self {
        let mut browser = Self::anonymous(client);
        let response = browser
            .post("/login", &format!("code={APPROVAL_CODE}"))
            .await;
        assert!(response.starts_with("HTTP/1.1 303"), "{response}");
        let (_, cookie) = response.split_once("set-cookie: ").unwrap();
        assert!(cookie.contains("HttpOnly; SameSite=Strict"), "{cookie}");
        browser.cookie = cookie.split(';').next().unwrap().to_owned();
        browser
    }
}

async fn computed_case(client: &Client) -> Value {
    let inputs = json!({
        "steuerjahr": 2026, "halter_ist_natuerliche_person": true, "haltung_in_calw": true,
        "haltung_in_weiterer_gemeinde": false, "hunde": 1, "hunde[0].rasse": "Pudel",
        "hunde[0].haltung_beginn": "2020-05-01", "hunde[0].geburtsdatum": "2019-11-20",
    });
    let (_, answer) = client.evaluate(None, inputs).await;
    let answer = client.confirm(&answer).await;
    assert_eq!(answer["status"], "computed");
    answer["case_id"].clone()
}

async fn propose(client: &Client, case_id: &Value) -> (bool, Value) {
    let arguments = json!({"case_id": case_id});
    client.call("propose_submission", arguments).await
}

/// The path of a new draft.
async fn draft(client: &Client) -> String {
    let (failed, answer) = propose(client, &computed_case(client).await).await;
    assert!(!failed, "{answer}");
    format!("/drafts/{}", answer["draft_id"].as_str().unwrap())
}

#[tokio::test]
async fn a_citizen_approves_a_draft_on_the_page() {
    let citizen = Client::start().await.with_code(CITIZEN_CODE);
    let case_id = computed_case(&citizen).await;
    let (failed, answer) = propose(&citizen, &case_id).await;
    assert!(!failed, "{answer}");
    let path = format!("/drafts/{}", answer["draft_id"].as_str().unwrap());
    assert_eq!(answer["status"], "created");
    assert_eq!(
        answer["approval_url"],
        format!("http://approval.test{path}")
    );
    assert_eq!(answer["valid_until"], "1970-01-08");

    let browser = Browser::signed_in(&citizen).await;
    assert!(browser.get("/").await.contains(&path));
    let page = browser.get(&path).await;
    for text in [
        "beträgt die Hundesteuer 120 Euro",
        "calw.hundesteuer@2026-01-01",
        "Hund 1: Welche Rasse hat der Hund?",
        ">Pudel<",
        ">1. Mai 2020<",
        ">2026<",
        ">ja<",
        ">Assistent<",
        "content-security-policy: default-src 'none'",
    ] {
        assert!(page.contains(text), "{text} is missing in {page}");
    }

    let response = browser.post(&format!("{path}/approve"), "").await;
    assert!(response.contains(&format!("location: {path}")));
    let page = browser.get(&path).await;
    assert!(page.contains("Der Antrag ist gestellt. Er hat die Nummer a_"));
    assert!(!page.contains("Freigeben</button>"));
    assert!(!browser.get("/").await.contains(&path));

    let get = json!({"entity": "case", "id": case_id});
    let (_, answer) = citizen.call("get_record", get).await;
    assert_eq!(answer["draft"]["status"], "approved");
    let (_, again) = propose(&citizen, &case_id).await;
    assert_eq!(again["status"], "approved", "no second application");
    let log = std::fs::read_to_string(log_path(citizen.port)).unwrap();
    assert!(log.contains("\"tool\":\"approve\"") && !log.contains("Pudel"));
}

#[tokio::test]
async fn nobody_but_the_signed_in_citizen_approves() {
    let citizen = Client::start().await.with_code(CITIZEN_CODE);
    let path = draft(&citizen).await;
    let approve = format!("{path}/approve");

    let mut stranger = Browser::anonymous(&citizen);
    for code in [CITIZEN_CODE, CASEWORKER_CODE, ""] {
        let response = stranger.post("/login", &format!("code={code}")).await;
        assert!(response.starts_with("HTTP/1.1 401"), "{code}: {response}");
        assert!(!response.contains("set-cookie"));
    }
    stranger.cookie = format!("approval_session={CITIZEN_CODE}");
    for page in [stranger.get(&path).await, stranger.post(&approve, "").await] {
        assert!(page.contains("Code für die Freigabe"));
        assert!(!page.contains("Pudel") && !page.contains("Euro"));
    }

    let browser = Browser::signed_in(&citizen).await;
    for origin in ["", "null", "http://127.0.0.1:1", "http://example.com"] {
        let response = browser.send("POST", &approve, origin, "").await;
        assert!(response.starts_with("HTTP/1.1 403"), "{origin}: {response}");
    }
    let missing = browser.get("/drafts/d_0").await;
    assert!(missing.starts_with("HTTP/1.1 404"));
    let page = browser.get(&path).await;
    assert!(page.contains("noch nicht abgesendet"), "it is still open");

    browser.post("/logout", "").await;
    let page = browser.get(&path).await;
    assert!(page.contains("Code für die Freigabe"));
}

#[tokio::test]
async fn a_discarded_draft_stays_discarded() {
    let citizen = Client::start().await.with_code(CITIZEN_CODE);
    let path = draft(&citizen).await;
    let browser = Browser::signed_in(&citizen).await;
    browser.post(&format!("{path}/discard"), "").await;
    browser.post(&format!("{path}/approve"), "").await;
    let page = browser.get(&path).await;
    assert!(page.contains("wurde verworfen"));
}

#[tokio::test]
async fn only_citizens_propose_and_only_results_they_know() {
    let citizen = Client::start().await.with_code(CITIZEN_CODE);
    let staff = citizen.with_code(CASEWORKER_CODE);
    let anonymous = Client {
        authorization: String::new(),
        ..citizen.with_code("")
    };
    let case_id = undecided_case(&citizen).await;
    let (_, error) = propose(&citizen, &case_id).await;
    assert_eq!(error["error"], "case_not_computed");

    let decision = json!({"service": "calw.hundesteuer", "case_id": case_id, "answer": "Amstaff"});
    let (_, answer) = staff.call("evaluate", decision).await;
    assert_eq!(answer["status"], "computed");
    let (_, error) = propose(&citizen, &case_id).await;
    assert_eq!(error["error"], "case_not_computed");
    let (_, error) = propose(&staff, &case_id).await;
    assert_eq!(error["error"], "role_not_allowed");
    let (_, error) = propose(&anonymous, &case_id).await;
    assert_eq!(error["error"], "key_required");

    let (_, answer) = citizen.evaluate(Some(&case_id), json!({})).await;
    let answer = citizen.confirm(&answer).await;
    assert_eq!(answer["result"]["jahressteuer"], 600);
    let (failed, answer) = propose(&citizen, &case_id).await;
    assert!(!failed, "{answer}");
    let browser = Browser::signed_in(&citizen).await;
    let path = format!("/drafts/{}", answer["draft_id"].as_str().unwrap());
    let page = browser.get(&path).await;
    assert!(page.contains(">Sachbearbeitung<"), "{page}");

    for (client, offers) in [(&citizen, true), (&staff, false), (&anonymous, false)] {
        let tools = client.request("tools/list", json!({})).await;
        assert_eq!(tool_names(&tools).contains(&"propose_submission"), offers);
    }
}

/// The dog tax with another wording of the result, as after an amendment.
fn amended_dog_tax(directory: &Path) -> Ruleset {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren/hundesteuer/2026");
    let name = "regelsatz.yaml";
    let text = std::fs::read_to_string(source.join(name)).unwrap();
    let amended = text.replace("beträgt die Hundesteuer", "beträgt die neue Hundesteuer");
    assert_ne!(amended, text);
    std::fs::create_dir_all(directory).unwrap();
    let law = "satzung.md";
    std::fs::copy(source.join(law), directory.join(law)).unwrap();
    std::fs::write(directory.join(name), amended).unwrap();
    Ruleset::load(&directory.join(name)).unwrap()
}

#[tokio::test]
async fn a_draft_from_before_an_amendment_cannot_be_approved() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("amended");
    // Cleaned up before the test: afterwards the servers still have the
    // database open, and Windows does not delete open files.
    if directory.exists() {
        std::fs::remove_dir_all(&directory).unwrap();
    }
    let amended = amended_dog_tax(&directory);
    let database = directory.join("cases.db");
    let store = || CaseStore::open(&database).unwrap();
    let before = Client::with_store(vec![dog_tax()], store()).await;
    let path = draft(&before.with_code(CITIZEN_CODE)).await;

    let after = Client::with_store(vec![amended], store()).await;
    let browser = Browser::signed_in(&after).await;
    browser.post(&format!("{path}/approve"), "").await;
    let page = browser.get(&path).await;
    assert!(page.contains("Die Regeln haben sich seit diesem Entwurf geändert"));
    assert!(!page.contains("Freigeben</button>"));
    assert!(!page.contains("Antrag ist gestellt"));
}
