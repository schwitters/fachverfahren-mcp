//! Reads times of day such as `19:30 Uhr` or `8 Uhr abends`.
//!
//! Like all German answers they are read only if they leave no doubt:
//! `bis 20 Uhr` or `zwischen 19 und 21 Uhr` is no point in time.

use chrono::NaiveTime;

use crate::wording;

const HOURS_PER_HALF: u32 = 12;

/// Words before a time that make it a limit or an estimate.
const DOUBTS: [&str; 16] = [
    "ab",
    "bis",
    "vor",
    "nach",
    "von",
    "zwischen",
    "gegen",
    "seit",
    "ca",
    "circa",
    "zirka",
    "etwa",
    "ungefähr",
    "spätestens",
    "frühestens",
    "kurz",
];

/// How far before a time such a word counts: `bis abends um 8 Uhr`.
const DOUBT_DISTANCE: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DayPart {
    Morning,
    Afternoon,
    Night,
}

/// The only time in a text, given as words in lower case, and its position.
pub(crate) fn only(words: &[&str]) -> Option<(usize, NaiveTime)> {
    let mut found = (0..words.len()).filter_map(|index| Some((index, at(words, index)?)));
    let (index, (hour, minute)) = found.next()?;
    let is_doubt = |word: &&str| DOUBTS.contains(word);
    let before = words.get(index.saturating_sub(DOUBT_DISTANCE)..index)?;
    if found.next().is_some() || before.iter().any(is_doubt) {
        return None;
    }
    Some((index, time(hour, minute, day_part(words)?)?))
}

/// The time somebody was asked for; here a bare `um 8` will do.
pub(crate) fn in_answer(text: &str) -> Option<NaiveTime> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word| {
            let word = word.trim_matches(|c: char| !c.is_alphanumeric());
            word.to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let is_doubt = |word: &&str| DOUBTS.contains(word) || ["oder", "nicht"].contains(word);
    if words.iter().any(is_doubt) {
        return None;
    }
    if let Some((_, time)) = only(&words) {
        return Some(time);
    }
    if words.iter().any(|word| word.contains("uhr")) {
        return None;
    }
    let mut numbers = words.iter().filter_map(|word| wording::number_word(word));
    let hour = numbers.next()?;
    let is_half = words.contains(&"halb") || words.contains(&"viertel");
    if numbers.next().is_some() || is_half {
        return None;
    }
    time(hour, 0, day_part(&words)?)
}

/// Hour and minute of the time that starts here.
fn at(words: &[&str], index: usize) -> Option<(u32, u32)> {
    let word = *words.get(index)?;
    let next = |distance: usize| words.get(index.saturating_add(distance)).copied();
    if let Some(time) = word.split_once(':').and_then(clock) {
        return Some(time);
    }
    if next(1) != Some("uhr") {
        let hour = word.strip_suffix("uhr")?;
        return hour.parse().ok().map(|hour| (hour, 0));
    }
    if let Some(time) = word.split_once('.').and_then(clock) {
        return Some(time);
    }
    let is_half = index
        .checked_sub(1)
        .and_then(|before| words.get(before))
        .is_some_and(|before| ["halb", "viertel", "dreiviertel"].contains(before));
    let hour = wording::number_word(word).filter(|_| !is_half)?;
    // `19 Uhr 30`
    let minute = next(2).filter(|text| text.len() == 2);
    let minute = minute.and_then(|text| text.parse().ok()).unwrap_or(0);
    Some((hour, minute))
}

fn clock((hour, minute): (&str, &str)) -> Option<(u32, u32)> {
    let minute = Some(minute).filter(|text| text.len() == 2)?;
    Some((hour.parse().ok()?, minute.parse().ok()?))
}

/// `Some(None)` if the text names no part of the day, `None` if several.
fn day_part(words: &[&str]) -> Option<Option<DayPart>> {
    let mut parts = words.iter().filter_map(|word| match *word {
        "morgens" | "früh" | "vormittags" | "vormittag" => Some(DayPart::Morning),
        "abends" | "abend" | "nachmittags" | "nachmittag" => Some(DayPart::Afternoon),
        "nachts" | "nacht" => Some(DayPart::Night),
        _ => None,
    });
    let part = parts.next();
    parts.all(|other| Some(other) == part).then_some(part)
}

fn time(hour: u32, minute: u32, part: Option<DayPart>) -> Option<NaiveTime> {
    let later = || hour.checked_add(HOURS_PER_HALF);
    let hour = match (part, hour) {
        (Some(DayPart::Afternoon), 1..=11) | (Some(DayPart::Night), 9..=11) => later()?,
        (Some(DayPart::Night), 12) | (_, 24) => 0,
        (Some(DayPart::Morning), 12..) => return None,
        _ => hour,
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

#[cfg(test)]
mod tests {
    use fachverfahren_expr::times;

    use super::*;

    fn read(text: &str) -> Option<String> {
        in_answer(text).map(times::written)
    }

    #[test]
    fn clear_times_are_read() {
        for (text, wanted) in [
            ("19 Uhr", "19:00"),
            ("Um 19:30 Uhr.", "19:30"),
            ("19.30 Uhr", "19:30"),
            ("19 Uhr 30", "19:30"),
            ("7:05", "07:05"),
            ("8 Uhr abends", "20:00"),
            ("abends um acht", "20:00"),
            ("morgens um 6 Uhr", "06:00"),
            ("11 Uhr nachts", "23:00"),
            ("2 Uhr nachts", "02:00"),
            ("24 Uhr", "00:00"),
            ("21uhr", "21:00"),
            ("um 8", "08:00"),
        ] {
            assert_eq!(read(text).as_deref(), Some(wanted), "{text}");
        }
    }

    #[test]
    fn everything_else_is_asked_again() {
        for text in [
            "bis 20 Uhr",
            "ab 7",
            "zwischen 19 und 21 Uhr",
            "19 oder 20 Uhr",
            "19:00 20:00",
            "25 Uhr",
            "12:75",
            "halb acht",
            "Viertel nach acht",
            "abends",
            "irgendwann",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
