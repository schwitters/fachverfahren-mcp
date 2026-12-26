//! Inputs from a register: the property tax with an invented cadastre.
#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, Utc};
use fachverfahren_import::{Description, Import, ImportError, Query, Service};
use fachverfahren_rules::Ruleset;
use fachverfahren_server::{Caller, CaseStore, Evaluator, Registers, Request, ServiceCatalog};
use serde_json::{Map, Value, json};

const SERVICE: &str = "calw.grundsteuer";

/// The layers of `imports/kataster-calw.yaml`, but from files.
const IMPORT: &str = "
language: geo-import/1
source: { id: test, title: Test, licence: free, attribution: 'Quelle: Testamt', crs: 25832 }
layers:
  - { name: flurstueck, file: parcels.json, key: [id], fields: { gemarkung: g, nummer: n, flaeche: f } }
  - { name: adresse, file: addresses.json, key: [id], fields: { strasse: s, hausnummer: h } }
  - { name: zuordnung, file: links.json, key: [o, a], fields: { objekt: o, adresse: a } }
";

struct NoService;

impl Service for NoService {
    fn fetch(&self, _: &Query) -> Result<Vec<u8>, ImportError> {
        panic!("all layers are files");
    }
}

fn collection(objects: &[Value]) -> String {
    let feature = |properties: &Value| json!({"geometry": {"type": "Point", "coordinates": [1, 2]}, "properties": properties});
    let features: Vec<Value> = objects.iter().map(feature).collect();
    let crs = json!({"properties": {"name": "EPSG:25832"}});
    json!({"type": "FeatureCollection", "crs": crs, "features": features}).to_string()
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A folder with the real description of the register, but invented data.
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("registers-{name}"));
    for part in ["model", "data"] {
        fs::create_dir_all(folder.join(part)).unwrap();
    }
    for file in ["model.yaml", "kataster-calw.yaml"] {
        let file = Path::new("model").join(file);
        fs::copy(repository().join(&file), folder.join(&file)).unwrap();
    }
    folder
}

fn with_data(name: &str) -> PathBuf {
    let folder = folder(name);
    let data = folder.join("data");
    let write = |file: &str, objects: &[Value]| {
        fs::write(data.join(file), collection(objects)).unwrap();
    };
    write(
        "parcels.json",
        &[
            json!({"id": "p1", "g": "Oberdorf", "n": "12", "f": 500}),
            json!({"id": "p2", "g": "Oberdorf", "n": "185/3", "f": 1373}),
            json!({"id": "p3", "g": "Unterdorf", "n": "185/3", "f": 90}),
        ],
    );
    write(
        "addresses.json",
        &[
            json!({"id": "a1", "s": "Lindenstraße", "h": "9"}),
            json!({"id": "a2", "s": "Lindenstraße", "h": "11"}),
            json!({"id": "a3", "s": "Heide", "h": null}),
        ],
    );
    write(
        "links.json",
        &[
            json!({"o": "p1", "a": "a1"}),
            json!({"o": "p2", "a": "a2"}),
            json!({"o": "building", "a": "a1"}),
            json!({"o": "p3", "a": "a3"}),
        ],
    );
    let import = Import {
        description: &Description::parse(IMPORT).unwrap(),
        folder: &data,
        service: &NoService,
        now: "2026-12-26T12:00:00Z".parse().unwrap(),
    };
    import.run(&data.join("kataster-calw.gpkg")).unwrap();
    folder
}

fn ruleset() -> Ruleset {
    Ruleset::load(&repository().join("verfahren/grundsteuer/2025/regelsatz.yaml")).unwrap()
}

/// A case as the model continues it.
struct Dialog {
    evaluator: Evaluator,
    caller: Caller,
    case_id: Option<String>,
}

impl Dialog {
    fn new(folder: &Path) -> Self {
        let registers = Registers::load(&folder.join("model")).unwrap();
        registers.check(&ruleset()).unwrap();
        let services = ServiceCatalog::new(vec![ruleset()]);
        let store = CaseStore::in_memory().unwrap();
        Self {
            evaluator: Evaluator::new(services, store, registers),
            caller: Caller::Citizen,
            case_id: None,
        }
    }

    fn send(&mut self, message: Option<&str>, answer: Option<&str>, changes: Value) -> Value {
        let answer = answer.map(|answer| json!(answer));
        let changes: Map<String, Value> = changes.as_object().cloned().unwrap();
        let request = Request {
            service: SERVICE,
            case_id: self.case_id.as_deref(),
            changes: &changes,
            message,
            answer: answer.as_ref(),
            as_of: None,
            caller: self.caller,
            is_service_chosen: true,
        };
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let sent = self
            .evaluator
            .evaluate(&request, DateTime::<Utc>::UNIX_EPOCH, today);
        let answer = sent.unwrap_or_else(|error| error);
        self.case_id = answer["case_id"].as_str().map(str::to_owned);
        answer
    }

    /// Begins a case and goes on until the first question about the plot.
    fn begin(&mut self, message: &str) -> Value {
        let first = self.send(Some(message), None, json!({}));
        assert_eq!(
            first["next_question"]["field"], "messbetrag_bekannt",
            "{first}"
        );
        self.answer("Nein.")
    }

    fn answer(&mut self, answer: &str) -> Value {
        self.send(None, Some(answer), json!({}))
    }

    /// Answers everything after the area.
    fn finish(&mut self) -> Value {
        self.answer("200");
        self.answer("Ja, wir wohnen dort.")
    }
}

fn asked(answer: &Value) -> &str {
    answer["next_question"]["field"]
        .as_str()
        .unwrap_or_default()
}

fn question(answer: &Value) -> &str {
    let question = &answer["next_question"]["question"];
    question.as_str().unwrap_or_default()
}

#[test]
fn an_address_in_the_first_message_yields_the_area() {
    let mut dialog = Dialog::new(&with_data("message"));
    let answer = dialog.begin("Was kostet mein Haus in der Lindenstr. 9 an Grundsteuer?");
    assert_eq!(asked(&answer), "bodenrichtwert", "{answer}");
    let answer = dialog.finish();
    assert_eq!(asked(&answer), "annahmen", "{answer}");
    let told = "Ich habe nachgesehen: Zu „Lindenstraße 9“ gehört das Flurstück 12 in der \
                Gemarkung Oberdorf, Fläche: 500 Quadratmeter";
    assert!(question(&answer).contains(told), "{answer}");
    assert!(question(&answer).contains("nur Ihr Anteil"), "{answer}");
    let answer = dialog.answer("Ja, das stimmt.");
    assert_eq!(answer["status"], "computed", "{answer}");
    assert_eq!(answer["result"]["jahressteuer"], 436.8);
    let source = answer["explanation"][0]["text"].as_str().unwrap();
    assert!(
        source.contains("Stand 26. Dezember 2026. Quelle: Testamt"),
        "{source}"
    );
}

#[test]
fn the_server_asks_where_the_plot_is() {
    let mut dialog = Dialog::new(&with_data("question"));
    let answer = dialog.begin("Wie viel Grundsteuer zahle ich für mein Haus?");
    assert_eq!(asked(&answer), "lage", "{answer}");
    // Two districts have this parcel.
    let answer = dialog.answer("Flurstück 185/3");
    assert_eq!(answer["error"], "value_not_allowed", "{answer}");
    let options = json!(["Oberdorf 185/3", "Unterdorf 185/3"]);
    assert_eq!(answer["next_question"]["options"], options);
    let answer = dialog.answer("Unterdorf 185/3");
    assert_eq!(asked(&answer), "bodenrichtwert", "{answer}");
    assert_eq!(answer["inputs_so_far"]["flaeche"], 90);
}

#[test]
fn without_a_match_the_server_asks_for_the_area() {
    let mut dialog = Dialog::new(&with_data("unknown"));
    dialog.begin("Wie viel Grundsteuer zahle ich für mein Haus?");
    let answer = dialog.answer("Lange Gasse 9");
    assert_eq!(asked(&answer), "lage", "{answer}");
    let answer = dialog.answer("Doch, Lindenstraße 10");
    assert_eq!(asked(&answer), "flaeche", "{answer}");
    assert!(
        question(&answer).contains("keinen eindeutigen Eintrag"),
        "{answer}"
    );
    // The number of a street nobody knows is no area either.
    let answer = dialog.answer("Lange Gasse 9");
    assert_eq!(answer["error"], "value_not_allowed", "{answer}");
    assert_eq!(asked(&answer), "flaeche", "{answer}");
    // Now they notice the mistake.
    let answer = dialog.answer("Lindenstraße 11");
    assert_eq!(asked(&answer), "bodenrichtwert", "{answer}");
    assert_eq!(answer["inputs_so_far"]["flaeche"], 1373);
}

#[test]
fn nobody_has_to_say_where_the_plot_is() {
    for (reply, area) in [
        ("Das weiß ich nicht.", None),
        ("Das möchte ich nicht sagen.", None),
        ("Es sind 640 Quadratmeter.", Some(640)),
        ("ca. 640", Some(640)),
        ("640m²", Some(640)),
    ] {
        let mut dialog = Dialog::new(&with_data("private"));
        dialog.begin("Wie viel Grundsteuer zahle ich für mein Haus?");
        let answer = dialog.answer(reply);
        let next = if area.is_some() {
            "bodenrichtwert"
        } else {
            "flaeche"
        };
        assert_eq!(asked(&answer), next, "{reply}: {answer}");
        let known = answer["inputs_so_far"].get("flaeche");
        assert_eq!(known, area.map(|area| json!(area)).as_ref(), "{reply}");
        assert!(answer["inputs_so_far"].get("lage").is_none(), "{reply}");
    }
}

#[test]
fn a_wrong_area_is_replaced_by_the_persons_own() {
    let mut dialog = Dialog::new(&with_data("wrong"));
    dialog.begin("Grundsteuer für meine Wohnung, Lindenstraße 9");
    dialog.finish();
    let answer = dialog.answer("Nein, die Quadratmeter stimmen nicht.");
    assert_eq!(asked(&answer), "flaeche", "{answer}");
    let answer = dialog.answer("100 Quadratmeter");
    assert_eq!(asked(&answer), "annahmen", "{answer}");
    assert!(!question(&answer).contains("nachgesehen"), "{answer}");
    let answer = dialog.answer("Ja.");
    assert_eq!(answer["status"], "computed", "{answer}");
    assert_eq!(answer["inputs_so_far"]["flaeche"], 100);
    let explanation = answer["explanation"].to_string();
    assert!(!explanation.contains("Testamt"), "{explanation}");
}

#[test]
fn another_address_changes_the_area_and_has_to_be_confirmed() {
    let mut dialog = Dialog::new(&with_data("corrected"));
    dialog.begin("Grundsteuer für mein Haus, Lindenstraße 9");
    dialog.finish();
    let answer = dialog.answer("Nein, es ist die Lindenstraße 11.");
    assert_eq!(asked(&answer), "annahmen", "{answer}");
    assert!(question(&answer).contains("1.373 Quadratmeter"), "{answer}");
    let answer = dialog.answer("Ja.");
    assert_eq!(answer["status"], "computed", "{answer}");
    let answer = dialog.send(None, None, json!({"lage": "Lindenstraße 9"}));
    assert_eq!(asked(&answer), "annahmen", "{answer}");
    assert!(question(&answer).contains("500 Quadratmeter"), "{answer}");
}

#[test]
fn an_area_that_is_not_needed_disappears() {
    let mut dialog = Dialog::new(&with_data("needless"));
    dialog.begin("Grundsteuer für mein Haus, Lindenstraße 9");
    let changes = json!({"messbetrag_bekannt": true, "messbetrag": 91});
    let answer = dialog.send(None, None, changes);
    assert!(answer["inputs_so_far"].get("flaeche").is_none(), "{answer}");
    assert!(!answer.to_string().contains("nachgesehen"), "{answer}");
}

#[test]
fn the_staff_see_the_source_without_confirming_it() {
    let mut dialog = Dialog::new(&with_data("staff"));
    dialog.caller = Caller::Caseworker;
    let inputs = json!({
        "grundbesitz": "grundstueck", "messbetrag_bekannt": false, "lage": "Lindenstr. 9",
        "bodenrichtwert": 200, "ueberwiegend_wohnen": true,
    });
    let answer = dialog.send(None, None, inputs);
    assert_eq!(answer["status"], "computed", "{answer}");
    assert!(
        answer["explanation"].to_string().contains("Testamt"),
        "{answer}"
    );
}

#[test]
fn without_the_file_everything_is_asked_as_before() {
    let folder = folder("missing");
    let registers = Registers::load(&folder.join("model")).unwrap();
    assert_eq!(registers.refused.len(), 1);
    assert_eq!(registers.overview().count(), 0);
    let mut dialog = Dialog::new(&folder);
    let answer = dialog.begin("Grundsteuer für mein Haus, Lindenstraße 9");
    assert_eq!(asked(&answer), "flaeche", "{answer}");
}

#[test]
fn faulty_descriptions_are_refused() {
    let folder = with_data("faulty");
    let file = folder.join("model/kataster-calw.yaml");
    let text = fs::read_to_string(&file).unwrap();
    for (old, new, reason) in [
        ("register/1", "register/2", "language"),
        ("object: Grundstueck", "object: Hund", "object"),
        ("flaeche: flaeche", "farbe: flaeche", "farbe"),
        ("flaeche: flaeche", "flaeche: groesse", "groesse"),
        ("{gemarkung}", "{kreis}", "kreis"),
        ("layer: flurstueck\nattr", "layer: flur\nattr", "flur"),
        ("    through:", "    durch:", "durch"),
    ] {
        assert!(text.contains(old), "{old}");
        fs::write(&file, text.replacen(old, new, 1)).unwrap();
        let registers = Registers::load(&folder.join("model")).unwrap();
        let (_, error) = registers.refused.first().unwrap();
        assert!(error.to_string().contains(reason), "{new}: {error}");
    }
}

#[test]
fn a_ruleset_may_only_use_attributes_of_the_model() {
    let folder = folder("model");
    let file = folder.join("model/model.yaml");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("unit: m2", "unit: EUR")).unwrap();
    let registers = Registers::load(&folder.join("model")).unwrap();
    let error = registers.check(&ruleset()).unwrap_err();
    assert!(error.to_string().contains("Grundstueck.flaeche"), "{error}");
}
