//! Behaviour of the expression language, function by function.

#![cfg(test)]

use fachverfahren_expr::{ExprError, Expression, MAX_EXPRESSION_BYTES, Type, Value, times};

/// Evaluates and renders the value the way the tables below write it.
fn result(text: &str) -> String {
    match evaluate(text) {
        Ok(Value::Bool(value)) => value.to_string(),
        Ok(Value::Text(value)) => value,
        Ok(Value::Date(value)) => value.to_string(),
        Ok(Value::Time(value)) => times::written(value),
        Ok(Value::Quantity(number, unit)) if unit.is_none() => number.normalize().to_string(),
        Ok(Value::Quantity(number, unit)) => format!("{} {unit}", number.normalize()),
        Ok(Value::Months(year)) => format!("months of {year}"),
        Err(error) => format!("error: {error}"),
    }
}

fn evaluate(text: &str) -> Result<Value, ExprError> {
    Expression::parse(text)?.evaluate()
}

fn check(cases: &[(&str, &str)]) {
    for (text, expected) in cases {
        assert_eq!(result(text), *expected, "{text}");
    }
}

/// Every text must be rejected while parsing, before any evaluation.
fn rejected_on_parse(cases: &[&str]) {
    for text in cases {
        assert!(Expression::parse(text).is_err(), "{text}");
    }
}

#[test]
fn arithmetic_follows_the_usual_precedence() {
    check(&[
        ("1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("10 - 4 - 3", "3"),
        ("100 / 10 / 2", "5"),
        ("-2 * -3", "6"),
        ("2 - -1", "3"),
        ("120 + 240 * 9 / 12", "300"),
    ]);
}

#[test]
fn numbers_are_decimals_not_floats() {
    check(&[
        ("0.1 + 0.2", "0.3"),
        ("0.1 + 0.2 = 0.3", "true"),
        ("1.10 * 3", "3.3"),
        ("1 / 3 * 3 = 1", "false"),
        ("1 * 3 / 3 = 1", "true"),
    ]);
}

#[test]
fn units_are_carried_through_arithmetic() {
    check(&[
        ("120 EUR/year * 1 year / 12", "10 EUR"),
        ("120 EUR + 240 EUR", "360 EUR"),
        ("0 EUR/year + 5 EUR/year", "5 EUR/year"),
        ("2.5 EUR/m2/day * 4 m2 * 3 day", "30 EUR"),
        ("2 m * 3 m", "6 m2"),
        ("6 m3 / 2 m", "3 m2"),
        ("10 EUR / 5 EUR", "2"),
        ("6 month / 2", "3 month"),
        ("1 / 2 day", "0.5 1/day"),
        ("2 * 3 piece", "6 piece"),
        ("1 h + 2 h", "3 h"),
    ]);
}

#[test]
fn slash_before_a_function_is_a_division() {
    check(&[("4052 EUR / year(2026-01-01)", "2 EUR")]);
}

#[test]
fn incompatible_operands_are_rejected_on_parse() {
    rejected_on_parse(&[
        "1 EUR + 1",
        "1 EUR + 1 EUR/year",
        "1 month + 1 day",
        "1 month = 30 day",
        "1 EUR < 1",
        "2026-01-01 - 2025-01-01",
        "2026-01-01 + 1 month",
        "\"a\" + \"b\"",
        "\"a\" < \"b\"",
        "true < false",
        "true and 1",
        "not 1",
        "-true",
        "19:00 + 1 h",
        "19:00 < 20",
        "24:00 = 24:00",
        "19:60 = 19:00",
        "1 = true",
        "2026-01-01 = \"2026-01-01\"",
    ]);
}

#[test]
fn comparisons() {
    check(&[
        ("1 = 1.0", "true"),
        ("1 != 2", "true"),
        ("2 < 2", "false"),
        ("2 <= 2", "true"),
        ("3 > 2", "true"),
        ("2 >= 3", "false"),
        ("2026-01-31 < 2026-02-01", "true"),
        ("19:30 < 20:00", "true"),
        ("07:00 >= 07:00 and 07:00 < 20:00", "true"),
        ("if(true, 08:00, 09:00) = 08:00", "true"),
        ("\"andere\" = \"andere\"", "true"),
        ("\"andere\" != \"mastiff\"", "true"),
    ]);
    rejected_on_parse(&["1 < 2 < 3"]);
}

#[test]
fn logic_and_its_precedence() {
    check(&[
        ("true or false and false", "true"),
        ("(true or false) and false", "false"),
        ("not true or true", "true"),
        ("not 1 = 2", "true"),
        ("not not true", "true"),
    ]);
}

#[test]
fn logic_and_if_skip_what_cannot_change_the_result() {
    check(&[
        ("false and 1 / 0 = 1", "false"),
        ("true or 1 / 0 = 1", "true"),
        ("if(true, 1, 1 / 0)", "1"),
        ("if(false, 1 / 0, 2)", "2"),
        ("true and 1 / 0 = 1", "error: division by zero"),
    ]);
}

#[test]
fn if_requires_a_condition_and_equal_types() {
    check(&[("if(2 > 1, 10 EUR, 20 EUR)", "10 EUR")]);
    rejected_on_parse(&["if(1, 2, 3)", "if(true, 1, 1 EUR)", "if(true, 1)"]);
}

#[test]
fn min_and_max() {
    check(&[
        ("min(3, 2)", "2"),
        ("min(-1, 1)", "-1"),
        ("min(5 EUR, 7 EUR)", "5 EUR"),
        ("max(3, 2)", "3"),
        ("max(0, -1)", "0"),
        ("max(5 EUR, 7 EUR)", "7 EUR"),
    ]);
    rejected_on_parse(&[
        "min(1, 1 EUR)",
        "max(true, false)",
        "min(1)",
        "max(1, 2, 3)",
    ]);
}

#[test]
fn ceil_and_floor() {
    check(&[
        ("ceil(7 / 5)", "2"),
        ("ceil(5 / 5)", "1"),
        ("ceil(-1.5)", "-1"),
        ("ceil(0)", "0"),
        ("floor(1.9)", "1"),
        ("floor(-1.5)", "-2"),
        ("floor(12.5 EUR)", "12 EUR"),
    ]);
    rejected_on_parse(&["ceil(2026-01-01)", "floor(true)"]);
}

#[test]
fn round_goes_half_away_from_zero() {
    check(&[
        ("round(2.5, 0)", "3"),
        ("round(3.5, 0)", "4"),
        ("round(-2.5, 0)", "-3"),
        ("round(1.005, 2)", "1.01"),
        ("round(100 EUR / 3, 2)", "33.33 EUR"),
        ("round(1, 2)", "1"),
    ]);
    assert!(matches!(
        evaluate("round(1, -1)"),
        Err(ExprError::NotAWholeNumber { .. })
    ));
    assert!(matches!(
        evaluate("round(1, 0.5)"),
        Err(ExprError::NotAWholeNumber { .. })
    ));
}

#[test]
fn parts_of_a_date() {
    check(&[
        ("day(2026-03-15)", "15"),
        ("day(2026-03-01) = 1", "true"),
        ("day(2024-02-29)", "29"),
        ("month(2026-03-15)", "3"),
        ("month(2026-01-01)", "1"),
        ("month(2026-12-31)", "12"),
        ("year(2026-03-15)", "2026"),
        ("year(9999-12-31)", "9999"),
        ("year(2025-12-31)", "2025"),
    ]);
    rejected_on_parse(&["day(15)", "month(\"März\")", "year(2026)"]);
}

#[test]
fn month_and_year_boundaries() {
    check(&[
        ("month_start(2026-03-15)", "2026-03-01"),
        ("month_start(2026-03-01)", "2026-03-01"),
        ("month_start(2024-02-29)", "2024-02-01"),
        ("month_end(2026-02-01)", "2026-02-28"),
        ("month_end(2024-02-10)", "2024-02-29"),
        ("month_end(2026-08-10)", "2026-08-31"),
        ("month_end(9999-12-31)", "9999-12-31"),
        ("next_month_start(2026-03-15)", "2026-04-01"),
        ("next_month_start(2026-01-31)", "2026-02-01"),
        ("next_month_start(2026-12-31)", "2027-01-01"),
        (
            "next_month_start(9999-12-01)",
            "error: date outside the supported years",
        ),
        ("year_start(2026)", "2026-01-01"),
        ("year_start(1)", "0001-01-01"),
        ("year_start(year(2024-02-29))", "2024-01-01"),
        ("year_start(0)", "error: date outside the supported years"),
    ]);
}

#[test]
fn date_add_moves_in_both_directions() {
    check(&[
        ("date_add(2026-03-15, 1, month)", "2026-04-15"),
        ("date_add(2026-01-31, 1, month)", "2026-02-28"),
        ("date_add(2024-01-31, 1, month)", "2024-02-29"),
        ("date_add(2026-03-31, -1, month)", "2026-02-28"),
        ("date_add(2026-01-10, -12, month)", "2025-01-10"),
        ("date_add(2024-02-29, 1, year)", "2025-02-28"),
        ("date_add(2024-02-28, 1, day)", "2024-02-29"),
        ("date_add(2026-01-01, -1, day)", "2025-12-31"),
        ("date_add(2026-01-01, 0, day)", "2026-01-01"),
        (
            "date_add(9999-12-31, 1, day)",
            "error: date outside the supported years",
        ),
        (
            "date_add(0001-01-01, -1, day)",
            "error: date outside the supported years",
        ),
        (
            "date_add(2026-01-01, 2000000000, year)",
            "error: date outside the supported years",
        ),
    ]);
    rejected_on_parse(&[
        "date_add(2026-01-01, 1, h)",
        "date_add(2026-01-01, 1 month, month)",
        "date_add(2026-01-01, 1)",
    ]);
    assert!(matches!(
        evaluate("date_add(2026-01-01, 1.5, month)"),
        Err(ExprError::NotAWholeNumber { .. })
    ));
}

#[test]
fn days_between_counts_calendar_days() {
    check(&[
        ("days_between(2026-01-01, 2026-12-31)", "364 day"),
        ("days_between(2024-02-28, 2024-03-01)", "2 day"),
        ("days_between(2026-02-28, 2026-03-01)", "1 day"),
        ("days_between(2026-01-02, 2026-01-01)", "-1 day"),
        ("days_between(2026-01-01, 2026-01-01)", "0 day"),
        ("days_between(2026-01-01, 2026-02-01) > 30 day", "true"),
    ]);
}

#[test]
fn months_between_counts_completed_months() {
    check(&[
        ("months_between(2026-01-15, 2026-03-14)", "1 month"),
        ("months_between(2026-01-15, 2026-03-15)", "2 month"),
        ("months_between(2026-01-31, 2026-02-28)", "1 month"),
        ("months_between(2024-01-31, 2024-02-28)", "0 month"),
        ("months_between(2025-12-01, 2026-01-01)", "1 month"),
        ("months_between(2026-03-15, 2026-01-15)", "-2 month"),
        ("months_between(2026-01-01, 2026-01-01)", "0 month"),
    ]);
}

#[test]
fn later_and_earlier() {
    check(&[
        ("later(2026-01-01, 2026-02-01)", "2026-02-01"),
        ("later(2026-02-01, 2026-01-01)", "2026-02-01"),
        ("later(2026-01-01, 2026-01-01)", "2026-01-01"),
        ("earlier(2026-01-01, 2026-02-01)", "2026-01-01"),
        ("earlier(2026-02-01, 2026-01-01)", "2026-01-01"),
        ("earlier(2026-12-31, 9999-12-31)", "2026-12-31"),
    ]);
}

#[test]
fn liability_start_from_the_dog_tax_ruleset() {
    // The ruleset's own expression with literal dates in place of the fields.
    check(&[
        (
            "later(if(day(2026-03-15) = 1, 2026-03-15, next_month_start(2026-03-15)), \
             next_month_start(date_add(2023-01-20, 3, month)))",
            "2026-04-01",
        ),
        (
            "later(if(day(2026-03-20) = 1, 2026-03-20, next_month_start(2026-03-20)), \
             next_month_start(date_add(2026-01-10, 3, month)))",
            "2026-05-01",
        ),
    ]);
}

#[test]
fn malformed_text_is_rejected() {
    rejected_on_parse(&[
        "",
        "   ",
        "1 +",
        "* 2",
        "(1",
        "1)",
        "1 2",
        "1.",
        ".5",
        "1.2.3",
        "12,5 * 2",
        "1; 2",
        "\"offen",
        "2026-02-30",
        "2026-13-01",
        "0000-01-01",
        "120 EUR/",
        "120 USD",
        "1 == 1",
        "1 + 2 €",
    ]);
}

#[test]
fn unknown_names_are_reported_with_their_place() {
    assert_eq!(
        Expression::parse("1 + jahressteuer").err(),
        Some(ExprError::UnknownName {
            name: "jahressteuer".to_owned(),
            position: 4
        })
    );
    assert_eq!(
        Expression::parse("system(1)").err(),
        Some(ExprError::UnknownFunction {
            name: "system".to_owned(),
            position: 0
        })
    );
}

#[test]
fn numeric_limits_are_errors_not_wrong_results() {
    check(&[
        ("1 / 0", "error: division by zero"),
        ("1 / (2 - 2)", "error: division by zero"),
        (
            "79228162514264337593543950335 + 1",
            "error: number out of range",
        ),
        (
            "79228162514264337593543950335 * 2",
            "error: number out of range",
        ),
    ]);
    rejected_on_parse(&["79228162514264337593543950336"]);
}

#[test]
fn size_and_nesting_are_bounded() {
    let deep = format!("{}1{}", "(".repeat(200), ")".repeat(200));
    assert!(matches!(
        Expression::parse(&deep),
        Err(ExprError::TooDeep { .. })
    ));
    assert!(matches!(
        Expression::parse(&"-".repeat(200)),
        Err(ExprError::TooDeep { .. })
    ));
    assert!(matches!(
        Expression::parse(&"1".repeat(MAX_EXPRESSION_BYTES + 1)),
        Err(ExprError::TooLong { .. })
    ));
}

#[test]
fn the_longest_sum_is_evaluated_quickly() {
    // Guards against exponential type checks and against stack overflow.
    assert_eq!(result(&vec!["1"; 201].join("+")), "201");
    assert!(matches!(
        Expression::parse(&vec!["1"; 202].join("+")),
        Err(ExprError::TooManyOperators { .. })
    ));
}

#[test]
fn the_deepest_nesting_fits_the_stack_of_a_worker_thread() {
    // Every level uses all levels of precedence, on the right-hand side.
    let mut text = "1".to_owned();
    for _ in 0..15 {
        text = format!("if(false or true and 1 < 1 + 1 * {text}, 2, 1)");
    }
    assert_eq!(result(&text), "2");
}

#[test]
fn the_result_type_is_known_before_evaluation() {
    let expression = Expression::parse("1 / 0").unwrap();
    assert_eq!(*expression.result_type(), Type::number());
    assert_eq!(expression.evaluate(), Err(ExprError::DivisionByZero));
}
