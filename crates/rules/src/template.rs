//! Answer templates with placeholders in braces.

/// A piece of an answer template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Text to copy.
    Text(String),
    /// The name of an input or rule whose value is inserted.
    Placeholder(String),
}

/// Splits a template at its placeholders.
pub(crate) fn parse(template: &str) -> Result<Vec<Segment>, String> {
    let mut segments = Vec::new();
    let mut rest = template.trim();
    while let Some((text, after)) = rest.split_once('{') {
        let (name, remaining) = after
            .split_once('}')
            .ok_or_else(|| "a placeholder is not closed".to_owned())?;
        if text.contains('}') {
            return Err("`}` without `{`".to_owned());
        }
        if !text.is_empty() {
            segments.push(Segment::Text(text.to_owned()));
        }
        segments.push(Segment::Placeholder(name.trim().to_owned()));
        rest = remaining;
    }
    if rest.contains('}') {
        return Err("`}` without `{`".to_owned());
    }
    if !rest.is_empty() {
        segments.push(Segment::Text(rest.to_owned()));
    }
    Ok(segments)
}

#[cfg(test)]
mod tests {
    use super::{Segment, parse};

    #[test]
    fn placeholders_are_separated_from_text() {
        assert_eq!(
            parse("Für {jahr} gilt { betrag }."),
            Ok(vec![
                Segment::Text("Für ".to_owned()),
                Segment::Placeholder("jahr".to_owned()),
                Segment::Text(" gilt ".to_owned()),
                Segment::Placeholder("betrag".to_owned()),
                Segment::Text(".".to_owned()),
            ])
        );
        assert!(parse("{offen").is_err());
        assert!(parse("zu}").is_err());
    }
}
