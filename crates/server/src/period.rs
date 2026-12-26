//! Reads times such as `gestern`, `Mitte März`, or `vor zwei Jahren im Januar`.
//!
//! The result is the period in which the day must lie. Nothing is guessed:
//! what leaves more room than that is not read at all.

use chrono::{Datelike, Days, Months, NaiveDate};
use fachverfahren_expr::dates;

use crate::wording;

/// Separates the days of a stored period, as in ISO 8601.
const SEPARATOR: char = '/';

/// A period of up to this many days is tried day by day.
const MAX_SINGLE_DAYS: i64 = 10;

/// `vor 200 Jahren` is no useful answer.
const MAX_AMOUNT: u32 = 100;

const THIS: [&str; 3] = ["diese", "diesen", "dieses"];

const LAST: [&str; 10] = [
    "letzte",
    "letzten",
    "letztes",
    "letzter",
    "vorige",
    "vorigen",
    "voriges",
    "vergangene",
    "vergangenen",
    "vergangenes",
];

const NEXT: [&str; 6] = [
    "nächste",
    "nächsten",
    "nächstes",
    "nächster",
    "kommende",
    "kommenden",
];

/// The first and the last day that can be meant; the same if it is clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Period {
    pub(crate) first: NaiveDate,
    pub(crate) last: NaiveDate,
}

/// A time somebody named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Time {
    pub(crate) period: Period,
    /// Whether it depends on the present day; the person should then see
    /// what the server made of it.
    pub(crate) is_relative: bool,
    /// Whether the year was left out, so that the next year may be meant too.
    pub(crate) is_year_open: bool,
    /// How many words it takes.
    pub(crate) length: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Day,
    Week,
    Month,
    Year,
}

/// Which part of a month is meant.
#[derive(Debug, Clone, Copy)]
enum Part {
    Whole,
    Beginning,
    Middle,
    End,
}

impl Period {
    fn new(first: NaiveDate, last: NaiveDate) -> Option<Self> {
        (first <= last).then_some(Self { first, last })
    }

    fn day(day: NaiveDate) -> Self {
        Self {
            first: day,
            last: day,
        }
    }

    fn year(year: i32) -> Option<Self> {
        Self::new(
            NaiveDate::from_ymd_opt(year, 1, 1)?,
            NaiveDate::from_ymd_opt(year, 12, 31)?,
        )
    }

    /// The same days one year later.
    pub(crate) fn a_year_later(self) -> Option<Self> {
        let later = |day: NaiveDate| day.checked_add_months(Months::new(12));
        Self::new(later(self.first)?, later(self.last)?)
    }

    /// People speak about what has happened, so it ends today at the latest.
    fn until(self, today: NaiveDate) -> Option<Self> {
        Self::new(self.first, self.last.min(today))
    }

    /// Reads a stored period; a single day is none.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let (first, last) = text.split_once(SEPARATOR)?;
        Self::new(dates::parse_iso(first)?, dates::parse_iso(last)?)
    }

    /// The form in which it is stored.
    pub(crate) fn stored(self) -> String {
        if self.first == self.last {
            self.first.to_string()
        } else {
            format!("{}{SEPARATOR}{}", self.first, self.last)
        }
    }

    /// Days to try in place of the whole period: its ends and, because rules
    /// count months, the first and last day of every month in it.
    pub(crate) fn samples(self) -> Vec<NaiveDate> {
        let days = self.first.iter_days().take_while(|day| *day <= self.last);
        if dates::days_between(self.first, self.last) < MAX_SINGLE_DAYS {
            return days.collect();
        }
        let is_sample = |day: &NaiveDate| {
            let is_month_end = day.succ_opt().is_none_or(|next| next.day() == 1);
            *day == self.first || *day == self.last || day.day() == 1 || is_month_end
        };
        days.filter(is_sample).collect()
    }
}

/// The only time in an answer, unless something else casts doubt on it.
pub(crate) fn in_answer(text: &str, today: NaiveDate) -> Option<Time> {
    let words = wording::words(text);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut found = None;
    let mut rest = Vec::new();
    let mut index = 0_usize;
    while let Some(tail) = words.get(index..).filter(|tail| !tail.is_empty()) {
        let length = match leading(tail, today) {
            Some(time) => {
                if found.replace(time).is_some() {
                    return None;
                }
                time.length
            }
            None => {
                rest.extend(tail.first().copied());
                1
            }
        };
        index = index.saturating_add(length);
    }
    if rest.iter().any(|word| wording::is_date_doubt(word)) {
        return None;
    }
    let mut numbers = rest.iter().filter(|word| has_digit(word));
    match (found, numbers.next(), numbers.next()) {
        (Some(time), None, _) => Some(time),
        // `Das war 2019.`
        (None, Some(year), None) => self::year(year),
        _ => None,
    }
}

/// `2019` as a time.
pub(crate) fn year(word: &str) -> Option<Time> {
    let period = Period::year(year_number(word)?)?;
    Some(Time {
        period,
        is_relative: false,
        is_year_open: false,
        length: 1,
    })
}

/// The time at the beginning of the words, which are in lower case.
pub(crate) fn leading(words: &[&str], today: NaiveDate) -> Option<Time> {
    if let Some((day, length)) = wording::leading_date(words) {
        return Some(Time {
            period: Period::day(day),
            is_relative: false,
            is_year_open: false,
            length,
        });
    }
    let as_named = |period: Period, length| Time {
        period,
        is_relative: true,
        is_year_open: false,
        length,
    };
    let relative = |period: Period, length| Some(as_named(period.until(today)?, length));
    if let Some(ago) = day_name(words.first()?) {
        let day = today.checked_sub_days(Days::new(ago))?;
        return relative(Period::day(day), 1);
    }
    if let Some((period, length)) = ago(words, today) {
        return relative(period, length);
    }
    if let Some((period, length)) = calendar_unit(words, today) {
        return relative(period, length);
    }
    if let Some((period, length)) = next_unit(words, today) {
        return Some(as_named(period, length));
    }
    if let Some(time) = day_without_year(words, today) {
        return Some(time);
    }
    month(words, today)
}

fn day_name(word: &str) -> Option<u64> {
    match word {
        "heute" => Some(0),
        "gestern" => Some(1),
        "vorgestern" => Some(2),
        _ => None,
    }
}

fn unit(word: &str) -> Option<Unit> {
    match word {
        "tag" | "tage" | "tagen" => Some(Unit::Day),
        "woche" | "wochen" => Some(Unit::Week),
        "monat" | "monate" | "monaten" => Some(Unit::Month),
        "jahr" | "jahre" | "jahren" => Some(Unit::Year),
        _ => None,
    }
}

/// `vor zwei Jahren`, `seit drei Wochen`, `vor zwei Jahren im Januar`.
///
/// Without a month the number is rounded, so half a unit more or less counts.
fn ago(words: &[&str], today: NaiveDate) -> Option<(Period, usize)> {
    let [start, amount, name, rest @ ..] = words else {
        return None;
    };
    if !["vor", "seit"].contains(start) {
        return None;
    }
    let amount = match *amount {
        "einem" => 1,
        other => wording::number_word(other)?,
    };
    if !(1..=MAX_AMOUNT).contains(&amount) {
        return None;
    }
    let unit = unit(name)?;
    if unit == Unit::Year {
        let year = today.year().checked_sub(i32::try_from(amount).ok()?)?;
        if let Some((period, length)) = month_in(rest, year) {
            return Some((period, length.checked_add(3)?));
        }
    }
    let days = |count: u64| today.checked_sub_days(Days::new(count));
    let months = |count: u32| today.checked_sub_months(Months::new(count));
    let period = match unit {
        Unit::Day => Period::day(days(amount.into())?),
        Unit::Week => {
            let middle = u64::from(amount).checked_mul(7)?;
            Period::new(days(middle.checked_add(4)?)?, days(middle.checked_sub(4)?)?)?
        }
        Unit::Month => {
            let middle = months(amount)?;
            let half = Days::new(15);
            Period::new(
                middle.checked_sub_days(half)?,
                middle.checked_add_days(half)?,
            )?
        }
        Unit::Year => {
            let middle = amount.checked_mul(12)?;
            Period::new(
                months(middle.checked_add(6)?)?,
                months(middle.checked_sub(6)?)?,
            )?
        }
    };
    Some((period, 3))
}

/// `letzte Woche`, `dieses Jahr`, `letztes Jahr im März`.
fn calendar_unit(words: &[&str], today: NaiveDate) -> Option<(Period, usize)> {
    let [which, name, rest @ ..] = words else {
        return None;
    };
    let is_last = LAST.contains(which);
    if !is_last && !THIS.contains(which) {
        return None;
    }
    let back = u32::from(is_last);
    let period = match unit(name)? {
        Unit::Day => return None,
        Unit::Week => {
            let weekday = today.weekday().num_days_from_monday();
            let monday = u64::from(weekday.checked_add(back.checked_mul(7)?)?);
            let monday = today.checked_sub_days(Days::new(monday))?;
            Period::new(monday, monday.checked_add_days(Days::new(6))?)?
        }
        Unit::Month => {
            let day = today.checked_sub_months(Months::new(back))?;
            Period::new(dates::month_start(day).ok()?, dates::month_end(day).ok()?)?
        }
        Unit::Year => {
            let year = today.year().checked_sub(i32::try_from(back).ok()?)?;
            if let Some((period, length)) = month_in(rest, year) {
                return Some((period, length.checked_add(2)?));
            }
            Period::year(year)?
        }
    };
    Some((period, 2))
}

/// `nächsten Monat`, `nächstes Jahr`, `nächstes Jahr im März`.
fn next_unit(words: &[&str], today: NaiveDate) -> Option<(Period, usize)> {
    let [which, name, rest @ ..] = words else {
        return None;
    };
    if !NEXT.contains(which) {
        return None;
    }
    let period = match unit(name)? {
        // Whether the coming week or the one after it is meant is not clear.
        Unit::Day | Unit::Week => return None,
        Unit::Month => {
            let day = today.checked_add_months(Months::new(1))?;
            Period::new(dates::month_start(day).ok()?, dates::month_end(day).ok()?)?
        }
        Unit::Year => {
            let year = today.year().checked_add(1)?;
            if let Some((period, length)) = month_in(rest, year) {
                return Some((period, length.checked_add(2)?));
            }
            Period::year(year)?
        }
    };
    Some((period, 2))
}

/// `3. August`, the last one that has been.
fn day_without_year(words: &[&str], today: NaiveDate) -> Option<Time> {
    let [day, name, rest @ ..] = words else {
        return None;
    };
    let day: u32 = day.trim_end_matches('.').parse().ok()?;
    let month = u32::try_from(wording::month(name)?).ok()?;
    if let Some((year, length)) = year_of(rest, today) {
        return Some(Time {
            period: Period::day(NaiveDate::from_ymd_opt(year, month, day)?).until(today)?,
            is_relative: true,
            is_year_open: false,
            length: length.checked_add(2)?,
        });
    }
    if rest.first().is_some_and(|word| has_digit(word)) {
        return None;
    }
    let years = [today.year(), today.year().checked_sub(1)?];
    let mut days = years
        .into_iter()
        .filter_map(|year| NaiveDate::from_ymd_opt(year, month, day));
    let day = days.find(|day| *day <= today)?;
    Some(Time {
        period: Period::day(day),
        is_relative: true,
        is_year_open: true,
        length: 2,
    })
}

/// `März 2026`, `Mitte März`, `im Mai letzten Jahres`; without a year the last
/// one that has begun.
fn month(words: &[&str], today: NaiveDate) -> Option<Time> {
    let (part, skipped) = part(words);
    let words = words.get(skipped..)?;
    let month = wording::month(words.first()?)?;
    let rest = words.get(1..)?;
    let length = skipped.checked_add(1)?;
    if let Some(year) = rest.first().and_then(|word| year_number(word)) {
        return Some(Time {
            period: part_of_month(year, month, part)?,
            is_relative: false,
            is_year_open: false,
            length: length.checked_add(1)?,
        });
    }
    if let Some((year, more)) = year_of(rest, today) {
        return Some(Time {
            period: part_of_month(year, month, part)?.until(today)?,
            is_relative: true,
            is_year_open: false,
            length: length.checked_add(more)?,
        });
    }
    if rest.first().is_some_and(|word| has_digit(word)) {
        return None;
    }
    let years = [today.year(), today.year().checked_sub(1)?];
    let period = years
        .into_iter()
        .filter_map(|year| part_of_month(year, month, part))
        .find_map(|period| period.until(today))?;
    Some(Time {
        period,
        is_relative: true,
        is_year_open: true,
        length,
    })
}

/// `im Januar` or `Ende Januar` in a known year.
fn month_in(words: &[&str], year: i32) -> Option<(Period, usize)> {
    let start = usize::from(words.first() == Some(&"im"));
    let (part, skipped) = part(words.get(start..)?);
    let index = start.checked_add(skipped)?;
    let month = wording::month(words.get(index)?)?;
    let period = part_of_month(year, month, part)?;
    Some((period, index.checked_add(1)?))
}

/// `letzten Jahres`, `dieses Jahres`
fn year_of(words: &[&str], today: NaiveDate) -> Option<(i32, usize)> {
    let [which, "jahres", ..] = words else {
        return None;
    };
    if LAST.contains(which) {
        return Some((today.year().checked_sub(1)?, 2));
    }
    THIS.contains(which).then_some((today.year(), 2))
}

fn part(words: &[&str]) -> (Part, usize) {
    match words.first() {
        Some(&"anfang") => (Part::Beginning, 1),
        Some(&"mitte") => (Part::Middle, 1),
        Some(&"ende") => (Part::End, 1),
        _ => (Part::Whole, 0),
    }
}

fn part_of_month(year: i32, month: usize, part: Part) -> Option<Period> {
    let month = u32::try_from(month).ok()?;
    let day = |day| NaiveDate::from_ymd_opt(year, month, day);
    let last = dates::month_end(day(1)?).ok()?;
    match part {
        Part::Whole => Period::new(day(1)?, last),
        Part::Beginning => Period::new(day(1)?, day(10)?),
        Part::Middle => Period::new(day(10)?, day(20)?),
        Part::End => Period::new(day(20)?, last),
    }
}

fn year_number(word: &str) -> Option<i32> {
    let is_year = word.len() == 4 && word.chars().all(|c| c.is_ascii_digit());
    let year = word.parse().ok().filter(|_| is_year)?;
    (1900..=2100).contains(&year).then_some(year)
}

fn has_digit(word: &str) -> bool {
    word.contains(|c: char| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Option<(String, bool)> {
        // A Friday.
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        in_answer(text, today).map(|time| (time.period.stored(), time.is_relative))
    }

    #[test]
    fn times_are_read_relative_to_today() {
        for (text, period) in [
            ("gestern", "2026-12-24"),
            ("Heute.", "2026-12-25"),
            ("vor drei Tagen", "2026-12-22"),
            ("letzte Woche", "2026-12-14/2026-12-20"),
            ("diese Woche", "2026-12-21/2026-12-25"),
            ("Im letzten Monat.", "2026-11-01/2026-11-30"),
            ("letztes Jahr", "2025-01-01/2025-12-31"),
            ("letztes Jahr im März", "2025-03-01/2025-03-31"),
            ("Mitte März letzten Jahres", "2025-03-10/2025-03-20"),
            ("vor 2 Jahren im Januar", "2024-01-01/2024-01-31"),
            ("vor zwei Jahren", "2024-06-25/2025-06-25"),
            ("seit einem Jahr", "2025-06-25/2026-06-25"),
            ("vor zwei Wochen", "2026-12-07/2026-12-15"),
            ("vor einem Monat", "2026-11-10/2026-12-10"),
            ("Er ist im August gestorben.", "2026-08-01/2026-08-31"),
            ("im Dezember", "2026-12-01/2026-12-25"),
            ("am 3. August", "2026-08-03"),
            ("am 28. Dezember", "2025-12-28"),
            ("ab nächsten Monat", "2027-01-01/2027-01-31"),
            ("nächstes Jahr", "2027-01-01/2027-12-31"),
            ("nächstes Jahr im März", "2027-03-01/2027-03-31"),
        ] {
            assert_eq!(read(text), Some((period.to_owned(), true)), "{text}");
        }
        for (text, period) in [
            ("Am 1. Mai 2020.", "2020-05-01"),
            ("Mai 2020", "2020-05-01/2020-05-31"),
            ("seit Ende Februar 2024", "2024-02-20/2024-02-29"),
            ("Das war 2019.", "2019-01-01/2019-12-31"),
        ] {
            assert_eq!(read(text), Some((period.to_owned(), false)), "{text}");
        }
    }

    #[test]
    fn what_is_not_clear_is_not_read() {
        for text in [
            "vor Kurzem",
            "nächste Woche",
            "etwa im März",
            "nach dem 1. Mai 2020",
            "im März oder April",
            "im März 26",
            "vor ein paar Jahren",
            "1. Mai 20",
            "31. Februar",
            "vor zwei oder drei Jahren",
            "am 1. Mai 2020 oder 2021",
            "Anfang des Jahres 2020",
            "",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn months_and_ends_are_tried() {
        let samples = |text| {
            let days = Period::parse(text).unwrap().samples();
            days.iter().map(NaiveDate::to_string).collect::<Vec<_>>()
        };
        assert_eq!(samples("2026-03-01/2026-03-10").len(), 10);
        assert_eq!(
            samples("2026-01-20/2026-02-15"),
            ["2026-01-20", "2026-01-31", "2026-02-01", "2026-02-15"]
        );
    }
}
