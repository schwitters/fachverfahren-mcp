//! The functions of the language, grouped by number of arguments.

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
}

/// Any function whose arguments are all ordinary values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Function {
    Unary(UnaryFunction),
    Binary(BinaryFunction),
}

const FUNCTIONS: [(&str, Function); 16] = [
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
];

/// Finds a function by name, together with its canonical name.
pub(crate) fn find(name: &str) -> Option<(&'static str, Function)> {
    FUNCTIONS
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .copied()
}
