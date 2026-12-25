//! What an expression needs to know about its surroundings.

use std::fmt;

use crate::error::ExprError;
use crate::value::{Type, Value};

/// The types of a table's keys and cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSignature {
    /// One type per axis, in order.
    pub keys: Vec<Type>,
    /// The type of every cell.
    pub result: Type,
}

/// Why a name could not be resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    /// Nothing has this name.
    Unknown,
    /// More than one thing in reach has this name.
    Ambiguous,
}

/// Static view of the surroundings, for the type check.
///
/// `lists` names the lists whose elements are in reach, outermost first:
/// the list of the rule's `for_each` and those of enclosing `count` and `sum`.
pub trait Names {
    /// The type of an input, parameter, or rule.
    ///
    /// # Errors
    ///
    /// Returns a [`NameError`] if the name is unknown or ambiguous.
    fn type_of(&self, name: &str, lists: &[String]) -> Result<Type, NameError>;

    /// Whether `name` is a list whose elements can be visited.
    fn is_list(&self, name: &str) -> bool;

    /// Whether `name` is an input in reach.
    fn is_input(&self, name: &str, lists: &[String]) -> bool;

    /// The signature of a table.
    fn table(&self, name: &str) -> Option<&TableSignature>;

    /// Whether the functions of a module may be used.
    fn has_module(&self, module: &str) -> bool;
}

/// Surroundings without any names, for plain calculations.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NoNames;

impl Names for NoNames {
    fn type_of(&self, _name: &str, _lists: &[String]) -> Result<Type, NameError> {
        Err(NameError::Unknown)
    }

    fn is_list(&self, _name: &str) -> bool {
        false
    }

    fn is_input(&self, _name: &str, _lists: &[String]) -> bool {
        false
    }

    fn table(&self, _name: &str) -> Option<&TableSignature> {
        None
    }

    fn has_module(&self, _module: &str) -> bool {
        false
    }
}

/// The current element of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// The list's name.
    pub list: String,
    /// The element's position, starting at 0.
    pub index: usize,
}

/// An input that is needed but not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingInput {
    /// The list element the input belongs to, if any.
    pub element: Option<Element>,
    /// The input's name.
    pub name: String,
}

/// Written as a path, e.g. `kinder[1].alter`.
impl fmt::Display for MissingInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(element) = &self.element {
            write!(f, "{}[{}].", element.list, element.index)?;
        }
        f.write_str(&self.name)
    }
}

/// Why an evaluation has no result.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EvalError {
    /// The calculation itself failed.
    #[error(transparent)]
    Expression(#[from] ExprError),
    /// An input is needed first. This is an expected outcome, not a defect.
    #[error("input {0} is missing")]
    Missing(MissingInput),
    /// A table has no cell for a value.
    #[error("table {table:?} has no entry for {key:?}")]
    NotInTable {
        /// The table.
        table: String,
        /// The key without entry.
        key: String,
    },
}

/// Values of the surroundings, for the evaluation.
pub trait Context {
    /// The value of an input, parameter, or rule for the given elements.
    ///
    /// # Errors
    ///
    /// Returns an [`EvalError`] if an input is missing or a rule fails.
    fn value(&mut self, name: &str, elements: &[Element]) -> Result<Value, EvalError>;

    /// The number of elements of a list.
    ///
    /// # Errors
    ///
    /// Returns an [`EvalError`] if the list is not known yet.
    fn list_length(&mut self, list: &str) -> Result<usize, EvalError>;

    /// Whether an input was given.
    fn is_set(&self, name: &str, elements: &[Element]) -> bool;

    /// Reads a table.
    ///
    /// # Errors
    ///
    /// Returns an [`EvalError`] if the table has no cell for the keys.
    fn lookup(&mut self, table: &str, keys: &[Value]) -> Result<Value, EvalError>;
}

/// Surroundings without any values.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NoValues;

impl NoValues {
    fn unknown(name: &str) -> EvalError {
        EvalError::Expression(ExprError::UnknownName {
            name: name.to_owned(),
            position: 0,
        })
    }
}

impl Context for NoValues {
    fn value(&mut self, name: &str, _elements: &[Element]) -> Result<Value, EvalError> {
        Err(Self::unknown(name))
    }

    fn list_length(&mut self, list: &str) -> Result<usize, EvalError> {
        Err(Self::unknown(list))
    }

    fn is_set(&self, _name: &str, _elements: &[Element]) -> bool {
        false
    }

    fn lookup(&mut self, table: &str, _keys: &[Value]) -> Result<Value, EvalError> {
        Err(Self::unknown(table))
    }
}
