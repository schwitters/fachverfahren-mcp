//! Calendar arithmetic shared by expressions and the date tool.

use chrono::{Datelike, Days, Months, NaiveDate};

use crate::error::ExprError;

/// First supported year.
pub const MIN_YEAR: i32 = 1;
/// Last supported year; `9999-12-31` is used as "no end".
pub const MAX_YEAR: i32 = 9999;

/// Number of months in a year, as a list length.
pub const MONTHS_IN_YEAR: usize = 12;

const MONTHS_PER_YEAR: u32 = 12;

/// A step width for [`add`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateUnit {
    /// Days.
    Day,
    /// Calendar months.
    Month,
    /// Years of twelve calendar months.
    Year,
}

impl DateUnit {
    /// Reads `day`, `month`, or `year`.
    #[must_use]
    pub fn from_symbol(symbol: &str) -> Option<Self> {
        match symbol {
            "day" => Some(Self::Day),
            "month" => Some(Self::Month),
            "year" => Some(Self::Year),
            _ => None,
        }
    }
}

/// Whether `text` has the shape `YYYY-MM-DD`, regardless of its value.
pub(crate) fn has_iso_shape(text: &str) -> bool {
    text.len() == 10
        && text.char_indices().all(|(index, c)| {
            if index == 4 || index == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Reads a date written exactly as `YYYY-MM-DD`.
#[must_use]
pub fn parse_iso(text: &str) -> Option<NaiveDate> {
    if !has_iso_shape(text) {
        return None;
    }
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    in_range(date).ok()
}

fn in_range(date: NaiveDate) -> Result<NaiveDate, ExprError> {
    if (MIN_YEAR..=MAX_YEAR).contains(&date.year()) {
        Ok(date)
    } else {
        Err(ExprError::DateOutOfRange)
    }
}

/// Moves a date by `amount` units, backwards if negative.
///
/// If the target month has no such day, the result is its last day:
/// 31 January plus one month is 28 or 29 February.
///
/// # Errors
///
/// Returns [`ExprError::DateOutOfRange`] if the result leaves the supported years.
pub fn add(date: NaiveDate, amount: i32, unit: DateUnit) -> Result<NaiveDate, ExprError> {
    let magnitude = amount.unsigned_abs();
    let moved = match unit {
        DateUnit::Day => {
            let days = Days::new(magnitude.into());
            if amount < 0 {
                date.checked_sub_days(days)
            } else {
                date.checked_add_days(days)
            }
        }
        DateUnit::Month => add_months(date, magnitude, amount < 0),
        DateUnit::Year => magnitude
            .checked_mul(MONTHS_PER_YEAR)
            .and_then(|months| add_months(date, months, amount < 0)),
    };
    in_range(moved.ok_or(ExprError::DateOutOfRange)?)
}

fn add_months(date: NaiveDate, months: u32, backwards: bool) -> Option<NaiveDate> {
    if backwards {
        date.checked_sub_months(Months::new(months))
    } else {
        date.checked_add_months(Months::new(months))
    }
}

/// The first day of the date's month.
///
/// # Errors
///
/// Returns [`ExprError::DateOutOfRange`] if the date is not supported.
pub fn month_start(date: NaiveDate) -> Result<NaiveDate, ExprError> {
    date.with_day(1).ok_or(ExprError::DateOutOfRange)
}

/// The last day of the date's month.
///
/// # Errors
///
/// Returns [`ExprError::DateOutOfRange`] if the date is not supported.
pub fn month_end(date: NaiveDate) -> Result<NaiveDate, ExprError> {
    let last_day = u32::from(date.num_days_in_month());
    date.with_day(last_day).ok_or(ExprError::DateOutOfRange)
}

/// The first day of the month after the date's month.
///
/// # Errors
///
/// Returns [`ExprError::DateOutOfRange`] if that day leaves the supported years.
pub fn next_month_start(date: NaiveDate) -> Result<NaiveDate, ExprError> {
    add(month_start(date)?, 1, DateUnit::Month)
}

/// 1 January of `year`.
///
/// # Errors
///
/// Returns [`ExprError::DateOutOfRange`] if the year is not supported.
pub fn year_start(year: i32) -> Result<NaiveDate, ExprError> {
    let date = NaiveDate::from_ymd_opt(year, 1, 1).ok_or(ExprError::DateOutOfRange)?;
    in_range(date)
}

/// First and last day of a month of `year`; `index` 0 is January.
///
/// # Errors
///
/// Returns [`ExprError::DateOutOfRange`] if there is no such month.
pub fn month_of_year(year: i32, index: usize) -> Result<(NaiveDate, NaiveDate), ExprError> {
    if index >= MONTHS_IN_YEAR {
        return Err(ExprError::DateOutOfRange);
    }
    let offset = i32::try_from(index).map_err(|_| ExprError::DateOutOfRange)?;
    let first = add(year_start(year)?, offset, DateUnit::Month)?;
    Ok((first, month_end(first)?))
}

/// Days from `from` to `to`; negative if `to` is earlier.
#[must_use]
pub fn days_between(from: NaiveDate, to: NaiveDate) -> i64 {
    to.signed_duration_since(from).num_days()
}

/// Completed months from `from` to `to`; negative if `to` is earlier.
///
/// This is the largest `n` for which [`add`] moves `from` by `n` months
/// without passing `to`: 15 January to 14 March is one month, to 15 March two.
///
/// # Errors
///
/// Returns [`ExprError::DateOutOfRange`] if a date is not supported.
pub fn months_between(from: NaiveDate, to: NaiveDate) -> Result<i32, ExprError> {
    if to < from {
        return months_between(to, from)?
            .checked_neg()
            .ok_or(ExprError::Overflow);
    }
    let months = month_index(to)?
        .checked_sub(month_index(from)?)
        .ok_or(ExprError::Overflow)?;
    if add(from, months, DateUnit::Month)? <= to {
        return Ok(months);
    }
    months.checked_sub(1).ok_or(ExprError::Overflow)
}

/// Months since year 0, so that consecutive months differ by one.
fn month_index(date: NaiveDate) -> Result<i32, ExprError> {
    let month = i32::try_from(date.month0()).map_err(|_| ExprError::Overflow)?;
    date.year()
        .checked_mul(12)
        .and_then(|months| months.checked_add(month))
        .ok_or(ExprError::Overflow)
}
