//! Inputs of a case, addressed by flat field paths such as `hunde[1].rasse`.

use std::collections::{BTreeMap, BTreeSet};

use fachverfahren_rules::Channel;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::lookup::Finding;

/// Longest accepted list; bounds the work a single call can cause.
pub(crate) const MAX_LIST_LENGTH: usize = 50;

/// Wordings that mean "no answer"; compared in lower case.
const UNKNOWN_WORDINGS: [&str; 6] = [
    "",
    "unbekannt",
    "weiß nicht",
    "weiss nicht",
    "keine angabe",
    "unknown",
];

/// Whether a value says that the person does not know the answer.
pub(crate) fn means_unknown(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|text| UNKNOWN_WORDINGS.contains(&text.trim().to_lowercase().as_str()))
}

/// A parsed field path. The index of the first list element is 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FieldPath {
    /// `steuerjahr`, or a list as a whole, `hunde`.
    Field(String),
    /// `hunde[1]`
    Item { list: String, index: usize },
    /// `hunde[1].rasse`
    ItemField {
        list: String,
        index: usize,
        field: String,
    },
}

impl FieldPath {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let Some((list, rest)) = text.split_once('[') else {
            return is_name(text).then(|| Self::Field(text.to_owned()));
        };
        let (index, rest) = rest.split_once(']')?;
        let index = index.parse().ok()?;
        if !is_name(list) {
            return None;
        }
        let list = list.to_owned();
        if rest.is_empty() {
            return Some(Self::Item { list, index });
        }
        let field = rest.strip_prefix('.').filter(|field| is_name(field))?;
        Some(Self::ItemField {
            list,
            index,
            field: field.to_owned(),
        })
    }
}

fn is_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The path of a field of a list element.
pub(crate) fn item_path(list: &str, index: usize, field: &str) -> String {
    format!("{list}[{index}].{field}")
}

/// Why a change to a list was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListConflict {
    /// The new length would drop elements that carry inputs.
    WouldLoseInputs,
    /// The path addresses an element behind the end.
    BehindEnd,
}

/// A value as it was sent, and through which channel.
///
/// The wording is kept, not its classification, so that a better ruleset can
/// classify it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Stored {
    pub(crate) value: Value,
    pub(crate) channel: Channel,
}

/// All inputs known for a case.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct CaseInputs {
    pub(crate) fields: BTreeMap<String, Stored>,
    /// Each element holds only the inputs already given.
    pub(crate) lists: BTreeMap<String, Vec<BTreeMap<String, Stored>>>,
    /// Paths the server found in free text and nobody entered or changed.
    #[serde(default)]
    pub(crate) understood: BTreeSet<String>,
    /// Paths whose question was repeated because of an unknown wording.
    #[serde(default)]
    pub(crate) asked_again: BTreeSet<String>,
    /// Where values the server took from a register come from, by path. They
    /// are in `understood` as well, until the person enters something else.
    #[serde(default)]
    pub(crate) found: BTreeMap<String, Finding>,
    /// Paths the person does not want to or cannot say anything about.
    #[serde(default)]
    pub(crate) skipped: BTreeSet<String>,
}

impl CaseInputs {
    pub(crate) fn set_field(&mut self, field: &str, value: Stored) {
        self.fields.insert(field.to_owned(), value);
    }

    pub(crate) fn clear_field(&mut self, field: &str) {
        self.fields.remove(field);
        self.lists.remove(field);
    }

    /// The value at a path; for a list its length.
    pub(crate) fn value(&self, path: &str) -> Option<Value> {
        match FieldPath::parse(path)? {
            FieldPath::Field(name) => match self.fields.get(&name) {
                Some(stored) => Some(stored.value.clone()),
                None => self.list_length(&name).map(|length| json!(length)),
            },
            FieldPath::Item { .. } => None,
            FieldPath::ItemField { list, index, field } => {
                let stored = self.lists.get(&list)?.get(index)?.get(&field)?;
                Some(stored.value.clone())
            }
        }
    }

    /// The length of a list, or `None` if it was not given yet.
    pub(crate) fn list_length(&self, list: &str) -> Option<usize> {
        self.lists.get(list).map(Vec::len)
    }

    /// Grows a list with empty elements or drops empty ones at its end.
    pub(crate) fn set_list_length(
        &mut self,
        list: &str,
        length: usize,
    ) -> Result<(), ListConflict> {
        let items = self.lists.entry(list.to_owned()).or_default();
        if items.iter().skip(length).any(|item| !item.is_empty()) {
            return Err(ListConflict::WouldLoseInputs);
        }
        items.resize_with(length, BTreeMap::new);
        Ok(())
    }

    /// Removes an element; the following ones move up.
    pub(crate) fn remove_item(&mut self, list: &str, index: usize) -> Result<(), ListConflict> {
        let items = self.lists.get_mut(list).ok_or(ListConflict::BehindEnd)?;
        if index >= items.len() {
            return Err(ListConflict::BehindEnd);
        }
        items.remove(index);
        Ok(())
    }

    /// Sets a field of an element, or clears it if `value` is `None`.
    pub(crate) fn set_item_field(
        &mut self,
        list: &str,
        index: usize,
        field: &str,
        value: Option<Stored>,
    ) -> Result<(), ListConflict> {
        let item = self
            .lists
            .get_mut(list)
            .and_then(|items| items.get_mut(index))
            .ok_or(ListConflict::BehindEnd)?;
        match value {
            Some(value) => item.insert(field.to_owned(), value),
            None => item.remove(field),
        };
        Ok(())
    }

    /// All inputs as flat paths, the form in which the model sends them.
    ///
    /// `is_visible` decides by list and field name what is included.
    pub(crate) fn flat(
        &self,
        is_visible: impl Fn(Option<&str>, &str) -> bool,
    ) -> BTreeMap<String, Value> {
        let mut flat = BTreeMap::new();
        for (field, stored) in &self.fields {
            if is_visible(None, field) {
                flat.insert(field.clone(), stored.value.clone());
            }
        }
        for (list, items) in &self.lists {
            flat.insert(list.clone(), items.len().into());
            for (index, item) in items.iter().enumerate() {
                for (field, stored) in item {
                    if is_visible(Some(list), field) {
                        flat.insert(item_path(list, index, field), stored.value.clone());
                    }
                }
            }
        }
        flat
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn breed() -> Stored {
        Stored {
            value: json!("Pudel"),
            channel: Channel::Citizen,
        }
    }

    #[test]
    fn paths() {
        assert_eq!(
            FieldPath::parse("jahr"),
            Some(FieldPath::Field("jahr".to_owned()))
        );
        assert_eq!(
            FieldPath::parse("hunde[1]"),
            Some(FieldPath::Item {
                list: "hunde".to_owned(),
                index: 1
            })
        );
        assert_eq!(
            FieldPath::parse("hunde[0].rasse"),
            Some(FieldPath::ItemField {
                list: "hunde".to_owned(),
                index: 0,
                field: "rasse".to_owned()
            })
        );
        for text in [
            "",
            "a b",
            "hunde[",
            "hunde[x].rasse",
            "hunde[-1]",
            "hunde[0]rasse",
            "hunde[0].",
            "[0].a",
        ] {
            assert_eq!(FieldPath::parse(text), None, "{text}");
        }
    }

    #[test]
    fn list_length_never_drops_inputs() {
        let mut inputs = CaseInputs::default();
        inputs.set_list_length("hunde", 3).unwrap();
        inputs
            .set_item_field("hunde", 1, "rasse", Some(breed()))
            .unwrap();
        assert_eq!(inputs.set_list_length("hunde", 2), Ok(()));
        assert_eq!(
            inputs.set_list_length("hunde", 1),
            Err(ListConflict::WouldLoseInputs)
        );
        assert_eq!(inputs.list_length("hunde"), Some(2));
    }

    #[test]
    fn removing_an_item_moves_the_following_up() {
        let mut inputs = CaseInputs::default();
        inputs.set_list_length("hunde", 2).unwrap();
        inputs
            .set_item_field("hunde", 1, "rasse", Some(breed()))
            .unwrap();
        inputs.remove_item("hunde", 0).unwrap();
        assert_eq!(
            inputs.flat(|_, _| true),
            BTreeMap::from([
                ("hunde".to_owned(), json!(1)),
                ("hunde[0].rasse".to_owned(), json!("Pudel"))
            ])
        );
        assert_eq!(inputs.remove_item("hunde", 1), Err(ListConflict::BehindEnd));
    }

    #[test]
    fn unknown_is_not_an_answer() {
        assert!(means_unknown(&json!(" Unbekannt ")));
        assert!(means_unknown(&json!("")));
        assert!(!means_unknown(&json!("Pudel")));
        assert!(!means_unknown(&json!(0)));
    }
}
