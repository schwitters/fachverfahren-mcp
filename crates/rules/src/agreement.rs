//! Compares the outcomes for several days that can be meant.

use fachverfahren_expr::Value;

use crate::evaluate::Outcome;
use crate::explain::{AnswerPart, Computed, Explained};

impl Outcome {
    /// What holds in both cases, or `None` if they differ in something the
    /// person is told as the result.
    #[must_use]
    pub fn agree(self, other: &Self) -> Option<Self> {
        match (self, other) {
            (Self::Computed(one), Self::Computed(other)) => one.agree(other).map(Self::Computed),
            (one, other) => (one == *other).then_some(one),
        }
    }
}

impl Computed {
    fn agree(mut self, other: &Self) -> Option<Self> {
        if self.result != other.result
            || self.answer != other.answer
            || self.assumptions != other.assumptions
        {
            return None;
        }
        // The rest explains the result or goes beyond it.
        self.derived.retain(|one| other.derived.contains(one));
        self.reasoning.retain(|one| other.reasoning.contains(one));
        self.deadlines.retain(|one| other.deadlines.contains(one));
        let steps = std::mem::take(&mut self.explanation).into_iter();
        self.explanation = steps
            .filter_map(|step| {
                let mut others = other.explanation.iter();
                others.find_map(|other| step.agree(other))
            })
            .collect();
        Some(self)
    }
}

impl Explained {
    fn agree(&self, other: &Self) -> Option<Self> {
        let is_same = self.element == other.element
            && self.legal_ref == other.legal_ref
            && self.text.len() == other.text.len();
        let parts = self.text.iter().zip(&other.text);
        let text: Option<Vec<AnswerPart>> = parts.map(|(one, other)| one.agree(other)).collect();
        text.filter(|_| is_same).map(|text| Self {
            element: self.element.clone(),
            legal_ref: self.legal_ref.clone(),
            text,
        })
    }
}

impl AnswerPart {
    fn agree(&self, other: &Self) -> Option<Self> {
        if self == other {
            return Some(self.clone());
        }
        let days = |part: &Self| match part {
            Self::Value(Value::Date(day)) => Some((*day, *day)),
            Self::Days(first, last) => Some((*first, *last)),
            Self::Value(_) | Self::Text(_) => None,
        };
        let ((first, last), (from, to)) = (days(self)?, days(other)?);
        Some(Self::Days(first.min(from), last.max(to)))
    }
}
