//! Services, terms, and provisions of the law as records that can be found and explained.
//!
//! Everything said here comes from the rulesets.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use fachverfahren_rules::{Passage, Ruleset, Section, Term, comparable_text};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::choice;
use crate::german;
use crate::services::ServiceCatalog;
use crate::tool_error::{ErrorCode, ToolError};

/// A reference in words is short; more would only cost time.
const MAX_REFERENCE_WORDS: usize = 20;

/// Shorter words match by accident in longer ones.
const MIN_WORD_LENGTH: usize = 4;

/// Length of a one-line description, in characters.
const LINE_LENGTH: usize = 140;

/// How many records of another kind are pointed out.
const MAX_LEADS: usize = 5;

/// The kinds of records that everyone may read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Entity {
    Service,
    Term,
    Provision,
}

impl Entity {
    pub(crate) const ALL: [Self; 3] = [Self::Service, Self::Term, Self::Provision];

    /// The names of all kinds, as in tool arguments.
    pub(crate) const NAMES: [&'static str; 3] = ["service", "term", "provision"];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::Term => "term",
            Self::Provision => "provision",
        }
    }
}

/// A record together with the ruleset it comes from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Record<'a> {
    pub(crate) ruleset: &'a Ruleset,
    subject: Subject<'a>,
}

#[derive(Debug, Clone, Copy)]
enum Subject<'a> {
    Service,
    Term(&'a Term),
    Provision(&'a Section),
}

/// How well a record fits a search; better ones are greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    SomeWords,
    Description,
    Name,
    Exact,
}

impl Record<'_> {
    /// The name, the synonyms, and the title: what people call the record.
    fn names(&self) -> Vec<&str> {
        match self.subject {
            Subject::Term(term) => std::iter::once(term.name.as_str())
                .chain(term.synonyms.iter().map(String::as_str))
                .collect(),
            Subject::Service => vec![&self.ruleset.header.id, &self.ruleset.header.title],
            Subject::Provision(section) => vec![&section.legal_ref, &section.title],
        }
    }

    fn description(&self) -> &str {
        match self.subject {
            Subject::Term(term) => &term.description,
            Subject::Service => {
                let header = &self.ruleset.header;
                header.summary.as_ref().unwrap_or(&header.title)
            }
            Subject::Provision(section) => &section.title,
        }
    }

    /// The text in which a search looks for words, besides the names.
    fn full_text(&self) -> String {
        match self.subject {
            Subject::Provision(section) => section.text(),
            Subject::Service | Subject::Term(_) => self.description().to_owned(),
        }
    }

    fn fit(&self, search: &str) -> Option<Fit> {
        let wanted = comparable_text(search);
        let names: Vec<String> = self.names().into_iter().map(comparable_text).collect();
        if names.contains(&wanted) {
            return Some(Fit::Exact);
        }
        let words: Vec<String> = search
            .split(|c: char| !c.is_alphanumeric())
            .map(comparable_text)
            .filter(|word| word.chars().count() >= MIN_WORD_LENGTH)
            .collect();
        let words = self.without_topic(words);
        if words.is_empty() {
            return None;
        }
        let description = comparable_text(&self.full_text());
        let in_name = |word: &String| names.iter().any(|name| name.contains(word));
        let anywhere = |word: &String| in_name(word) || description.contains(word);
        if words.iter().all(in_name) {
            Some(Fit::Name)
        } else if words.iter().all(anywhere) {
            Some(Fit::Description)
        } else if words.iter().any(in_name) {
            Some(Fit::SomeWords)
        } else {
            None
        }
    }

    /// In `Musikschule Kündigung` only the second word tells the provisions
    /// of the music school apart.
    fn without_topic(&self, words: Vec<String>) -> Vec<String> {
        if matches!(self.subject, Subject::Service) {
            return words;
        }
        let header = &self.ruleset.header;
        let topic: Vec<String> = [&header.title, &header.name]
            .map(|name| comparable_text(name))
            .to_vec();
        let (known, telling): (Vec<_>, Vec<_>) = words
            .into_iter()
            .partition(|word| topic.iter().any(|name| name.contains(word)));
        if telling.is_empty() { known } else { telling }
    }

    fn legal_ref(&self) -> Option<&str> {
        match self.subject {
            Subject::Term(term) => term.legal_ref.as_deref(),
            Subject::Service | Subject::Provision(_) => None,
        }
    }

    /// The checked wording with its source, ready to be passed on.
    pub(crate) fn explanation(&self, id: &str, today: NaiveDate) -> Value {
        let header = &self.ruleset.header;
        match self.subject {
            Subject::Term(term) => {
                let place = term
                    .legal_ref
                    .as_ref()
                    .map(|legal_ref| format!("{legal_ref}, "))
                    .unwrap_or_default();
                let mut more = json!({
                    "legal_ref": term.legal_ref,
                    "synonyms": term.synonyms,
                    "answer_text": format!(
                        "{} Fundstelle: {place}{} ({}).",
                        term.description,
                        header.title,
                        validity(self.ruleset)
                    ),
                });
                let law = law(self.ruleset, term.legal_ref.as_deref());
                if let (Some(more), Some(law)) = (more.as_object_mut(), law) {
                    more.insert("law".to_owned(), law);
                    let hint = format!(
                        "Nenne in deiner Antwort die Fundstelle {}. law ist der Wortlaut der \
                         Vorschrift; zitiere ihn nur auf Nachfrage und dann unverändert.",
                        term.legal_ref.as_deref().unwrap_or_default()
                    );
                    more.insert("hint".to_owned(), json!(hint));
                }
                with_source(self.ruleset, Entity::Term, id, today, more)
            }
            Subject::Provision(section) => {
                let passage = Passage {
                    legal_ref: section.legal_ref.clone(),
                    title: section.title.clone(),
                    text: section.text(),
                };
                provision(self.ruleset, id, &[passage], today)
            }
            Subject::Service => {
                let more = service_facts(self.ruleset);
                with_source(self.ruleset, Entity::Service, id, today, more)
            }
        }
    }
}

/// What a service is, and the terms that tell more about it.
fn service_facts(ruleset: &Ruleset) -> Value {
    let header = &ruleset.header;
    let terms: Vec<&str> = ruleset.terms.iter().map(|one| &*one.name).collect();
    let sections = ruleset.law.iter().flat_map(|law| &law.sections);
    let provisions: Vec<String> = sections
        .map(|one| format!("{}/{} {}", header.id, one.legal_ref, one.title))
        .collect();
    json!({
        "terms": terms,
        "provisions": provisions,
        "hint": format!(
            "answer_text beschreibt nur die Leistung. Sie berechnet: {} Will die Person das \
             wissen, rufe evaluate mit service {} auf und suche den Betrag nicht im Gesetz. \
             Fragt sie nach etwas anderem, etwa einer Frist, rufe explain_entity auf: mit entity \
             term und einem Eintrag aus terms als id oder mit entity provision und einem Eintrag \
             aus provisions.",
            header.summary.as_deref().map_or_else(
                || format!("{}.", header.title),
                |summary| format!("{}.", summary.trim().trim_end_matches('.')),
            ),
            header.id,
        ),
        "title": header.title,
        "name": header.name,
        "examples": header.examples,
        "issuer": header.issuer,
        "legal_basis": header.legal_basis,
        "answer_text": format!(
            "{}, erlassen von: {}, {}. Rechtsgrundlage: {}. Veröffentlicht unter {}",
            header.title,
            header.issuer,
            validity(ruleset),
            header.legal_basis.join("; "),
            header.source
        ),
    })
}

fn validity(ruleset: &Ruleset) -> String {
    let from = german::date(ruleset.header.valid_from);
    match ruleset.header.valid_to {
        Some(last) => format!("gültig vom {from} bis {}", german::date(last)),
        None => format!("gültig ab {from}"),
    }
}

/// Adds what every explanation carries.
fn with_source(
    ruleset: &Ruleset,
    entity: Entity,
    id: &str,
    today: NaiveDate,
    mut explanation: Value,
) -> Value {
    if let Some(fields) = explanation.as_object_mut() {
        fields.insert("entity".to_owned(), json!(entity.name()));
        fields.insert("id".to_owned(), json!(id));
        fields.insert("service".to_owned(), json!(ruleset.header.id));
        fields.insert("version".to_owned(), json!(ruleset.version()));
        fields.insert("source".to_owned(), json!(ruleset.header.source));
        fields.insert("today".to_owned(), json!(today.to_string()));
        fields.insert("binding".to_owned(), json!(false));
    }
    explanation
}

/// The unchanged wording of the law at some places.
fn provision(ruleset: &Ruleset, id: &str, passages: &[Passage], today: NaiveDate) -> Value {
    let texts: Vec<String> = passages
        .iter()
        .map(|one| format!("{} ({}): {}", one.legal_ref, one.title, one.text))
        .collect();
    let more = json!({
        "answer_text": format!(
            "{}\n{}, {}.",
            texts.join("\n"),
            ruleset.header.title,
            validity(ruleset)
        ),
        "hint": "Beantworte die Frage der Person nur aus diesem Wortlaut und nenne die Fundstelle. \
                 Steht die Antwort nicht darin, sage das. Lege nichts aus und rechne nichts aus.",
    });
    with_source(ruleset, Entity::Provision, id, today, more)
}

/// The wording at the places a reference names. References are checked when
/// the ruleset is loaded; without a text there is nothing to show.
pub(crate) fn law(ruleset: &Ruleset, legal_ref: Option<&str>) -> Option<Value> {
    let passages = ruleset.law.as_ref()?.passages(legal_ref?).ok()?;
    let passages: Vec<Value> = passages
        .iter()
        .map(|one| json!({"legal_ref": one.legal_ref, "title": one.title, "text": one.text}))
        .collect();
    Some(Value::Array(passages))
}

/// Explains a reference such as `§ 5 Abs. 2`, optionally with the service in
/// front as in `stadt.gebuehr/§ 5`, or in words as in `§ 5 Abs. 2
/// Gebührensatzung`. `None` if it is no reference to an
/// existing place, or if several laws have such a place.
pub(crate) fn provision_at(services: &ServiceCatalog, id: &str, today: NaiveDate) -> Option<Value> {
    let mut found = services.current(today).into_iter().filter_map(|ruleset| {
        let own = |rest: &'_ str| rest.strip_prefix('/').map(str::to_owned);
        let legal_ref = id.strip_prefix(ruleset.header.id.as_str()).and_then(own);
        let legal_ref = legal_ref.unwrap_or_else(|| id.to_owned());
        let passages = ruleset.law.as_ref()?.passages(&legal_ref).ok()?;
        Some((ruleset, passages))
    });
    let only = found.next().filter(|_| found.next().is_none());
    let (ruleset, passages) = only.or_else(|| provision_in_words(services, id, today))?;
    Some(provision(ruleset, id, &passages, today))
}

/// Reads `§ 9 Abs. 1 der Hundesteuersatzung` or `Hundesteuersatzung § 9`.
fn provision_in_words<'a>(
    services: &'a ServiceCatalog,
    id: &str,
    today: NaiveDate,
) -> Option<(&'a Ruleset, Vec<Passage>)> {
    let rulesets = services.current(today);
    let ruleset = named_ruleset(&rulesets, id)?;
    let law = ruleset.law.as_ref()?;
    let words: Vec<&str> = id.split_whitespace().take(MAX_REFERENCE_WORDS).collect();
    let passages = (1..words.len()).rev().find_map(|length| {
        let front = words.split_at_checked(length);
        let back = words.split_at_checked(words.len().saturating_sub(length));
        let parts = [front, back.map(|(rest, part)| (part, rest))];
        // `§ 9 Abs. 7` must not become `§ 9`, only because it does not exist.
        let is_complete = |rest: &[&str]| !rest.concat().contains(|c: char| c.is_ascii_digit());
        parts
            .into_iter()
            .flatten()
            .filter(|(_, rest)| is_complete(rest))
            .find_map(|(part, _)| law.passages(&part.join(" ")).ok())
    })?;
    Some((ruleset, passages))
}

/// The only ruleset of which the text mentions a word no other one shares.
fn named_ruleset<'a>(rulesets: &[&'a Ruleset], text: &str) -> Option<&'a Ruleset> {
    let text = choice::words(text);
    let is_named = |ruleset: &&&Ruleset| {
        let mut names = choice::words(&ruleset.header.name);
        names.retain(|name| name.chars().count() >= MIN_WORD_LENGTH);
        names.extend(ruleset.header.own_words.iter().cloned());
        names.iter().any(|name| {
            let name = std::slice::from_ref(name);
            let others = rulesets
                .iter()
                .filter(|one| one.header.id != ruleset.header.id);
            let mut others = others.map(|one| choice::words(&one.header.name));
            choice::mentions(&text, name) && !others.any(|other| choice::mentions(&other, name))
        })
    };
    let mut found = rulesets.iter().filter(is_named);
    let one = found.next()?;
    found.next().is_none().then_some(*one)
}

/// All records of one kind, in the versions that apply today.
#[derive(Debug)]
pub(crate) struct Records<'a> {
    entity: Entity,
    /// With the identifier under which each record is offered.
    entries: Vec<(String, Record<'a>)>,
}

impl<'a> Records<'a> {
    pub(crate) fn new(services: &'a ServiceCatalog, entity: Entity, today: NaiveDate) -> Self {
        let mut records: Vec<(&str, Record<'a>)> = Vec::new();
        for ruleset in services.current(today) {
            let record = |subject| Record { ruleset, subject };
            match entity {
                Entity::Service => {
                    records.push((&ruleset.header.id, record(Subject::Service)));
                }
                Entity::Term => {
                    let terms = ruleset.terms.iter();
                    records
                        .extend(terms.map(|one| (one.name.as_str(), record(Subject::Term(one)))));
                }
                Entity::Provision => {
                    let sections = ruleset.law.iter().flat_map(|law| &law.sections);
                    records.extend(
                        sections
                            .map(|one| (one.legal_ref.as_str(), record(Subject::Provision(one)))),
                    );
                }
            }
        }
        // A plain name is easiest for a model, as long as it is unique.
        let id = |name: &str, record: &Record<'_>| {
            if records.iter().filter(|(other, _)| *other == name).count() > 1 {
                format!("{}/{name}", record.ruleset.header.id)
            } else {
                name.to_owned()
            }
        };
        let entries = records
            .iter()
            .map(|(name, record)| (id(name, record), *record))
            .collect();
        Self { entity, entries }
    }

    /// The identifiers; those of provisions say nothing without the heading.
    pub(crate) fn labels(&self) -> impl Iterator<Item = String> {
        self.entries
            .iter()
            .map(|(id, record)| match record.subject {
                Subject::Provision(section) => format!("{id} {}", section.title),
                Subject::Service | Subject::Term(_) => id.clone(),
            })
    }

    /// The only service whose name the search mentions: whoever looks for
    /// `Vergnügungssteuer Anmeldung` does not want the music school's rules.
    fn named_service(&self, search: &str) -> Option<&'a str> {
        let words = |text: &str| -> Vec<String> {
            let words = text.split(|c: char| !c.is_alphanumeric());
            words.map(comparable_text).collect()
        };
        let names: BTreeMap<&'a str, Vec<String>> = self
            .entries
            .iter()
            .map(|(_, record)| &record.ruleset.header)
            .map(|header| (header.id.as_str(), words(&header.name)))
            .collect();
        words(search)
            .iter()
            .filter(|word| word.chars().count() >= MIN_WORD_LENGTH)
            .find_map(|word| {
                // `Gebühren` is a part of many names.
                let mut similar = names
                    .iter()
                    .filter(|(_, name)| name.iter().any(|part| part.contains(word)));
                let (id, name) = similar.next()?;
                (similar.next().is_none() && name.contains(word)).then_some(*id)
            })
    }

    /// The best matches first; all records without a search.
    fn matching(&self, search: Option<&str>) -> Vec<(&str, Record<'a>)> {
        let mut found: Vec<(Fit, &str, Record<'a>)> = self
            .entries
            .iter()
            .filter_map(|(id, record)| {
                let fit = match search {
                    Some(search) if comparable_text(id) == comparable_text(search) => Fit::Exact,
                    Some(search) => record.fit(search)?,
                    None => Fit::Exact,
                };
                Some((fit, id.as_str(), *record))
            })
            .collect();
        let named = search.and_then(|search| self.named_service(search));
        let is_named = |record: &Record<'_>| named == Some(record.ruleset.header.id.as_str());
        if named.is_some() {
            found.retain(|(fit, _, record)| *fit == Fit::Exact || is_named(record));
        }
        // Loose matches would only distract from good ones.
        let best = found.iter().map(|(fit, ..)| *fit).max();
        if best > Some(Fit::SomeWords) {
            found.retain(|(fit, ..)| *fit > Fit::SomeWords);
        }
        // The sort is stable, so equal matches keep the order of the rulesets.
        found.sort_by_key(|(fit, ..)| std::cmp::Reverse(*fit));
        found
            .into_iter()
            .map(|(_, id, record)| (id, record))
            .collect()
    }

    /// The best matches with their kind and heading, for a model that looked
    /// for them among another kind of records.
    pub(crate) fn leads(&self, search: &str) -> Vec<Value> {
        let found = self.matching(Some(search)).into_iter().take(MAX_LEADS);
        found
            .map(|(id, record)| {
                json!({
                    "entity": self.entity.name(),
                    "id": id,
                    "description": one_line(record.description()),
                })
            })
            .collect()
    }

    pub(crate) fn search(&self, search: Option<&str>, limit: usize) -> Value {
        let found = self.matching(search);
        let records: Vec<Value> = found
            .iter()
            .take(limit)
            .map(|(id, record)| {
                let mut entry = json!({"id": id, "description": one_line(record.description())});
                if let (Some(legal_ref), Some(entry)) = (record.legal_ref(), entry.as_object_mut())
                {
                    entry.insert("legal_ref".to_owned(), json!(legal_ref));
                }
                entry
            })
            .collect();
        let hint = if records.is_empty() {
            format!(
                "Nichts gefunden. Rufe find_records ohne search auf, um alles zu sehen, \
                 oder gib answer_text wieder. Erkläre es nicht selbst. \
                 Vorhanden: {}.",
                self.labels().collect::<Vec<_>>().join(", ")
            )
        } else {
            "Für den genauen Wortlaut rufe explain_entity mit entity und id auf.".to_owned()
        };
        json!({
            "entity": self.entity.name(),
            "records": records,
            "total": found.len(),
            "hint": hint,
        })
    }

    /// Whether nothing here fits the search at all.
    pub(crate) fn is_unknown(&self, search: &str) -> bool {
        self.matching(Some(search)).is_empty()
    }

    /// Finds the one record meant by an identifier, a synonym, or a wording.
    pub(crate) fn get(&self, id: &str) -> Result<(&str, Record<'a>), ToolError> {
        let mut found = self.matching(Some(id));
        let exact = |own_id: &str, record: &Record<'_>| {
            comparable_text(own_id) == comparable_text(id) || record.fit(id) == Some(Fit::Exact)
        };
        if found.iter().any(|(own_id, record)| exact(own_id, record)) {
            found.retain(|(own_id, record)| exact(own_id, record));
        }
        if let [one] = found.as_slice() {
            return Ok(*one);
        }
        let (candidates, hint) = if found.is_empty() {
            (
                self.labels().collect::<Vec<_>>(),
                "Dazu gibt es keine Erklärung. Sage das der Person und erkläre es nicht selbst. \
                 Passt ein Eintrag aus expected, rufe das Werkzeug damit erneut auf.",
            )
        } else {
            (
                found.iter().map(|(id, _)| (*id).to_owned()).collect(),
                "Es kommen mehrere Einträge in Frage. Rufe das Werkzeug mit dem passenden aus \
                 expected erneut auf, oder frage die Person, was sie meint.",
            )
        };
        Err(ToolError::new(ErrorCode::UnknownRecord, hint)
            .field("id")
            .expected(candidates.join(", "))
            .received(json!(id)))
    }
}

/// Cuts a description at a word, so that it fits on one line.
fn one_line(text: &str) -> String {
    if text.chars().count() <= LINE_LENGTH {
        return text.to_owned();
    }
    let cut: String = text.chars().take(LINE_LENGTH).collect();
    let end = cut.rfind(' ').unwrap_or(cut.len());
    format!("{} …", cut.get(..end).unwrap_or(&cut))
}
