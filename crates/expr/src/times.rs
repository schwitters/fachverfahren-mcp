//! Times of day, to the minute.

use chrono::NaiveTime;

/// Length of a time literal, `HH:MM`.
pub(crate) const TIME_LENGTH: usize = 5;

/// Whether `text` has the shape `HH:MM`, regardless of its value.
pub(crate) fn has_shape(text: &str) -> bool {
    text.len() == TIME_LENGTH
        && text.char_indices().all(|(index, c)| {
            if index == 2 {
                c == ':'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Reads a time written exactly as `HH:MM`, from `00:00` to `23:59`.
#[must_use]
pub fn parse(text: &str) -> Option<NaiveTime> {
    let parsed = NaiveTime::parse_from_str(text, "%H:%M").ok();
    parsed.filter(|_| has_shape(text))
}

/// Writes a time as `HH:MM`.
#[must_use]
pub fn written(time: NaiveTime) -> String {
    time.format("%H:%M").to_string()
}
