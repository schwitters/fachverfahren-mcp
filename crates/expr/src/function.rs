//! The functions of the language, grouped by number of arguments.

/// Functions for taxes and fees.
pub(crate) const MODULE_LEVY: &str = "levy/1";
/// Functions for deadlines.
pub(crate) const MODULE_DEADLINES: &str = "deadlines/1";

/// All modules a ruleset can use.
pub const MODULES: [&str; 2] = [MODULE_LEVY, MODULE_DEADLINES];

/// A function of one argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnaryFunction {
    Ceil,
    Floor,
    Day,
    Month,
    Year,
    MonthStart,
    MonthEnd,
    NextMonthStart,
    YearStart,
}

/// A function of two arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryFunction {
    Min,
    Max,
    Round,
    DaysBetween,
    MonthsBetween,
    Later,
    Earlier,
    /// Module `levy/1`.
    PerStarted,
    /// Module `deadlines/1`.
    Deadline,
}

impl BinaryFunction {
    /// The module a ruleset must list in `uses` to call this function.
    pub(crate) fn module(self) -> Option<&'static str> {
        match self {
            Self::PerStarted => Some(MODULE_LEVY),
            Self::Deadline => Some(MODULE_DEADLINES),
            Self::Min
            | Self::Max
            | Self::Round
            | Self::DaysBetween
            | Self::MonthsBetween
            | Self::Later
            | Self::Earlier => None,
        }
    }

    /// The function's spelling.
    pub(crate) fn name(self) -> &'static str {
        FUNCTIONS
            .iter()
            .find(|(_, function)| *function == Function::Binary(self))
            .map_or("function", |(name, _)| *name)
    }
}

/// Any function whose arguments are all ordinary values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Function {
    Unary(UnaryFunction),
    Binary(BinaryFunction),
}

const FUNCTIONS: [(&str, Function); 18] = [
    ("ceil", Function::Unary(UnaryFunction::Ceil)),
    ("floor", Function::Unary(UnaryFunction::Floor)),
    ("day", Function::Unary(UnaryFunction::Day)),
    ("month", Function::Unary(UnaryFunction::Month)),
    ("year", Function::Unary(UnaryFunction::Year)),
    ("month_start", Function::Unary(UnaryFunction::MonthStart)),
    ("month_end", Function::Unary(UnaryFunction::MonthEnd)),
    (
        "next_month_start",
        Function::Unary(UnaryFunction::NextMonthStart),
    ),
    ("year_start", Function::Unary(UnaryFunction::YearStart)),
    ("min", Function::Binary(BinaryFunction::Min)),
    ("max", Function::Binary(BinaryFunction::Max)),
    ("round", Function::Binary(BinaryFunction::Round)),
    (
        "days_between",
        Function::Binary(BinaryFunction::DaysBetween),
    ),
    (
        "months_between",
        Function::Binary(BinaryFunction::MonthsBetween),
    ),
    ("later", Function::Binary(BinaryFunction::Later)),
    ("earlier", Function::Binary(BinaryFunction::Earlier)),
    ("per_started", Function::Binary(BinaryFunction::PerStarted)),
    ("deadline", Function::Binary(BinaryFunction::Deadline)),
];

/// Finds a function by name, together with its canonical name.
pub(crate) fn find(name: &str) -> Option<(&'static str, Function)> {
    FUNCTIONS
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .copied()
}
