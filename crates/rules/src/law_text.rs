//! The wording of the law behind a ruleset, addressed by references such as
//! `§ 5 Abs. 2 Satz 3, § 6 Nr. 1`.
//!
//! The text is a Markdown file in which every line is one block: a heading
//! `## § 5 Title`, a paragraph `(2) …`, an item `1. …`, or an indented line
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

/// A section, `§`.
#[derive(Debug, Clone)]
pub struct Section {
    /// The reference, e.g. `§ 5`.
    pub legal_ref: String,
    /// The heading.
    pub title: String,
    label: String,
    paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone)]
struct Paragraph {
    /// `None` if the section is not divided into paragraphs.
    number: Option<u32>,
    text: String,
    items: Vec<Item>,
}

#[derive(Debug, Clone)]
struct Item {
    number: u32,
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
    section: String,
    paragraph: Option<u32>,
    item: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Section,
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
            let (label, title) = heading
                .strip_prefix("§ ")
                .and_then(|rest| rest.split_once(' '))
                .ok_or("a heading must look like `## § 1 Title`")?;
            if self.section(label).is_some() {
                return Err(format!("§ {label} occurs twice"));
            }
            self.sections.push(Section {
                legal_ref: format!("§ {label}"),
                title: title.trim().to_owned(),
                label: label.to_owned(),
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

    fn section(&self, label: &str) -> Option<&Section> {
        let same = |section: &&Section| section.label.eq_ignore_ascii_case(label);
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
            if self.paragraphs.iter().any(|one| one.number == Some(number)) {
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
        let paragraph = match reference.paragraph {
            Some(_) => Some(self.paragraph(reference.paragraph)?),
            None if reference.item.is_some() => Some(self.paragraph(None)?),
            None => None,
        };
        let text = match (paragraph, reference.item) {
            (Some(paragraph), Some(number)) => {
                let item = paragraph.items.iter().find(|item| item.number == number)?;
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

    fn paragraph(&self, number: Option<u32>) -> Option<&Paragraph> {
        self.paragraphs.iter().find(|one| one.number == number)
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
        let mut text = format!("§ {}", self.section);
        if let Some(number) = self.paragraph {
            text.push_str(&format!(" Abs. {number}"));
        }
        if let Some(number) = self.item {
            text.push_str(&format!(" Nr. {number}"));
        }
        text
    }
}

fn paragraph_number(text: &str) -> Option<u32> {
    let (number, _) = text.strip_prefix('(')?.split_once(") ")?;
    number.parse().ok()
}

fn item_number(text: &str) -> Option<u32> {
    let (number, _) = text.split_once(". ")?;
    number.parse().ok()
}

/// Reads `§ 7 Abs. 1, 2, § 8 Abs. 3` as three references.
fn parse_references(text: &str) -> Result<Vec<Reference>, String> {
    let malformed = || format!("{text:?} is no reference such as `§ 5 Abs. 2 Nr. 1`");
    let mut found: Vec<Reference> = Vec::new();
    let mut current = Reference::default();
    let mut level = None;
    let mut after_comma = false;
    let spaced = text.replace('§', " § ").replace(',', " , ");
    for token in spaced.split_whitespace() {
        match token.to_lowercase().as_str() {
            "," => after_comma = true,
            "§" | "paragraph" => level = Some(Level::Section),
            "abs." | "abs" | "absatz" => level = Some(Level::Paragraph),
            "nr." | "nr" | "nummer" => level = Some(Level::Item),
            "satz" => level = Some(Level::Sentence),
            _ => {
                let level = level.ok_or_else(malformed)?;
                if after_comma && level != Level::Sentence {
                    found.push(current.clone());
                }
                after_comma = false;
                if level == Level::Section {
                    if !token.starts_with(|c: char| c.is_ascii_digit()) {
                        return Err(malformed());
                    }
                    current = Reference {
                        section: token.to_owned(),
                        ..Reference::default()
                    };
                    continue;
                }
                let number: u32 = token.parse().map_err(|_| malformed())?;
                match level {
                    Level::Paragraph => {
                        current.paragraph = Some(number);
                        current.item = None;
                    }
                    Level::Item => current.item = Some(number),
                    // Finding sentences in German text is not reliable, so
                    // the whole paragraph is given instead.
                    Level::Section | Level::Sentence => {}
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
        1. one,\n\n2. two:\n\n   a. more.\n\n(3) Third.\n\n## § 2a Plain\n\nFor\n\n1. x.\n";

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
