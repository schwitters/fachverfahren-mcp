//! Errors of the expression engine.

use crate::value::Type;

/// Why an expression was rejected or could not be evaluated.
///
/// `position` is a byte offset into the expression text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExprError {
    /// The text exceeds the accepted length.
    #[error("expression is longer than {max} bytes")]
    TooLong {
        /// Longest accepted length in bytes.
        max: usize,
    },
    /// Parentheses or operators are nested too deeply.
    #[error("expression is nested deeper than {max} levels")]
    TooDeep {
        /// Deepest accepted nesting.
        max: usize,
    },
    /// More operators than the evaluator accepts.
    #[error("expression has more than {max} operators")]
    TooManyOperators {
        /// Largest accepted number of operators.
        max: usize,
    },
    /// A character that has no meaning in the language.
    #[error("unexpected character {found:?} at {position}")]
    UnexpectedCharacter {
        /// The character.
        found: char,
        /// Where it was found.
        position: usize,
    },
    /// A number that is malformed or has too many digits.
    #[error("invalid number {text:?} at {position}")]
    InvalidNumber {
        /// The number as written.
        text: String,
        /// Where it was found.
        position: usize,
    },
    /// A date literal that names no calendar day.
    #[error("invalid date {text:?} at {position}")]
    InvalidDate {
        /// The date as written.
        text: String,
        /// Where it was found.
        position: usize,
    },
    /// A time literal outside of `00:00` to `23:59`.
    #[error("invalid time {text:?} at {position}")]
    InvalidTime {
        /// The time as written.
        text: String,
        /// Where it was found.
        position: usize,
    },
    /// A text literal without closing quote.
    #[error("unterminated text starting at {position}")]
    UnterminatedText {
        /// Where the text starts.
        position: usize,
    },
    /// A token that does not fit at its place.
    #[error("unexpected {found:?} at {position}")]
    UnexpectedToken {
        /// The token as written.
        found: String,
        /// Where it was found.
        position: usize,
    },
    /// The expression ends too early.
    #[error("unexpected end of expression")]
    UnexpectedEnd,
    /// A name that is not defined.
    #[error("unknown name {name:?} at {position}")]
    UnknownName {
        /// The name.
        name: String,
        /// Where it was found.
        position: usize,
    },
    /// A name that means different things in the enclosing lists.
    #[error("name {name:?} at {position} is ambiguous")]
    AmbiguousName {
        /// The name.
        name: String,
        /// Where it was found.
        position: usize,
    },
    /// A name that must denote a list, but does not.
    #[error("{name:?} at {position} is not a list")]
    NotAList {
        /// The name.
        name: String,
        /// Where it was found.
        position: usize,
    },
    /// `is_set` was asked about something that is not an input.
    #[error("{name:?} at {position} is not an input")]
    NotAnInput {
        /// The name.
        name: String,
        /// Where it was found.
        position: usize,
    },
    /// A table that does not exist.
    #[error("unknown table {name:?} at {position}")]
    UnknownTable {
        /// The table name.
        name: String,
        /// Where it was found.
        position: usize,
    },
    /// A text that is not among the values of an enumeration.
    #[error("{value:?} at {position} is not one of the allowed values")]
    NotAnAllowedValue {
        /// The text.
        value: String,
        /// Where it was found.
        position: usize,
    },
    /// A function that does not exist.
    #[error("unknown function {name:?} at {position}")]
    UnknownFunction {
        /// The function name.
        name: String,
        /// Where it was found.
        position: usize,
    },
    /// A function was called with the wrong number of arguments.
    #[error("{function} takes {expected} arguments, found {found}")]
    ArgumentCount {
        /// The function or table name.
        function: String,
        /// Required number of arguments.
        expected: usize,
        /// Number of arguments given.
        found: usize,
    },
    /// Two operands must have the same type and unit, but differ.
    #[error("{left} and {right} cannot be combined at {position}")]
    Incompatible {
        /// Type of the left operand.
        left: Type,
        /// Type of the right operand.
        right: Type,
        /// Where the operation was found.
        position: usize,
    },
    /// An operand has a type the operation does not accept.
    #[error("expected {expected}, found {found} at {position}")]
    WrongType {
        /// Description of the accepted types.
        expected: &'static str,
        /// The type found.
        found: Type,
        /// Where the operand was found.
        position: usize,
    },
    /// Division by zero.
    #[error("division by zero")]
    DivisionByZero,
    /// A result exceeds the supported decimal range.
    #[error("number out of range")]
    Overflow,
    /// A whole number in a certain range was required.
    #[error("expected a whole number in the supported range, found {found}")]
    NotAWholeNumber {
        /// The number found.
        found: String,
    },
    /// A date falls outside the supported years.
    #[error("date outside the supported years")]
    DateOutOfRange,
}
