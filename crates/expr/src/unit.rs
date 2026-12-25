//! Units of measure and their arithmetic.

use std::collections::BTreeMap;
use std::fmt;

use crate::dates::DateUnit;

/// A unit that is not composed of others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BaseUnit {
    /// Euro.
    Euro,
    /// Pieces.
    Piece,
    /// Metres; areas and volumes are powers of it.
    Metre,
    /// Hours.
    Hour,
    /// Days.
    Day,
    /// Calendar months.
    Month,
    /// Years.
    Year,
}

impl BaseUnit {
    /// The unit's spelling in expressions.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Euro => "EUR",
            Self::Piece => "piece",
            Self::Metre => "m",
            Self::Hour => "h",
            Self::Day => "day",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

/// A product of base units with integer exponents, e.g. `EUR/m2/day`.
///
/// The empty product is the unit of plain numbers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Unit {
    /// Never contains an exponent of zero, so equal units compare equal.
    exponents: BTreeMap<BaseUnit, i8>,
}

impl Unit {
    /// The unit of plain numbers.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// A single base unit.
    #[must_use]
    pub fn base(unit: BaseUnit) -> Self {
        Self::power(unit, 1)
    }

    fn power(unit: BaseUnit, exponent: i8) -> Self {
        Self {
            exponents: BTreeMap::from([(unit, exponent)]),
        }
    }

    /// Reads one unit symbol, such as `EUR` or `m2`.
    #[must_use]
    pub fn from_symbol(symbol: &str) -> Option<Self> {
        let unit = match symbol {
            "EUR" => Self::base(BaseUnit::Euro),
            "piece" => Self::base(BaseUnit::Piece),
            "m" => Self::base(BaseUnit::Metre),
            "m2" => Self::power(BaseUnit::Metre, 2),
            "m3" => Self::power(BaseUnit::Metre, 3),
            "h" => Self::base(BaseUnit::Hour),
            "day" => Self::base(BaseUnit::Day),
            "month" => Self::base(BaseUnit::Month),
            "year" => Self::base(BaseUnit::Year),
            _ => return None,
        };
        Some(unit)
    }

    /// Reads a unit such as `EUR`, `m2`, or `EUR/m2/day`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut symbols = text.split('/').map(str::trim);
        let first = Self::from_symbol(symbols.next()?)?;
        symbols.try_fold(first, |unit, symbol| {
            unit.divide(&Self::from_symbol(symbol)?)
        })
    }

    pub(crate) fn euro_per_year() -> Self {
        Self {
            exponents: BTreeMap::from([(BaseUnit::Euro, 1), (BaseUnit::Year, -1)]),
        }
    }

    /// The step width for dates this unit stands for, if any.
    #[must_use]
    pub fn as_date_unit(&self) -> Option<DateUnit> {
        [
            (BaseUnit::Day, DateUnit::Day),
            (BaseUnit::Month, DateUnit::Month),
            (BaseUnit::Year, DateUnit::Year),
        ]
        .into_iter()
        .find(|(base, _)| *self == Self::base(*base))
        .map(|(_, step)| step)
    }

    /// Whether this is the unit of plain numbers.
    #[must_use]
    pub fn is_none(&self) -> bool {
        self.exponents.is_empty()
    }

    /// The base units and their exponents, in a fixed order.
    pub fn factors(&self) -> impl Iterator<Item = (BaseUnit, i8)> + '_ {
        self.exponents
            .iter()
            .map(|(unit, exponent)| (*unit, *exponent))
    }

    /// The unit of a product, or `None` if an exponent leaves its range.
    #[must_use]
    pub fn multiply(&self, other: &Self) -> Option<Self> {
        self.combine(other, i8::checked_add)
    }

    /// The unit of a quotient, or `None` if an exponent leaves its range.
    #[must_use]
    pub fn divide(&self, other: &Self) -> Option<Self> {
        self.combine(other, i8::checked_sub)
    }

    fn combine(&self, other: &Self, operation: fn(i8, i8) -> Option<i8>) -> Option<Self> {
        let mut exponents = self.exponents.clone();
        for (unit, exponent) in other.factors() {
            let current = exponents.get(&unit).copied().unwrap_or(0);
            let combined = operation(current, exponent)?;
            if combined == 0 {
                exponents.remove(&unit);
            } else {
                exponents.insert(unit, combined);
            }
        }
        Some(Self { exponents })
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.factors().any(|(_, exponent)| exponent > 0) {
            f.write_str("1")?;
        }
        let mut separator = "";
        for (unit, exponent) in self.factors().filter(|(_, exponent)| *exponent > 0) {
            write!(f, "{separator}{}", unit.symbol())?;
            write_exponent(f, exponent)?;
            separator = "*";
        }
        for (unit, exponent) in self.factors().filter(|(_, exponent)| *exponent < 0) {
            write!(f, "/{}", unit.symbol())?;
            write_exponent(f, exponent)?;
        }
        Ok(())
    }
}

fn write_exponent(f: &mut fmt::Formatter<'_>, exponent: i8) -> fmt::Result {
    let magnitude = exponent.unsigned_abs();
    if magnitude == 1 {
        return Ok(());
    }
    write!(f, "{magnitude}")
}
