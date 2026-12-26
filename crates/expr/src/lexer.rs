//! Splits expression text into tokens.

use chrono::{NaiveDate, NaiveTime};
use rust_decimal::Decimal;

use crate::dates;
use crate::error::ExprError;
use crate::times;

/// Length of a date literal, `YYYY-MM-DD`.
const DATE_LENGTH: usize = 10;

/// Operators and punctuation; longer spellings come before their prefixes.
const SYMBOLS: [&str; 13] = [
    "!=", "<=", ">=", "=", "<", ">", "+", "-", "*", "/", "(", ")", ",",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Number(Decimal),
    Date(NaiveDate),
    Time(NaiveTime),
    Text(String),
    /// Names, function names, units, and the words `and`, `or`, `not`, ...
    Word(String),
    Symbol(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    /// Byte offset in the text.
    pub(crate) position: usize,
}

impl TokenKind {
    /// The token roughly as written, for error messages.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Number(number) => number.to_string(),
            Self::Date(date) => date.to_string(),
            Self::Time(time) => times::written(*time),
            Self::Text(text) => format!("\"{text}\""),
            Self::Word(word) => word.clone(),
            Self::Symbol(symbol) => (*symbol).to_owned(),
        }
    }
}

pub(crate) fn tokenize(text: &str) -> Result<Vec<Token>, ExprError> {
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        // `rest` is always a suffix of `text`, so the difference is its offset.
        let position = text.len().abs_diff(rest.len());
        let (kind, remaining) = next_token(first, rest, position)?;
        tokens.push(Token { kind, position });
        rest = remaining.trim_start();
    }
    Ok(tokens)
}

fn next_token(first: char, rest: &str, position: usize) -> Result<(TokenKind, &str), ExprError> {
    if first.is_ascii_digit() {
        return literal(rest, position);
    }
    if first == '"' {
        return text_literal(rest, position);
    }
    if first.is_alphabetic() || first == '_' {
        let (word, remaining) = split_while(rest, |c| c.is_alphanumeric() || c == '_');
        return Ok((TokenKind::Word(word.to_owned()), remaining));
    }
    for symbol in SYMBOLS {
        if let Some(remaining) = rest.strip_prefix(symbol) {
            return Ok((TokenKind::Symbol(symbol), remaining));
        }
    }
    Err(ExprError::UnexpectedCharacter {
        found: first,
        position,
    })
}

fn literal(rest: &str, position: usize) -> Result<(TokenKind, &str), ExprError> {
    if let Some((candidate, remaining)) = rest.split_at_checked(DATE_LENGTH)
        && dates::has_iso_shape(candidate)
        && !remaining.starts_with(|c: char| c.is_ascii_digit())
    {
        let date = dates::parse_iso(candidate).ok_or_else(|| ExprError::InvalidDate {
            text: candidate.to_owned(),
            position,
        })?;
        return Ok((TokenKind::Date(date), remaining));
    }

    if let Some((candidate, remaining)) = rest.split_at_checked(times::TIME_LENGTH)
        && times::has_shape(candidate)
        && !remaining.starts_with(|c: char| c.is_ascii_digit())
    {
        let time = times::parse(candidate).ok_or_else(|| ExprError::InvalidTime {
            text: candidate.to_owned(),
            position,
        })?;
        return Ok((TokenKind::Time(time), remaining));
    }

    let (written, remaining) = split_while(rest, |c| c.is_ascii_digit() || c == '.');
    let invalid = || ExprError::InvalidNumber {
        text: written.to_owned(),
        position,
    };
    if written.ends_with('.') {
        return Err(invalid());
    }
    // `from_str_exact` rejects digits it would otherwise round away.
    let number = Decimal::from_str_exact(written).map_err(|_| invalid())?;
    Ok((TokenKind::Number(number), remaining))
}

fn text_literal(rest: &str, position: usize) -> Result<(TokenKind, &str), ExprError> {
    let unterminated = ExprError::UnterminatedText { position };
    let Some(body) = rest.strip_prefix('"') else {
        return Err(unterminated);
    };
    let Some((text, remaining)) = body.split_once('"') else {
        return Err(unterminated);
    };
    Ok((TokenKind::Text(text.to_owned()), remaining))
}

fn split_while(text: &str, accept: impl Fn(char) -> bool) -> (&str, &str) {
    let end = text.find(|c| !accept(c)).unwrap_or(text.len());
    text.split_at(end)
}
