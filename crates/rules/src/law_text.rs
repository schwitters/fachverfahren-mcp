//! The wording of the law behind a ruleset, addressed by references such as
//! `§ 5 Abs. 2 Satz 3, § 6 Nr. 1`. Texts without paragraphs have sections such
//! as `Nr. 5.1` or `„Name“`.
//!
//! The text is a Markdown file in which every line is one block: a heading
//! `## § 5 Title`, `## Nr. 5.1 Title`, or `## „Name“ Title`, a paragraph `(2) …`, an item `1. …`, or an indented line
//! that continues an item.

use crate::error::Problems;

/// The place of the file name in the ruleset, for messages.
const LOCATION: &str = "ruleset.text_file";

/// The text of a law.
#[derive(Debug, Clone, Default)]
pub struct LawText {
    /// The sections in the order of the law.
    pub sections: Vec<Section>,
}

/// A section, `§`, or whatever takes its place.
#[derive(Debug, Clone)]
pub struct Section {
    /// The reference, e.g. `§ 5`.
    pub legal_ref: String,
    /// The heading.
    pub title: String,
    paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone)]
struct Paragraph {
    /// `None` if the section is not divided into paragraphs.
    number: Option<String>,
    text: String,
    items: Vec<Item>,
}

#[derive(Debug, Clone)]
struct Item {
    number: String,
    text: String,
}

/// The wording at one place of the law.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    /// The place, e.g. `§ 5 Abs. 2`. Sentences are not told apart.
    pub legal_ref: String,
    /// The heading of the section.
    pub title: String,
    /// The unchanged wording.
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Reference {
    /// As in [`Section::legal_ref`].
    section: String,
    /// A number, or one with a letter such as `1a`.
    paragraph: Option<String>,
    item: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Section,
    /// A section that has a number instead of `§`.
    Numbered,
    Paragraph,
    Item,
    Sentence,
}

impl LawText {
    pub(crate) fn parse(text: &str, problems: &mut Problems) -> Self {
        let mut law = Self::default();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if let Err(message) = law.add_line(line) {
                let number = index.saturating_add(1);
                problems.add(LOCATION, format!("line {number}: {message}"));
            }
        }
        if law.sections.is_empty() {
            problems.add(LOCATION, "contains no heading such as `## § 1 Title`");
        }
        law
    }

    fn add_line(&mut self, line: &str) -> Result<(), String> {
        if let Some(heading) = line.strip_prefix("## ") {
            let (legal_ref, title) = split_heading(heading).ok_or(
                "a heading must look like `## § 1 Title`, `## Nr. 1 Title`, or `## „Name“ Title`",
            )?;
            if self.section(legal_ref).is_some() {
                return Err(format!("{legal_ref} occurs twice"));
            }
            self.sections.push(Section {
                legal_ref: legal_ref.to_owned(),
                title: title.trim().to_owned(),
                paragraphs: Vec::new(),
            });
            return Ok(());
        }
        // Title and preamble precede the first section.
        match self.sections.last_mut() {
            Some(section) => section.add_line(line),
            None => Ok(()),
        }
    }

    fn section(&self, legal_ref: &str) -> Option<&Section> {
        let same = |section: &&Section| section.legal_ref.eq_ignore_ascii_case(legal_ref);
        self.sections.iter().find(same)
    }

    /// The wording at all places a reference names.
    ///
    /// # Errors
    ///
    /// Returns a message if the reference is malformed or names a place that
    /// does not exist.
    pub fn passages(&self, legal_ref: &str) -> Result<Vec<Passage>, String> {
        let mut passages: Vec<Passage> = Vec::new();
        for reference in parse_references(legal_ref)? {
            let passage = self
                .section(&reference.section)
                .and_then(|section| section.passage(&reference))
                .ok_or_else(|| format!("{} does not exist in the text", reference.display()))?;
            // `Abs. 1 Satz 1, Abs. 1 Satz 3` is the same paragraph twice.
            if !passages.contains(&passage) {
                passages.push(passage);
            }
        }
        Ok(passages)
    }
}

impl Section {
    fn add_line(&mut self, line: &str) -> Result<(), String> {
        let text = line.trim().to_owned();
        if line.starts_with(' ') {
            let item = self
                .paragraphs
                .last_mut()
                .and_then(|one| one.items.last_mut());
            let item = item.ok_or("an indented line must follow an item")?;
            item.text.push('\n');
            item.text.push_str(&text);
            return Ok(());
        }
        if let Some(number) = paragraph_number(&text) {
            if self
                .paragraphs
                .iter()
                .any(|one| one.number.as_ref() == Some(&number))
            {
                return Err(format!("paragraph ({number}) occurs twice"));
            }
            self.paragraphs.push(Paragraph {
                number: Some(number),
                text,
                items: Vec::new(),
            });
            return Ok(());
        }
        if let Some(number) = item_number(&text) {
            let paragraph = self
                .paragraphs
                .last_mut()
                .ok_or("an item must follow a paragraph")?;
            if paragraph.items.iter().any(|one| one.number == number) {
                return Err(format!("item {number}. occurs twice"));
            }
            paragraph.items.push(Item { number, text });
            return Ok(());
        }
        if !self.paragraphs.is_empty() {
            return Err("expected `(2) …`, `1. …`, or an indented line".to_owned());
        }
        self.paragraphs.push(Paragraph {
            number: None,
            text,
            items: Vec::new(),
        });
        Ok(())
    }

    /// The wording of the whole section.
    #[must_use]
    pub fn text(&self) -> String {
        let texts: Vec<String> = self
            .paragraphs
            .iter()
            .map(|one| one.wording(None))
            .collect();
        texts.join("\n")
    }

    fn passage(&self, reference: &Reference) -> Option<Passage> {
        let paragraph = match &reference.paragraph {
            Some(number) => Some(self.paragraph(Some(number))?),
            None if reference.item.is_some() => Some(self.paragraph(None)?),
            None => None,
        };
        let text = match (paragraph, &reference.item) {
            (Some(paragraph), Some(number)) => {
                let item = paragraph.items.iter().find(|item| item.number == *number)?;
                paragraph.wording(Some(item))
            }
            (Some(paragraph), None) => paragraph.wording(None),
            (None, _) => self.text(),
        };
        Some(Passage {
            legal_ref: reference.display(),
            title: self.title.clone(),
            text,
        })
    }

    fn paragraph(&self, number: Option<&String>) -> Option<&Paragraph> {
        self.paragraphs
            .iter()
            .find(|one| one.number.as_ref() == number)
    }
}

impl Paragraph {
    /// The introduction with one item, or with all of them.
    fn wording(&self, only: Option<&Item>) -> String {
        let mut text = self.text.clone();
        for item in &self.items {
            if only.is_none_or(|only| only.number == item.number) {
                text.push('\n');
                text.push_str(&item.text);
            }
        }
        text
    }
}

impl Reference {
    fn display(&self) -> String {
        let mut text = self.section.clone();
        if let Some(number) = &self.paragraph {
            text.push_str(&format!(" Abs. {number}"));
        }
        if let Some(number) = &self.item {
            text.push_str(&format!(" Nr. {number}"));
        }
        text
    }
}

/// Splits a heading into the reference and the title.
fn split_heading(heading: &str) -> Option<(&str, &str)> {
    let title = if heading.starts_with('„') {
        heading.split_once('“')?.1
    } else {
        let rest = heading.strip_prefix("§ ");
        let rest = rest.or_else(|| heading.strip_prefix("Nr. "))?;
        let (label, title) = rest.split_once(' ')?;
        label
            .starts_with(|c: char| c.is_ascii_digit())
            .then_some(title)?
    };
    let legal_ref = heading.strip_suffix(title)?.trim_end();
    Some((legal_ref, title))
}

/// The words of a reference; a name in quotation marks is one word.
fn tokens(text: &str) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut add_plain = |plain: &str, name: Option<&str>| {
        let spaced = plain.replace('§', " § ").replace(',', " , ");
        found.extend(spaced.split_whitespace().map(str::to_owned));
        found.extend(name.map(|name| format!("„{name}“")));
    };
    let mut rest = text;
    while let Some((plain, quoted)) = rest.split_once('„') {
        let (name, after) = quoted.split_once('“')?;
        add_plain(plain, Some(name));
        rest = after;
    }
    add_plain(rest, None);
    Some(found)
}

/// Reads `1`, or `1a` as amendments insert it.
fn label(text: &str) -> Option<String> {
    let number = text.strip_suffix(|c: char| c.is_ascii_lowercase());
    number.unwrap_or(text).parse::<u32>().ok()?;
    Some(text.to_owned())
}

fn paragraph_number(text: &str) -> Option<String> {
    let (number, _) = text.strip_prefix('(')?.split_once(") ")?;
    label(number)
}

fn item_number(text: &str) -> Option<String> {
    let (number, _) = text.split_once(". ")?;
    label(number)
}

/// The section a token names, or `None` if it does not stand for one.
fn section_ref(level: Level, token: &str) -> Option<Option<String>> {
    let sign = match level {
        Level::Section => "§",
        Level::Numbered => "Nr.",
        Level::Paragraph | Level::Item | Level::Sentence => return None,
    };
    let is_label = token.starts_with(|c: char| c.is_ascii_digit());
    Some(is_label.then(|| format!("{sign} {token}")))
}

/// Reads `§ 7 Abs. 1, 2, § 8 Abs. 3` as three references.
fn parse_references(text: &str) -> Result<Vec<Reference>, String> {
    let malformed = || format!("{text:?} is no reference such as `§ 5 Abs. 2 Nr. 1`");
    let mut found: Vec<Reference> = Vec::new();
    let mut current = Reference::default();
    let mut level = None;
    let mut after_comma = false;
    for token in tokens(text).ok_or_else(malformed)? {
        let may_be_section =
            current.section.is_empty() || after_comma && !current.section.starts_with('§');
        match token.to_lowercase().as_str() {
            "," => after_comma = true,
            "§" | "paragraph" => level = Some(Level::Section),
            "abs." | "abs" | "absatz" => level = Some(Level::Paragraph),
            "nr." | "nr" | "nummer" if may_be_section => level = Some(Level::Numbered),
            "nr." | "nr" | "nummer" => level = Some(Level::Item),
            "satz" => level = Some(Level::Sentence),
            _ if token.starts_with('„') => {
                if after_comma {
                    found.push(current);
                }
                after_comma = false;
                level = None;
                current = Reference {
                    section: token,
                    ..Reference::default()
                };
            }
            _ => {
                let level = level.ok_or_else(malformed)?;
                if after_comma && level != Level::Sentence {
                    found.push(current.clone());
                }
                after_comma = false;
                if let Some(section) = section_ref(level, &token) {
                    current = Reference {
                        section: section.ok_or_else(malformed)?,
                        ..Reference::default()
                    };
                    continue;
                }
                let number = label(&token).ok_or_else(malformed)?;
                match level {
                    Level::Paragraph => {
                        current.paragraph = Some(number);
                        current.item = None;
                    }
                    Level::Item => current.item = Some(number),
                    // Finding sentences in German text is not reliable, so
                    // the whole paragraph is given instead.
                    Level::Section | Level::Numbered | Level::Sentence => {}
                }
            }
        }
    }
    found.push(current);
    if found.iter().any(|one| one.section.is_empty()) {
        return Err(malformed());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# Law\n\nPreamble\n\n## § 1 Scope\n\n(1) First.\n\n(2) Refused, if\n\n\
        1. one,\n\n2. two:\n\n   a. more.\n\n2a. new,\n\n(3) Third.\n\n(3a) Inserted.\n\n## § 2a Plain\n\nFor\n\n1. x.\n";

    fn law(text: &str) -> (LawText, String) {
        let mut problems = Problems::default();
        let law = LawText::parse(text, &mut problems);
        let messages: Vec<String> = problems
            .into_vec()
            .iter()
            .map(ToString::to_string)
            .collect();
        (law, messages.join("\n"))
    }

    fn found(legal_ref: &str) -> Vec<(String, String)> {
        let (law, problems) = law(TEXT);
        assert_eq!(problems, "");
        let passages = law.passages(legal_ref).unwrap_or_default();
        passages
            .into_iter()
            .map(|one| (one.legal_ref, one.text))
            .collect()
    }

    #[test]
    fn numbers_may_have_a_letter() {
        let (law, _) = law(TEXT);
        let text = |legal_ref: &str| law.passages(legal_ref).map(|found| found[0].text.clone());
        assert_eq!(text("§ 1 Abs. 3a").unwrap(), "(3a) Inserted.");
        assert!(text("§ 1 Abs. 2 Nr. 2a").unwrap().ends_with("2a. new,"));
        assert!(text("§ 1 Abs. 1a").is_err());
        assert!(text("§ 1 Abs. a").is_err());
    }

    #[test]
    fn references_give_the_wording() {
        let one = |legal_ref: &str, text: &str| (legal_ref.to_owned(), text.to_owned());
        assert_eq!(
            found("§ 1 Abs. 2 Nr. 2"),
            [one(
                "§ 1 Abs. 2 Nr. 2",
                "(2) Refused, if\n2. two:\na. more."
            )]
        );
        assert_eq!(
            found("§ 1 Abs. 1, 3, § 2a Nr. 1"),
            [
                one("§ 1 Abs. 1", "(1) First."),
                one("§ 1 Abs. 3", "(3) Third."),
                one("§ 2a Nr. 1", "For\n1. x.")
            ]
        );
        assert_eq!(
            found("§1 Abs 1 Satz 1, Satz 2"),
            [one("§ 1 Abs. 1", "(1) First.")]
        );
        assert_eq!(
            found("Paragraph 1 Absatz 1"),
            [one("§ 1 Abs. 1", "(1) First.")]
        );
        assert_eq!(found("§ 2a"), [one("§ 2a", "For\n1. x.")]);
    }

    #[test]
    fn sections_can_have_numbers_or_names() {
        let (law, problems) = law(
            "## Nr. 5 Ends\nFive.\n## Nr. 5.1 Terms\n(1) One.\n(2) Two:\n1. x.\n## „Song, solo“ Prices\nTen.\n",
        );
        assert_eq!(problems, "");
        let found = |legal_ref: &str| -> Vec<String> {
            let passages = law.passages(legal_ref).unwrap();
            let line = |one: Passage| format!("{} {}: {}", one.legal_ref, one.title, one.text);
            passages.into_iter().map(line).collect()
        };
        assert_eq!(
            found("Nr. 5, Nr. 5.1 Abs. 2 Nr. 1"),
            [
                "Nr. 5 Ends: Five.",
                "Nr. 5.1 Abs. 2 Nr. 1 Terms: (2) Two:\n1. x."
            ]
        );
        assert_eq!(
            found("„Song, solo“, Nr. 5"),
            ["„Song, solo“ Prices: Ten.", "Nr. 5 Ends: Five."]
        );
        for legal_ref in ["„Song“", "„Song, solo", "Nr. 6", "§ 5", "Nr."] {
            assert!(law.passages(legal_ref).is_err(), "{legal_ref}");
        }
    }

    #[test]
    fn wrong_references_are_refused() {
        let (law, _) = law(TEXT);
        for legal_ref in [
            "",
            "Scope",
            "§",
            "§ x",
            "§ 9",
            "§ 1 Abs. 4",
            "§ 1 Abs. 2 Nr. 3",
            "§ 1 Nr. 1",
            "1",
        ] {
            assert!(law.passages(legal_ref).is_err(), "{legal_ref}");
        }
    }

    #[test]
    fn malformed_texts_name_the_line() {
        for (text, message) in [
            ("# Law\n", "contains no heading"),
            ("## Scope\n", "line 1: a heading"),
            ("## § 1 A\nx\n## § 1 B\nx\n", "line 3: § 1 occurs twice"),
            ("## § 1 A\n(1) a\n(1) b\n", "line 3: paragraph (1)"),
            ("## § 1 A\n(1) a\nstray\n", "line 3: expected"),
            ("## § 1 A\n1. a\n", "line 2: an item"),
            ("## § 1 A\n(1) a\n  b\n", "line 3: an indented"),
        ] {
            let (_, problems) = law(text);
            assert!(problems.contains(message), "{text:?}: {problems}");
        }
    }
}
