//! Finds objects of the semantic model by a name and a number, such as a
//! street and a house number, in what a person writes.
//!
//! Everything is kept in memory: a town has some ten thousand objects, and
//! names have to be compared regardless of their spelling.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use fachverfahren_expr::Value;
use fachverfahren_rules::comparable_text;

use crate::german;

/// Stands in a statement for what was searched for.
const FOUND: &str = "found";

/// The attributes of one object, by their names in the model.
pub(crate) type Object = BTreeMap<String, Value>;

/// All objects of one kind.
#[derive(Debug)]
pub(crate) struct Register {
    pub(crate) title: String,
    /// When its data was fetched.
    pub(crate) as_of: NaiveDate,
    /// How the licence wants the source to be named.
    pub(crate) attribution: String,
    /// The kind of object in the model.
    pub(crate) object: String,
    /// Tells a person what was found, with attributes in braces.
    pub(crate) statement: String,
    pub(crate) objects: Vec<Object>,
    pub(crate) finders: Vec<Finder>,
}

/// One way to name an object.
#[derive(Debug, Default)]
pub(crate) struct Finder {
    /// Words that announce a number. If there are any, a number elsewhere in a
    /// longer text means something else.
    cues: BTreeSet<String>,
    /// Words that may stand between name and number.
    skip: BTreeSet<String>,
    /// Abbreviated endings of names and what they stand for.
    endings: BTreeMap<String, String>,
    names: BTreeSet<String>,
    /// The words of the longest name.
    longest: usize,
    /// By number and comparable name.
    entries: HashMap<String, BTreeMap<String, Entry>>,
}

#[derive(Debug)]
struct Entry {
    label: String,
    /// Positions in [`Register::objects`].
    objects: BTreeSet<usize>,
}

/// An object, and how the register names what was searched for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Match<'a> {
    pub(crate) label: String,
    pub(crate) object: &'a Object,
}

/// The result of a search.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Search<'a> {
    One(Match<'a>),
    /// Several objects fit; these are their names.
    Several(Vec<String>),
    /// None fits, but the text names one, as far as one can tell.
    Unknown,
    /// The text names no object.
    Nothing,
}

/// What kind of text is searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Said {
    /// The answer to the question which object is meant.
    InAnswer,
    /// Anything else, where numbers mostly mean something else.
    InPassing,
}

impl Register {
    pub(crate) fn search(&self, text: &str, said: Said) -> Search<'_> {
        let words = words(text);
        let mut found: BTreeMap<usize, String> = BTreeMap::new();
        for finder in &self.finders {
            for entry in finder.find(&words, said) {
                for object in &entry.objects {
                    found.entry(*object).or_insert_with(|| entry.label.clone());
                }
            }
        }
        let mut objects = found.iter();
        match (objects.next(), objects.next()) {
            (Some((index, label)), None) => match self.objects.get(*index) {
                Some(object) => Search::One(Match {
                    label: label.clone(),
                    object,
                }),
                None => Search::Nothing,
            },
            (Some(_), Some(_)) => {
                let labels: BTreeSet<String> = found.into_values().collect();
                Search::Several(labels.into_iter().collect())
            }
            (None, _) => {
                let is_named = self.finders.iter().any(|one| one.is_name_in(&words));
                let has_number = words.iter().any(|word| is_number(word));
                if is_named || has_number {
                    Search::Unknown
                } else {
                    Search::Nothing
                }
            }
        }
    }

    /// The statement about what was found.
    pub(crate) fn statement(&self, found: &Match<'_>) -> String {
        let label = self.statement.replace(&placeholder(FOUND), &found.label);
        found.object.iter().fold(label, |text, (name, value)| {
            text.replace(&placeholder(name), &german::value(value))
        })
    }

    /// The first placeholder in the statement that names no attribute.
    pub(crate) fn unknown_placeholder(&self, attributes: &BTreeSet<&str>) -> Option<&str> {
        let names = self.statement.split('{').skip(1);
        let mut names = names.map(|rest| rest.split_once('}').map_or(rest, |(name, _)| name));
        names.find(|name| *name != FOUND && !attributes.contains(name))
    }
}

impl Finder {
    pub(crate) fn new(
        cues: BTreeSet<String>,
        skip: BTreeSet<String>,
        endings: BTreeMap<String, String>,
    ) -> Self {
        Self {
            cues,
            skip,
            endings,
            ..Self::default()
        }
    }

    /// Adds an object under a name and a number.
    pub(crate) fn add(&mut self, name: &str, number: &str, object: usize) {
        let words = words(name).len();
        self.longest = self.longest.max(words);
        let key = comparable_text(name);
        self.names.insert(key.clone());
        let entry = Entry {
            label: format!("{name} {number}"),
            objects: BTreeSet::new(),
        };
        let numbers = self.entries.entry(number.to_owned()).or_default();
        numbers.entry(key).or_insert(entry).objects.insert(object);
    }

    fn find(&self, words: &[&str], said: Said) -> Vec<&Entry> {
        let mut found = Vec::new();
        let numbers = words.iter().enumerate();
        for (index, number) in numbers.filter(|(_, word)| is_number(word)) {
            let Some(entries) = self.entries.get(*number) else {
                continue;
            };
            let (before, rest) = words.split_at(index);
            let after = rest.get(1..).unwrap_or_default();
            let has_cue = self.has_cue(before);
            if said == Said::InPassing && !self.cues.is_empty() && !has_cue {
                continue;
            }
            let kept = |words: &[&str]| -> Vec<String> {
                let words = words.iter().map(|word| comparable_text(word));
                words.filter(|word| !self.is_skipped(word)).collect()
            };
            let mut name = self.name_at_end(&kept(before));
            // `Flurstück 185/3 in Hirsau`
            if name.is_none() && !self.skip.is_empty() {
                name = self.name_at_start(&kept(after));
            }
            match name {
                Some(name) => found.extend(entries.get(&name)),
                None if has_cue => found.extend(entries.values()),
                None => {}
            }
        }
        found
    }

    /// Whether a cue announces the number that follows these words.
    fn has_cue(&self, before: &[&str]) -> bool {
        let mut words = before.iter().rev().map(|word| comparable_text(word));
        let near = words.find(|word| !self.skip.contains(word));
        near.is_some_and(|word| self.cues.contains(&word))
    }

    fn is_skipped(&self, word: &str) -> bool {
        self.skip.contains(word) || self.cues.contains(word)
    }

    fn name_at_end(&self, words: &[String]) -> Option<String> {
        let first = words.len().saturating_sub(self.longest);
        (first..words.len()).find_map(|start| self.name(&words.get(start..)?.concat()))
    }

    fn name_at_start(&self, words: &[String]) -> Option<String> {
        let longest = words.len().min(self.longest);
        let mut ends = (1..=longest).rev();
        ends.find_map(|end| self.name(&words.get(..end)?.concat()))
    }

    /// The known name that is meant, if its ending may be abbreviated.
    fn name(&self, said: &str) -> Option<String> {
        if self.names.contains(said) {
            return Some(said.to_owned());
        }
        self.endings.iter().find_map(|(short, long)| {
            let name = format!("{}{long}", said.strip_suffix(short.as_str())?);
            self.names.contains(&name).then_some(name)
        })
    }

    fn is_name_in(&self, words: &[&str]) -> bool {
        let words: Vec<String> = words.iter().map(|word| comparable_text(word)).collect();
        (1..=words.len()).any(|end| {
            words
                .get(..end)
                .is_some_and(|words| self.name_at_end(words).is_some())
        })
    }
}

fn placeholder(name: &str) -> String {
    format!("{{{name}}}")
}

/// Words and numbers such as `Dr.-Barth-Straße` and `185/3`.
fn words(text: &str) -> Vec<&str> {
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '/' | '.' | '-');
    text.split(|c: char| !is_part(c))
        .map(|word| word.trim_matches(['/', '.', '-']))
        .filter(|word| !word.is_empty())
        .collect()
}

fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
        && word.chars().all(|c| c.is_ascii_digit() || c == '/')
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISTRICTS: [(&str, &str, i64); 5] = [
        ("Oberdorf", "12", 400),
        ("Oberdorf", "185/3", 512),
        ("Unterdorf", "185/3", 1373),
        ("Unterdorf", "7", 90),
        ("Bad Unterdorf", "7", 95),
    ];

    /// Streets with a house number, and the position of the parcel.
    const ADDRESSES: [(&str, &str, usize); 6] = [
        ("Marktplatz", "9", 0),
        ("Hohe Straße", "9", 1),
        ("Dr.-Barth-Straße", "9/1", 2),
        ("In der Insel", "3", 3),
        ("Grüner Weg", "4", 0),
        ("Oberer Grüner Weg", "4", 1),
    ];

    /// An invented register of parcels.
    fn parcels() -> Register {
        let unit = fachverfahren_expr::Unit::parse("m2").unwrap();
        let endings = BTreeMap::from([("str".to_owned(), "strasse".to_owned())]);
        let mut by_address = Finder::new(BTreeSet::new(), BTreeSet::new(), endings);
        for (street, number, object) in ADDRESSES {
            by_address.add(street, number, object);
        }
        let set = |words: &[&str]| words.iter().map(|word| comparable_text(word)).collect();
        let mut by_district = Finder::new(
            set(&["Flurstück", "Flst"]),
            set(&["Gemarkung", "Nr", "in"]),
            BTreeMap::new(),
        );
        let mut objects = Vec::new();
        for (index, (district, number, area)) in DISTRICTS.into_iter().enumerate() {
            by_district.add(district, number, index);
            objects.push(Object::from([
                ("gemarkung".to_owned(), Value::Text(district.to_owned())),
                (
                    "flaeche".to_owned(),
                    Value::Quantity(area.into(), unit.clone()),
                ),
            ]));
        }
        Register {
            title: "Kataster".to_owned(),
            as_of: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            attribution: "Quelle: Test".to_owned(),
            object: "Grundstueck".to_owned(),
            statement: "Zu „{found}“ gehören {flaeche} in {gemarkung}.".to_owned(),
            objects,
            finders: vec![by_address, by_district],
        }
    }

    fn label(text: &str, said: Said) -> String {
        match parcels().search(text, said) {
            Search::One(found) => found.label,
            other @ (Search::Several(_) | Search::Unknown | Search::Nothing) => {
                format!("{other:?}")
            }
        }
    }

    #[test]
    fn spellings_of_an_address() {
        for (text, expected) in [
            ("Marktplatz 9", "Marktplatz 9"),
            ("am marktplatz 9, 75365 Calw.", "Marktplatz 9"),
            ("Hohe Str. 9", "Hohe Straße 9"),
            ("Hohestr. 9", "Hohe Straße 9"),
            ("Dr. Barth-Strasse 9/1", "Dr.-Barth-Straße 9/1"),
            ("in der insel 3", "In der Insel 3"),
            ("Oberer Grüner Weg 4", "Oberer Grüner Weg 4"),
            ("Gruener Weg 4", "Grüner Weg 4"),
        ] {
            for said in [Said::InAnswer, Said::InPassing] {
                assert_eq!(label(text, said), expected, "{text}");
            }
        }
    }

    #[test]
    fn spellings_of_a_parcel() {
        for (text, expected) in [
            ("Flurstück 185/3 in Oberdorf", "Oberdorf 185/3"),
            ("Gemarkung Unterdorf, Flst. Nr. 185/3", "Unterdorf 185/3"),
            ("Flurstück 12", "Oberdorf 12"),
            ("Flurstück 7, Bad Unterdorf", "Bad Unterdorf 7"),
        ] {
            for said in [Said::InAnswer, Said::InPassing] {
                assert_eq!(label(text, said), expected, "{text}");
            }
        }
        assert_eq!(label("Oberdorf 185/3", Said::InAnswer), "Oberdorf 185/3");
    }

    #[test]
    fn numbers_in_passing_are_no_parcels() {
        for text in ["Ich habe in Oberdorf 12 Bäume.", "Seit 12 Jahren."] {
            assert_eq!(label(text, Said::InPassing), "Unknown", "{text}");
        }
    }

    #[test]
    fn what_is_not_clear_is_told_apart() {
        for (text, expected) in [
            ("Marktplatz 10", Search::Unknown),
            ("Marktplatz 9a", Search::Unknown),
            ("Am Marktplatz", Search::Unknown),
            ("Lange Gasse 9", Search::Unknown),
            ("Das weiß ich nicht.", Search::Nothing),
            (
                "Flurstück 185/3",
                Search::Several(vec!["Oberdorf 185/3".into(), "Unterdorf 185/3".into()]),
            ),
        ] {
            assert_eq!(parcels().search(text, Said::InAnswer), expected, "{text}");
        }
    }

    #[test]
    fn the_statement_names_what_was_found() {
        let register = parcels();
        let Search::One(found) = register.search("Flurstück 185/3 Unterdorf", Said::InAnswer)
        else {
            panic!("not found");
        };
        assert_eq!(
            register.statement(&found),
            "Zu „Unterdorf 185/3“ gehören 1.373 Quadratmeter in Unterdorf."
        );
        let attributes = BTreeSet::from(["flaeche"]);
        assert_eq!(register.unknown_placeholder(&attributes), Some("gemarkung"));
    }
}
