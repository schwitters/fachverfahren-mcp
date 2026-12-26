//! Finds inputs in what a person writes freely, so that they need not repeat
//! them.
//!
//! The ruleset says which inputs may be found and by which words. What is
//! doubtful is left out; everything else the person has to confirm.

use std::ops::Range;

use chrono::NaiveDate;
use fachverfahren_expr::times;
use fachverfahren_rules::{
    Channel, Field, FieldType, FromText, Input, ListInput, MatchText, Ruleset, comparable_text,
};
use serde_json::{Map, Value, json};

use crate::case_inputs::{CaseInputs, item_path};
use crate::clock;
use crate::field_value;
use crate::period::{self, Period, Time};
use crate::wording;

/// Longest text that is searched, in words.
const MAX_WORDS: usize = 400;

/// Most words in a wording of `match_text`.
const MAX_WORDING: usize = 6;

/// How far behind a number its cue may stand: `zwei kleine Hunde`.
const MAX_CUE_DISTANCE: usize = 2;

/// `mein Hund` is one dog; `meine` could be one or many.
const ONE: [&str; 6] = ["mein", "meinen", "meinem", "unser", "unseren", "unserem"];

const DENIALS: [&str; 6] = ["nicht", "kein", "keine", "keinen", "keinem", "keiner"];

/// Words that make a whole sentence uncertain.
const HEDGES: [&str; 10] = [
    "oder",
    "vielleicht",
    "vermutlich",
    "wahrscheinlich",
    "wohl",
    "glaube",
    "denke",
    "schätze",
    "könnte",
    "müsste",
];

/// `Wenn mein Hund gestorben ist, …` does not say that he is.
const CONDITIONS: [&str; 5] = ["wenn", "falls", "sollte", "würde", "wäre"];

/// What was found in a text.
#[derive(Debug, Default)]
pub(crate) struct Found {
    /// Values by path, as if the person had entered them.
    pub(crate) inputs: Map<String, Value>,
    /// An optional date somebody spoke about without saying the day.
    pub(crate) undated: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    None,
    Clause,
    Sentence,
}

#[derive(Debug)]
struct Word<'a> {
    text: &'a str,
    lower: String,
    end: End,
}

/// A text as words, with the times in it.
#[derive(Debug)]
struct Text<'a> {
    words: Vec<Word<'a>>,
    times: Vec<(Range<usize>, Time)>,
    /// Years without a day or month, by position.
    years: Vec<(usize, Time)>,
}

/// A wording of `match_text` in a text.
#[derive(Clone)]
struct Wording {
    range: Range<usize>,
    text: String,
}

/// Looks for inputs a citizen has not given yet.
pub(crate) fn find(ruleset: &Ruleset, inputs: &CaseInputs, text: &str, today: NaiveDate) -> Found {
    let text = Text::read(text).with_times(today);
    let mut found = Found::default();
    let single = ruleset.inputs.iter().filter_map(|input| match input {
        Input::Field(field) => Some(field),
        Input::List(_) => None,
    });
    let path = |field: &Field| field.name.clone();
    let dates = dated(single);
    text.dates(&dates, &path, &mut found);
    if let Some((name, period)) = text.asked_year(ruleset, &dates) {
        found.inputs.entry(name).or_insert(json!(period.stored()));
    }
    for input in &ruleset.inputs {
        match input {
            Input::Field(field) => {
                if let Some(value) = text.value(field) {
                    found.inputs.insert(field.name.clone(), value);
                }
            }
            Input::List(list) => {
                if let Some(length) = text.length(list) {
                    found.inputs.insert(list.name.clone(), json!(length));
                }
                let length = found.inputs.get(&list.name).and_then(Value::as_u64);
                let known = inputs.list_length(&list.name);
                // With several elements it is not clear which one is meant.
                let is_single = known.map_or(length == Some(1), |known| known == 1);
                if is_single {
                    text.element(list, inputs, &mut found);
                }
            }
        }
    }
    found.inputs.retain(|path, value| {
        let known = inputs.value(path);
        // What was only understood so far may be put right in passing.
        known.is_none_or(|known| known != *value && inputs.understood.contains(path))
    });
    found
}

/// The only wording for a field in an answer to its question.
pub(crate) fn wording(field: &Field, text: &str) -> Option<String> {
    let (match_text, from_text) = worded(field)?;
    let found = Text::read(text).wording(match_text, from_text)?;
    Some(found.text)
}

/// All wordings in a text, to ask which one is meant.
pub(crate) fn candidates(field: &Field, text: &str) -> Vec<String> {
    let Some((match_text, _)) = worded(field) else {
        return Vec::new();
    };
    let found = Text::read(text).wordings(match_text);
    found.into_iter().map(|one| one.text).collect()
}

fn dated<'a>(fields: impl IntoIterator<Item = &'a Field>) -> Vec<&'a Field> {
    let is_date = |field: &&Field| matches!(field.kind, FieldType::Date { .. });
    fields.into_iter().filter(is_date).collect()
}

fn worded(field: &Field) -> Option<(&MatchText, &FromText)> {
    match &field.kind {
        FieldType::Enum(one) => Some((one.match_text.as_ref()?, field.from_text.as_ref()?)),
        FieldType::Bool
        | FieldType::Date { .. }
        | FieldType::Time
        | FieldType::Quantity { .. }
        | FieldType::Text { .. } => None,
    }
}

impl<'a> Text<'a> {
    fn read(text: &'a str) -> Self {
        let raw: Vec<&str> = text.split_whitespace().take(MAX_WORDS).collect();
        let mut words: Vec<Word<'_>> = Vec::with_capacity(raw.len());
        for (index, raw_word) in raw.iter().enumerate() {
            let text = raw_word.trim_matches(|c: char| !c.is_alphanumeric());
            let next = index.checked_add(1).and_then(|next| raw.get(next));
            // `10. August` is no end of a sentence.
            let is_ordinal = text.parse::<u32>().is_ok()
                && next.is_some_and(|next| wording::month(next).is_some());
            let end = match raw_word.chars().last() {
                Some('.') if is_ordinal => End::None,
                Some('.' | '!' | '?') => End::Sentence,
                Some(',' | ';' | ':') => End::Clause,
                _ if next.is_some_and(|next| next.to_lowercase() == "und") => End::Clause,
                _ => End::None,
            };
            if !text.is_empty() {
                words.push(Word {
                    text,
                    lower: text.to_lowercase(),
                    end,
                });
            } else if let Some(last) = words.last_mut()
                && last.end == End::None
            {
                last.end = End::Clause;
            }
        }
        Self {
            words,
            times: Vec::new(),
            years: Vec::new(),
        }
    }

    fn with_times(mut self, today: NaiveDate) -> Self {
        let lower: Vec<&str> = self.words.iter().map(|word| word.lower.as_str()).collect();
        let mut times = Vec::new();
        let mut years = Vec::new();
        let mut index = 0_usize;
        while let Some(rest) = lower.get(index..).filter(|rest| !rest.is_empty()) {
            // A bare year is mostly the one somebody asks about.
            let before = index.checked_sub(1).and_then(|before| lower.get(before));
            let year = || {
                let word = rest.first().filter(|_| before == Some(&"seit"))?;
                period::year(word)
            };
            let time = period::leading(rest, today).or_else(year);
            let end = index.saturating_add(time.map_or(1, |time| time.length));
            if let Some(time) = time {
                times.push((index..end, time));
            } else if let Some(time) = rest.first().and_then(|word| period::year(word)) {
                years.push((index, time));
            }
            index = end;
        }
        self.times = times;
        self.years = years;
        self
    }

    /// The words from the last end of at least this kind to the next one.
    fn segment(&self, index: usize, kind: End) -> Range<usize> {
        let ends = |word: &Word<'_>| word.end == End::Sentence || word.end == kind;
        let before = self.words.get(..index).unwrap_or_default();
        let start = before
            .iter()
            .rposition(ends)
            .map_or(0, |at| at.saturating_add(1));
        let behind = self.words.get(index..).unwrap_or_default();
        let end = behind.iter().position(ends).map_or(self.words.len(), |at| {
            index.saturating_add(at).saturating_add(1)
        });
        start..end
    }

    fn has(&self, range: Range<usize>, is_wanted: impl Fn(&Word<'_>) -> bool) -> bool {
        self.words
            .get(range)
            .is_some_and(|words| words.iter().any(is_wanted))
    }

    fn is_hedged(&self, index: usize) -> bool {
        self.has(self.segment(index, End::Sentence), |word| {
            HEDGES.contains(&word.lower.as_str())
        })
    }

    fn is_condition(&self, index: usize) -> bool {
        self.has(self.segment(index, End::Sentence), |word| {
            CONDITIONS.contains(&word.lower.as_str())
        })
    }

    /// Whether one of the two words before says something else.
    fn is_denied(&self, index: usize) -> bool {
        self.has(index.saturating_sub(2)..index, |word| {
            DENIALS.contains(&word.lower.as_str())
        })
    }

    fn value(&self, field: &Field) -> Option<Value> {
        let from_text = field.from_text.as_ref()?;
        match &field.kind {
            FieldType::Enum(one) => {
                let found = self.wording(one.match_text.as_ref()?, from_text)?;
                Some(json!(found.text))
            }
            FieldType::Quantity { .. } => {
                let is_fit = |number: u32| {
                    let text = number.to_string();
                    field.accept(Channel::Citizen, &text).is_ok()
                };
                let is_cue = |index: usize| self.is_cue(from_text, index);
                let number = self.number(from_text, false, &is_cue, &is_fit)?;
                Some(json!(number))
            }
            FieldType::Time => {
                let words: Vec<&str> = self.words.iter().map(|word| word.lower.as_str()).collect();
                let (index, time) = clock::only(&words)?;
                let is_unsure = self.is_hedged(index) || self.is_denied(index);
                (!is_unsure).then(|| json!(times::written(time)))
            }
            FieldType::Bool | FieldType::Date { .. } | FieldType::Text { .. } => None,
        }
    }

    fn is_cue(&self, from_text: &FromText, index: usize) -> bool {
        let word = self.words.get(index);
        word.is_some_and(|word| {
            // `Dackel-Mischling`
            let last = word.text.rsplit('-').next();
            from_text.is_cue(word.text) || last.is_some_and(|last| from_text.is_cue(last))
        })
    }

    /// The number of elements: `mein Hund`, `zwei Hunde`, `einen Dackel`.
    fn length(&self, list: &ListInput) -> Option<u32> {
        let from_text = list.from_text.as_ref()?;
        let is_fit = |number: u32| field_value::list_length(&json!(number)).is_some_and(|n| n > 0);
        let is_cue = |index: usize| self.is_cue(from_text, index);
        if let Some(number) = self.number(from_text, true, &is_cue, &is_fit) {
            return Some(number);
        }
        let starts: Vec<usize> = list
            .fields
            .iter()
            .filter_map(worded)
            .flat_map(|(match_text, _)| self.wordings(match_text))
            .map(|one| one.range.start)
            .collect();
        // Two breeds without a number are more than one dog.
        let [_] = starts.as_slice() else {
            return None;
        };
        let is_wording = |index: usize| starts.contains(&index);
        self.number(from_text, true, &is_wording, &is_fit)
    }

    /// The only number next to a cue.
    fn number(
        &self,
        from_text: &FromText,
        is_list: bool,
        is_cue: &dyn Fn(usize) -> bool,
        is_fit: &dyn Fn(u32) -> bool,
    ) -> Option<u32> {
        let is_excluded = |word: &Word<'_>| from_text.is_excluded_by(word.text);
        if self.has(0..self.words.len(), is_excluded) {
            return None;
        }
        let mut found = None;
        for (index, word) in self.words.iter().enumerate() {
            if self.times.iter().any(|(range, _)| range.contains(&index)) {
                continue;
            }
            let is_one = is_list && ONE.contains(&word.lower.as_str());
            let number = if is_one {
                Some(1)
            } else {
                wording::number_word(&word.lower)
            };
            let Some(number) = number.filter(|number| is_fit(*number)) else {
                continue;
            };
            let before = index.checked_sub(1);
            let follows_cue = !is_list && before.is_some_and(is_cue);
            if !follows_cue && !self.precedes_cue(index, is_cue) {
                continue;
            }
            let is_unsure = before
                .and_then(|before| self.words.get(before))
                .is_some_and(|before| {
                    before.lower == "seit" || wording::is_number_doubt(&before.lower)
                });
            let is_other = found.replace(number).is_some_and(|other| other != number);
            if is_unsure || is_other || self.is_hedged(index) {
                return None;
            }
        }
        found
    }

    fn precedes_cue(&self, index: usize, is_cue: &dyn Fn(usize) -> bool) -> bool {
        for distance in 1..=MAX_CUE_DISTANCE {
            let at = index.saturating_add(distance);
            let before = self.words.get(at.saturating_sub(1));
            if before.is_none_or(|word| word.end != End::None) {
                return false;
            }
            if is_cue(at) {
                return true;
            }
            let word = self.words.get(at);
            if word.is_none_or(|word| wording::number_word(&word.lower).is_some()) {
                return false;
            }
        }
        false
    }

    /// All wordings, the longest first at each place.
    fn wordings(&self, match_text: &MatchText) -> Vec<Wording> {
        let mut found = Vec::new();
        let mut index = 0_usize;
        while index < self.words.len() {
            let rest = self.words.get(index..).unwrap_or_default();
            let end = rest.iter().position(|word| word.end != End::None);
            let within = end.map_or(rest.len(), |end| end.saturating_add(1));
            let longest = (1..=within.min(MAX_WORDING)).rev().find_map(|length| {
                let words: Vec<&str> = rest.iter().take(length).map(|word| word.text).collect();
                let text = words.join(" ");
                let bare = text.strip_suffix('s').filter(|_| length == 1);
                let text = [Some(text.as_str()), bare]
                    .into_iter()
                    .flatten()
                    .find(|text| match_text.find(text).is_some())?;
                Some((length, text.to_owned()))
            });
            let length = longest.as_ref().map_or(1, |(length, _)| *length);
            let next = index.saturating_add(length);
            if let Some((_, text)) = longest {
                found.push(Wording {
                    range: index..next,
                    text,
                });
            }
            index = next;
        }
        found
    }

    /// The only wording, unless the words around it say something else.
    fn wording(&self, match_text: &MatchText, from_text: &FromText) -> Option<Wording> {
        let mut found = self.wordings(match_text);
        found.dedup_by(|one, other| comparable_text(&one.text) == comparable_text(&other.text));
        if from_text.allows_several_wordings() {
            let first = found.first().cloned()?;
            let value = match_text.find(&first.text);
            found.retain(|one| match_text.find(&one.text) != value);
            found.push(first);
        }
        let one = found.pop().filter(|_| found.is_empty())?;
        let start = one.range.start;
        let sentence = self.segment(start, End::Sentence);
        let is_excluded = |word: &Word<'_>| from_text.is_excluded_by(word.text);
        let is_doubtful = self.has(sentence.start..start, is_excluded)
            || self.has(one.range.end..sentence.end, is_excluded)
            || self.is_denied(start)
            || self.is_hedged(start);
        (!is_doubtful).then_some(one)
    }

    /// Finds the fields of the only element of a list.
    fn element(&self, list: &ListInput, inputs: &CaseInputs, found: &mut Found) {
        for field in &list.fields {
            if let Some(value) = self.value(field) {
                found
                    .inputs
                    .insert(item_path(&list.name, 0, &field.name), value);
            }
        }
        let dated = dated(&list.fields);
        let path = |field: &Field| item_path(&list.name, 0, &field.name);
        self.dates(&dated, &path, found);
        let is_open = |field: &&Field| {
            let path = path(field);
            field.default.is_some()
                && inputs.value(&path).is_none()
                && !found.inputs.contains_key(&path)
        };
        let open: Vec<&Field> = dated.iter().copied().filter(is_open).collect();
        found.undated = (0..self.words.len())
            .filter(|index| !self.is_hedged(*index) && !self.is_condition(*index))
            .find_map(|index| self.cued(&open, index..index.saturating_add(1)))
            .map(path);
    }

    /// Finds the fields for which the text names a time.
    fn dates(&self, fields: &[&Field], path: &dyn Fn(&Field) -> String, found: &mut Found) {
        for (range, time) in &self.times {
            let sentence = self.segment(range.start, End::Sentence);
            let others = self
                .times
                .iter()
                .filter(|(other, _)| other.start != range.start && sentence.contains(&other.start));
            let place = if others.count() == 0 {
                sentence
            } else {
                self.segment(range.start, End::Clause)
            };
            let is_unsure = |word: &Word<'_>| wording::is_date_doubt(&word.lower);
            if self.has(range.start.saturating_sub(2)..range.start, is_unsure)
                || self.is_hedged(range.start)
            {
                continue;
            }
            if let Some(field) = self.cued(fields, place)
                && let Some(period) = field_value::meant(field, time)
            {
                found.inputs.insert(path(field), json!(period.stored()));
            }
        }
    }

    /// The year somebody asks about, for the date that decides the version:
    /// `Was kostet 2027 ein Stand?`
    fn asked_year(&self, ruleset: &Ruleset, fields: &[&Field]) -> Option<(String, Period)> {
        let [(index, time)] = self.years.as_slice() else {
            return None;
        };
        if self.is_hedged(*index) {
            return None;
        }
        let field = self.cued(fields, self.segment(*index, End::Sentence))?;
        let decides = ruleset.version_inputs().contains(&field.name);
        let period = field_value::meant(field, time).filter(|_| decides)?;
        Some((field.name.clone(), period))
    }

    /// The only field with a cue in this part of the text.
    fn cued<'b>(&self, fields: &[&'b Field], place: Range<usize>) -> Option<&'b Field> {
        let has_cue = |field: &&&Field| {
            let from_text = field.from_text.as_ref();
            from_text.is_some_and(|from_text| {
                let is_excluded = |word: &Word<'_>| from_text.is_excluded_by(word.text);
                !self.has(place.clone(), is_excluded)
                    && place
                        .clone()
                        .any(|index| self.is_cue(from_text, index) && !self.is_denied(index))
            })
        };
        let mut found = fields.iter().filter(has_cue);
        let field = found.next()?;
        found.next().is_none().then_some(*field)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 25).unwrap()
    }

    fn ruleset(name: &str) -> Ruleset {
        let rulesets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verfahren");
        Ruleset::load(&rulesets.join(name)).unwrap()
    }

    fn dogs(text: &str) -> (Value, Option<String>) {
        let ruleset = ruleset("hundesteuer/2026/regelsatz.yaml");
        let found = find(&ruleset, &CaseInputs::default(), text, today());
        (json!(found.inputs), found.undated)
    }

    #[test]
    fn a_message_holds_several_inputs() {
        let dachshund = json!({
            "steuerjahr": 2026, "hunde": 1, "hunde[0].rasse": "Dackel",
            "hunde[0].haltung_ende": "2026-08-10",
        });
        for text in [
            "Mein Dackel ist am 10. August 2026 gestorben. Wie viel Hundesteuer zahle ich noch für 2026?",
            "Was zahle ich 2026 für unseren Dackel, gestorben am 10.8.2026?",
        ] {
            assert_eq!(dogs(text), (dachshund.clone(), None), "{text}");
        }
        assert_eq!(
            dogs("Unser Beagle, geboren am 1.5.2020, ist seit dem 1. Juli 2020 bei uns.").0,
            json!({
                "hunde": 1, "hunde[0].rasse": "Beagle",
                "hunde[0].geburtsdatum": "2020-05-01", "hunde[0].haltung_beginn": "2020-07-01",
            })
        );
        assert_eq!(
            dogs(
                "Wir haben seit dem 20. März 2026 einen Welpen, einen Beagle. Was kostet uns der?"
            )
            .0,
            json!({"hunde": 1, "hunde[0].rasse": "Beagle", "hunde[0].haltung_beginn": "2026-03-20"})
        );
    }

    #[test]
    fn times_need_not_be_exact() {
        for (text, field, period) in [
            (
                "Mein Hund ist letzte Woche gestorben.",
                "haltung_ende",
                "2026-12-14/2026-12-20",
            ),
            (
                "Mein Hund ist gestern gestorben.",
                "haltung_ende",
                "2026-12-24",
            ),
            (
                "Ich habe meinen Hund seit 2019.",
                "haltung_beginn",
                "2019-01-01/2019-12-31",
            ),
            (
                "Vor 2 Jahren im Januar habe ich meinen Hund bekommen.",
                "haltung_beginn",
                "2024-01-01/2024-01-31",
            ),
            (
                "Ich habe seit drei Tagen einen Hund.",
                "haltung_beginn",
                "2026-12-22",
            ),
        ] {
            let wanted = json!({"hunde": 1, format!("hunde[0].{field}"): period});
            assert_eq!(dogs(text), (wanted, None), "{text}");
        }
    }

    #[test]
    fn single_fields_can_be_dates_too() {
        let ruleset = ruleset("kita/2026/regelsatz.yaml");
        let found = |text| json!(find(&ruleset, &CaseInputs::default(), text, today()).inputs);
        assert_eq!(
            found("Was kostet die Kita für mein Kind, geboren am 10. Mai 2024, ab Januar 2027?"),
            json!({"geburtsdatum": "2024-05-10", "monat": "2027-01-01/2027-01-31"})
        );
        // The fee is not known for last February, so the next one is meant.
        assert_eq!(
            found("Meine Tochter ist im März 2024 geboren. Was zahlen wir im Februar?"),
            json!({
                "geburtsdatum": "2024-03-01/2024-03-31", "monat": "2027-02-01/2027-02-28",
            })
        );
        assert_eq!(
            found("Was kostet die Kita ab nächsten Monat?"),
            json!({"monat": "2027-01-01/2027-01-31"})
        );
        assert_eq!(found("Was kostete die Kita im Januar 2020?"), json!({}));
    }

    #[test]
    fn a_bare_year_is_the_one_asked_about() {
        let ruleset = ruleset("markt/2027/regelsatz.yaml");
        let day = |text| {
            let found = find(&ruleset, &CaseInputs::default(), text, today());
            found.inputs.get("markttag").cloned()
        };
        assert_eq!(
            day("Wir wollen 2027 auf dem Weihnachtsmarkt Glühwein verkaufen."),
            Some(json!("2027-01-01/2027-12-31"))
        );
        assert_eq!(day("Was kostet ein Stand auf dem Weihnachtsmarkt?"), None);
        assert_eq!(
            day("Ist der Weihnachtsmarkt 2027 teurer als 2026?"),
            None,
            "two years"
        );
        assert_eq!(
            day("Der Weihnachtsmarkt im Dezember 2026 war schön."),
            Some(json!("2026-12-01/2026-12-31"))
        );
    }

    #[test]
    fn what_is_doubtful_is_left_out() {
        for text in [
            "Ich habe einen Pudel und einen Labrador.",
            "Meine Hunde sind klein.",
            "Ich habe noch einen Hund.",
            "Ich habe keinen Hund.",
            "Ich habe zwei oder drei Hunde.",
            "Bis 2027 oder für 2026?",
            "Ich bekomme einen zweiten Hund.",
            "",
        ] {
            assert_eq!(dogs(text), (json!({}), None), "{text}");
        }
        for text in [
            "Ich habe einen Dackel-Mischling.",
            "Mein Hund ist eine Mischung aus Dackel und Boxer.",
            "Mein Hund ist ein Dackel Mischling.",
            "Mein Hund ist kein Dackel.",
            "Mein Hund kam etwa am 1. Mai 2020, angeschafft im Tierheim.",
        ] {
            assert_eq!(dogs(text).0, json!({"hunde": 1}), "{text}");
        }
        assert_eq!(
            dogs("Ich habe zwei Hunde, einen Dackel und einen Boxer.").0,
            json!({"hunde": 2})
        );
    }

    #[test]
    fn a_remark_without_a_day_is_noticed() {
        let path = Some("hunde[0].haltung_ende".to_owned());
        assert_eq!(dogs("Mein Hund ist gestorben.").1, path);
        assert_eq!(dogs("Mein Hund ist vor Kurzem gestorben.").1, path);
        assert_eq!(dogs("Mein Hund ist nicht gestorben.").1, None);
        assert_eq!(dogs("Was ist, wenn mein Hund gestorben ist?").1, None);
    }

    #[test]
    fn the_only_wording_in_a_sentence_counts() {
        let ruleset = ruleset("verwaltungsgebuehren/2025/regelsatz.yaml");
        let found = |text| json!(find(&ruleset, &CaseInputs::default(), text, today()).inputs);
        assert_eq!(
            found("Ich möchte ein Gewerbe anmelden. Was kostet das bei der Stadt?"),
            json!({"leistung": "Gewerbe anmelden"})
        );
        assert_eq!(
            found("Was kostet es, wenn ich meinen Vornamen ändern lasse?"),
            json!({"leistung": "Vornamen ändern"})
        );
        assert_eq!(
            found("Was kosten sieben Kopien im Rathaus?"),
            json!({"leistung": "Kopien", "zahl_der_kopien": 7})
        );
        assert_eq!(
            found("Eine Kopie der Meldebescheinigung"),
            json!({"zahl_der_kopien": 1})
        );
    }
}
