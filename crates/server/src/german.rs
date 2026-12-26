//! German rendering of values for answers to citizens.

use chrono::{Datelike, NaiveDate};
use fachverfahren_expr::{BaseUnit, Unit, Value, dates, times};
use rust_decimal::{Decimal, RoundingStrategy};

use crate::period::Period;

const MONTH_NAMES: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];

/// Digits after the comma for amounts in euro.
const CENT_PLACES: u32 = 2;
/// Digits after the comma for all other numbers.
const MAX_PLACES: u32 = 6;

/// Renders a value, e.g. `1.800 Euro`, `rund 33,33 Euro`, or `1. April 2026`.
pub(crate) fn value(value: &Value) -> String {
    match value {
        Value::Bool(true) => "ja".to_owned(),
        Value::Bool(false) => "nein".to_owned(),
        Value::Text(text) => text.clone(),
        Value::Date(day) => date(*day),
        // Two digits, so that nobody takes `08:00 Uhr` for the evening.
        Value::Time(time) => format!("{} Uhr", times::written(*time)),
        Value::Quantity(number, unit) => quantity(*number, unit),
        Value::Months(year) => format!("die Monate des Jahres {year}"),
    }
}

/// Renders an input for people, or `None` if its wording says more.
pub(crate) fn readable(value: &Value) -> Option<String> {
    match value {
        Value::Text(_) => None,
        Value::Quantity(_, unit) if unit.is_none() => Some(bare_value(value)),
        Value::Bool(_)
        | Value::Date(_)
        | Value::Time(_)
        | Value::Quantity(..)
        | Value::Months(_) => Some(self::value(value)),
    }
}

/// Renders a value for a template that names the unit itself, e.g. `1.800`.
pub(crate) fn bare_value(value: &Value) -> String {
    let Value::Quantity(number, unit) = value else {
        return self::value(value);
    };
    if unit.is_none() {
        // Numbers without unit can be years, which are never grouped.
        return number.normalize().to_string().replace('.', ",");
    }
    let (about, digits) = digits(*number, unit);
    format!("{about}{digits}")
}

/// Renders a day that recurs every year, e.g. `31. März`.
pub(crate) fn annual_day(month: u32, day: u32) -> String {
    let index = month
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok());
    let name = index
        .and_then(|index| MONTH_NAMES.get(index))
        .unwrap_or(&"");
    format!("{day}. {name}")
}

/// A stored input as people write it.
pub(crate) fn plain(value: &serde_json::Value) -> String {
    let time = value.as_str().and_then(times::parse);
    if let Some(time) = time {
        return self::value(&Value::Time(time));
    }
    match value.as_str() {
        Some(text) => match (dates::parse_iso(text), Period::parse(text)) {
            (Some(day), _) => date(day),
            (None, Some(days)) => period(days),
            (None, None) => text.to_owned(),
        },
        None => value.to_string(),
    }
}

/// `März 2026`, `10. bis 20. März 2026`, or both days in full.
fn period(Period { first, last }: Period) -> String {
    let ends = (dates::month_start(first), dates::month_end(first));
    let is_same_year = first.year() == last.year();
    let is_same_month = is_same_year && first.month() == last.month();
    if is_same_month && ends == (Ok(first), Ok(last)) {
        let named = date(first);
        return named.trim_start_matches("1. ").to_owned();
    }
    if is_same_year && (first.ordinal(), last.month(), last.day()) == (1, 12, 31) {
        return first.year().to_string();
    }
    if is_same_month {
        return format!("{}. bis {}", first.day(), date(last));
    }
    format!("{} bis {}", date(first), date(last))
}

/// Renders a date, e.g. `1. April 2026`.
pub(crate) fn date(day: NaiveDate) -> String {
    let month = usize::try_from(day.month0())
        .ok()
        .and_then(|index| MONTH_NAMES.get(index));
    match month {
        Some(month) => format!("{}. {month} {}", day.day(), day.year()),
        None => day.to_string(),
    }
}

/// The rounded number, and a word that says whether rounding changed it.
fn digits(number: Decimal, unit: &Unit) -> (&'static str, String) {
    let is_euro = unit.factors().any(|factor| factor == (BaseUnit::Euro, 1));
    let places = if is_euro { CENT_PLACES } else { MAX_PLACES };
    let rounded = number.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
    let about = if rounded == number { "" } else { "rund " };
    (about, decimal(rounded, is_euro))
}

fn quantity(number: Decimal, unit: &Unit) -> String {
    let (about, digits) = digits(number, unit);
    let unit = unit_name(unit, number.abs() == Decimal::ONE);
    if unit.is_empty() {
        format!("{about}{digits}")
    } else {
        format!("{about}{digits} {unit}")
    }
}

/// Renders digits with decimal comma and dots between thousands.
fn decimal(number: Decimal, with_cents: bool) -> String {
    let normalized = number.normalize();
    let text = if with_cents && normalized.scale() > 0 {
        format!("{normalized:.2}")
    } else {
        normalized.to_string()
    };
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(unsigned) => ("-", unsigned),
        None => ("", text.as_str()),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let whole = group_thousands(whole);
    if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole},{fraction}")
    }
}

fn group_thousands(digits: &str) -> String {
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        let remaining = digits.len().abs_diff(index);
        if index > 0 && remaining.is_multiple_of(3) {
            grouped.push('.');
        }
        grouped.push(digit);
    }
    grouped
}

fn unit_name(unit: &Unit, singular: bool) -> String {
    let mut numerator = Vec::new();
    let mut denominator = Vec::new();
    for (base, exponent) in unit.factors() {
        let is_numerator = exponent > 0;
        let Some(name) = power_name(base, exponent.unsigned_abs(), singular || !is_numerator)
        else {
            return unit.to_string();
        };
        if is_numerator {
            numerator.push(name);
        } else {
            denominator.push(name);
        }
    }
    let mut name = numerator.join(" mal ");
    for per in denominator {
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str("je ");
        name.push_str(per);
    }
    name
}

/// Whether a person means this unit: `m²`, `qm`, `Quadratmeter`, `€`.
pub(crate) fn is_name_of(name: &str, unit: &Unit) -> bool {
    let name = name.trim_end_matches(['.', ',', '!']).to_lowercase();
    let mut factors = unit.factors();
    let (Some((base, exponent)), None) = (factors.next(), factors.next()) else {
        return false;
    };
    exponent > 0 && is_base_name(&name, base, exponent)
}

/// Whether a person means this rate: `Euro pro Quadratmeter`, `€/m²`, or just
/// `Euro`, as the question names the rest.
pub(crate) fn is_rate_name(text: &str, unit: &Unit) -> bool {
    let is_counted = |(_, exponent): &(BaseUnit, i8)| *exponent > 0;
    let (counted, per): (Vec<_>, Vec<_>) = unit.factors().partition(is_counted);
    let ([(base, exponent)], [(per, per_exponent)]) = (counted.as_slice(), per.as_slice()) else {
        return false;
    };
    let text = text.trim_end_matches(['.', ',', '!']).to_lowercase();
    let parts = [" pro ", " je ", " per ", "/"]
        .iter()
        .find_map(|between| text.split_once(between));
    let (amount, rest) = parts.unwrap_or((&text, ""));
    let fits = rest.is_empty() && parts.is_none()
        || is_base_name(rest.trim(), *per, per_exponent.saturating_neg());
    fits && is_base_name(amount.trim(), *base, *exponent)
}

fn is_base_name(name: &str, base: BaseUnit, exponent: i8) -> bool {
    let symbols: &[&str] = match (base, exponent) {
        (BaseUnit::Euro, 1) => &["€", "eur"],
        (BaseUnit::Metre, 1) => &["m"],
        (BaseUnit::Metre, 2) => &["m²", "m2", "qm"],
        (BaseUnit::Metre, 3) => &["m³", "m3", "cbm"],
        (BaseUnit::Hour, 1) => &["h", "std"],
        _ => &[],
    };
    let is_full = [true, false].iter().any(|singular| {
        let full = power_name(base, exponent.unsigned_abs(), *singular);
        full.is_some_and(|full| full.to_lowercase() == name)
    });
    is_full || symbols.contains(&name)
}

fn power_name(base: BaseUnit, exponent: u8, singular: bool) -> Option<&'static str> {
    let (one, many) = match (base, exponent) {
        (BaseUnit::Euro, 1) => ("Euro", "Euro"),
        (BaseUnit::Piece, 1) => ("Stück", "Stück"),
        (BaseUnit::Metre, 1) => ("Meter", "Meter"),
        (BaseUnit::Metre, 2) => ("Quadratmeter", "Quadratmeter"),
        (BaseUnit::Metre, 3) => ("Kubikmeter", "Kubikmeter"),
        (BaseUnit::Hour, 1) => ("Stunde", "Stunden"),
        (BaseUnit::Day, 1) => ("Tag", "Tage"),
        (BaseUnit::Month, 1) => ("Monat", "Monate"),
        (BaseUnit::Year, 1) => ("Jahr", "Jahre"),
        _ => return None,
    };
    Some(if singular { one } else { many })
}

#[cfg(test)]
mod tests {
    use fachverfahren_expr::Expression;

    fn rendered(text: &str) -> String {
        super::value(&Expression::parse(text).unwrap().evaluate().unwrap())
    }

    #[test]
    fn values_read_like_german_text() {
        for (text, expected) in [
            ("300 EUR", "300 Euro"),
            ("1800 EUR", "1.800 Euro"),
            ("1234567.5", "1.234.567,5"),
            ("97.5 EUR", "97,50 Euro"),
            ("100 EUR / 3", "rund 33,33 Euro"),
            ("-1234 EUR", "-1.234 Euro"),
            ("2 / 3", "rund 0,666667"),
            ("0.000", "0"),
            ("120 EUR/year", "120 Euro je Jahr"),
            ("2.5 EUR/m2/day", "2,50 Euro je Quadratmeter je Tag"),
            ("1 day", "1 Tag"),
            ("30 day", "30 Tage"),
            ("2 month", "2 Monate"),
            ("2026-04-01", "1. April 2026"),
            ("1 < 2", "ja"),
        ] {
            assert_eq!(rendered(text), expected, "{text}");
        }
    }
}
