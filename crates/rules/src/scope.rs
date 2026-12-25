//! Which names mean what, for the type check.

use std::collections::HashMap;

use fachverfahren_expr::{NameError, Names, TableSignature, Type, is_valid_name};

use crate::error::Problems;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameKind {
    Input,
    Parameter,
    Rule,
}

#[derive(Debug)]
struct Symbol {
    /// The list whose elements carry the name, or `None` for the whole case.
    list: Option<String>,
    kind: NameKind,
    value_type: Type,
}

/// All names of a ruleset.
#[derive(Debug, Default)]
pub(crate) struct Scope {
    /// Only fields of different lists can share a name.
    symbols: HashMap<String, Vec<Symbol>>,
    tables: HashMap<String, TableSignature>,
    modules: Vec<String>,
}

impl Scope {
    pub(crate) fn new(modules: Vec<String>) -> Self {
        Self {
            modules,
            ..Self::default()
        }
    }

    /// Declares a name; `list` is the list whose elements carry it.
    pub(crate) fn declare(
        &mut self,
        name: &str,
        list: Option<&str>,
        kind: NameKind,
        value_type: Type,
        location: &str,
        problems: &mut Problems,
    ) {
        if !is_valid_name(name) {
            problems.add(location, format!("{name:?} is not a valid name"));
        }
        let symbols = self.symbols.entry(name.to_owned()).or_default();
        let clash = symbols.iter().any(|other| {
            let both_fields = kind == NameKind::Input && other.kind == NameKind::Input;
            let different_lists =
                list.is_some() && other.list.is_some() && other.list.as_deref() != list;
            !(both_fields && different_lists)
        });
        if clash {
            problems.add(location, format!("the name `{name}` is already used"));
        }
        symbols.push(Symbol {
            list: list.map(str::to_owned),
            kind,
            value_type,
        });
    }

    pub(crate) fn declare_table(&mut self, name: &str, signature: TableSignature) {
        self.tables.insert(name.to_owned(), signature);
    }

    fn find(&self, name: &str, lists: &[String]) -> Result<&Symbol, NameError> {
        let mut in_reach = self
            .symbols
            .get(name)
            .into_iter()
            .flatten()
            .filter(|symbol| match &symbol.list {
                Some(list) => lists.contains(list),
                None => true,
            });
        let first = in_reach.next().ok_or(NameError::Unknown)?;
        if in_reach.next().is_some() {
            return Err(NameError::Ambiguous);
        }
        Ok(first)
    }
}

impl Names for Scope {
    fn type_of(&self, name: &str, lists: &[String]) -> Result<Type, NameError> {
        self.find(name, lists)
            .map(|symbol| symbol.value_type.clone())
    }

    fn is_list(&self, name: &str) -> bool {
        self.find(name, &[])
            .is_ok_and(|symbol| matches!(symbol.value_type, Type::List | Type::Months))
    }

    fn is_input(&self, name: &str, lists: &[String]) -> bool {
        self.find(name, lists)
            .is_ok_and(|symbol| symbol.kind == NameKind::Input)
    }

    fn table(&self, name: &str) -> Option<&TableSignature> {
        self.tables.get(name)
    }

    fn has_module(&self, module: &str) -> bool {
        self.modules.iter().any(|used| used == module)
    }
}
