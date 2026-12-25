//! Expressions that refer to inputs, rules, lists, and tables.

#![cfg(test)]

use fachverfahren_expr::{
    Context, Element, EvalError, ExprError, Expression, MissingInput, NameError, Names, Syntax,
    TableSignature, Type, Unit, Value,
};

/// A list `tiere` with `art` and `alter`, a list `monate`, and some globals.
struct World {
    signature: TableSignature,
    ages: Vec<Option<i64>>,
}

impl World {
    fn new(ages: &[Option<i64>]) -> Self {
        Self {
            signature: TableSignature {
                keys: vec![kinds()],
                result: Type::Quantity(Unit::parse("EUR").unwrap()),
            },
            ages: ages.to_vec(),
        }
    }
}

fn kinds() -> Type {
    Type::Enum(["hund".to_owned(), "katze".to_owned()].into())
}

fn missing(name: &str, element: Option<Element>) -> EvalError {
    EvalError::Missing(MissingInput {
        element,
        name: name.to_owned(),
    })
}

impl Names for World {
    fn type_of(&self, name: &str, lists: &[String]) -> Result<Type, NameError> {
        let animal = lists.iter().any(|list| list == "tiere");
        let month = lists.iter().any(|list| list == "monate");
        match name {
            "jahr" | "offen" => Ok(Type::number()),
            "art" if animal => Ok(kinds()),
            "alter" if animal => Ok(Type::number()),
            "nummer" if animal && month => Err(NameError::Ambiguous),
            "nummer" if animal || month => Ok(Type::number()),
            "tiere" => Ok(Type::List),
            "monate" => Ok(Type::Months),
            _ => Err(NameError::Unknown),
        }
    }

    fn is_list(&self, name: &str) -> bool {
        matches!(name, "tiere" | "monate")
    }

    fn is_input(&self, name: &str, _lists: &[String]) -> bool {
        matches!(name, "alter" | "art" | "offen")
    }

    fn table(&self, name: &str) -> Option<&TableSignature> {
        (name == "satz").then_some(&self.signature)
    }

    fn has_module(&self, module: &str) -> bool {
        module == "levy/1"
    }
}

impl Context for World {
    fn value(&mut self, name: &str, elements: &[Element]) -> Result<Value, EvalError> {
        let element = elements.iter().find(|element| element.list == "tiere");
        match (name, element) {
            ("jahr", _) => Ok(Value::number(2026.into())),
            ("art", Some(_)) => Ok(Value::Text("hund".to_owned())),
            ("alter", Some(element)) => match self.ages[element.index] {
                Some(age) => Ok(Value::number(age.into())),
                None => Err(missing(name, Some(element.clone()))),
            },
            ("nummer", _) => Ok(Value::number(elements[0].index.into())),
            _ => Err(missing(name, None)),
        }
    }

    fn list_length(&mut self, list: &str) -> Result<usize, EvalError> {
        Ok(if list == "monate" {
            12
        } else {
            self.ages.len()
        })
    }

    fn is_set(&self, name: &str, elements: &[Element]) -> bool {
        name == "alter" && self.ages[elements[0].index].is_some()
    }

    fn lookup(&mut self, table: &str, keys: &[Value]) -> Result<Value, EvalError> {
        assert_eq!(
            (table, keys),
            ("satz", [Value::Text("hund".to_owned())].as_slice())
        );
        Ok(Value::Quantity(120.into(), Unit::parse("EUR").unwrap()))
    }
}

fn check(text: &str, list: Option<&str>, expected: Option<&Type>) -> Result<Expression, ExprError> {
    Syntax::parse(text)?.check(&World::new(&[]), list, expected)
}

fn run(text: &str, ages: &[Option<i64>]) -> Result<String, EvalError> {
    let value = check(text, None, None)?.evaluate_in(&mut World::new(ages), None)?;
    if let Value::Quantity(number, unit) = value {
        return Ok(format!("{} {unit}", number.normalize()));
    }
    Ok(format!("{value:?}"))
}

#[test]
fn count_and_sum_visit_every_element() {
    let ages = [Some(1), Some(5), Some(9)];
    for (text, expected) in [
        ("count(tiere, alter > 4)", "2 1"),
        ("count(tiere, false)", "0 1"),
        ("count(tiere, true)", "3 1"),
        ("sum(tiere, alter)", "15 1"),
        ("sum(tiere, lookup(satz, art))", "360 EUR"),
        ("sum(tiere, 2 EUR) + 1 EUR", "7 EUR"),
        ("sum(monate, count(tiere, alter > 4))", "24 1"),
        ("sum(monate, nummer)", "66 1"),
    ] {
        assert_eq!(run(text, &ages).unwrap(), expected, "{text}");
    }
}

#[test]
fn an_empty_sum_keeps_its_unit() {
    assert_eq!(run("sum(tiere, 2 EUR)", &[]).unwrap(), "0 EUR");
    assert_eq!(run("sum(tiere, 2 EUR) + 1 EUR", &[]).unwrap(), "1 EUR");
}

#[test]
fn a_missing_input_names_its_element() {
    let result = run("count(tiere, alter > 4)", &[Some(1), None]);
    let element = Element {
        list: "tiere".to_owned(),
        index: 1,
    };
    assert_eq!(result, Err(missing("alter", Some(element))));
}

#[test]
fn inputs_that_cannot_matter_are_not_missing() {
    assert!(run("jahr = 2026 or offen = 1", &[]).is_ok());
    assert!(run("jahr = 1 and offen = 1", &[]).is_ok());
    assert!(run("if(jahr = 2026, 1, offen)", &[]).is_ok());
    assert_eq!(
        run("jahr = 2026 and offen = 1", &[]),
        Err(missing("offen", None))
    );
}

#[test]
fn is_set_never_reports_a_missing_input() {
    let ages = [Some(1), None];
    assert_eq!(run("count(tiere, is_set(alter))", &ages).unwrap(), "1 1");
    assert!(matches!(
        check("is_set(jahr)", None, None),
        Err(ExprError::NotAnInput { .. })
    ));
    assert!(matches!(
        check("is_set(x)", None, None),
        Err(ExprError::UnknownName { .. })
    ));
}

#[test]
fn enumerations_accept_only_their_values() {
    let list = Some("tiere");
    for text in [
        "art = \"hund\"",
        "\"katze\" != art",
        "art in (\"hund\", \"katze\")",
        "art = art",
    ] {
        assert!(check(text, list, None).is_ok(), "{text}");
    }
    for text in [
        "art = \"hunt\"",
        "art in (\"hund\", \"maus\")",
        "lookup(satz, \"maus\")",
    ] {
        assert!(
            matches!(
                check(text, list, None),
                Err(ExprError::NotAnAllowedValue { .. })
            ),
            "{text}"
        );
    }
    let kinds = kinds();
    assert!(check("if(jahr > 1, \"hund\", \"katze\")", None, Some(&kinds)).is_ok());
    assert!(check("if(jahr > 1, \"hund\", \"maus\")", None, Some(&kinds)).is_err());
}

#[test]
fn membership() {
    assert_eq!(run("jahr in (2025, 2026)", &[]).unwrap(), "Bool(true)");
    assert_eq!(run("jahr in (2025)", &[]).unwrap(), "Bool(false)");
    assert_eq!(run("jahr in (2025) or true", &[]).unwrap(), "Bool(true)");
    assert_eq!(
        run("not jahr in (2025, 2027) and true", &[]).unwrap(),
        "Bool(true)"
    );
    assert!(check("jahr in ()", None, None).is_err());
    assert!(check("jahr in (true)", None, None).is_err());
}

#[test]
fn names_out_of_reach_or_ambiguous_are_rejected() {
    assert!(matches!(
        check("alter", None, None),
        Err(ExprError::UnknownName { .. })
    ));
    assert!(matches!(
        check("sum(monate, sum(tiere, nummer))", None, None),
        Err(ExprError::AmbiguousName { .. })
    ));
    assert!(matches!(
        check("count(tiere, count(tiere, true) > 1)", None, None),
        Err(ExprError::AmbiguousName { .. })
    ));
    assert!(matches!(
        check("count(jahr, true)", None, None),
        Err(ExprError::NotAList { .. })
    ));
}

#[test]
fn tables_check_number_and_type_of_keys() {
    assert!(matches!(
        check("lookup(x, 1)", None, None),
        Err(ExprError::UnknownTable { .. })
    ));
    assert!(matches!(
        check("lookup(satz, \"hund\", 1)", None, None),
        Err(ExprError::ArgumentCount { .. })
    ));
    assert!(check("lookup(satz, 1)", None, None).is_err());
}

#[test]
fn lists_are_not_values() {
    for text in [
        "tiere = tiere",
        "monate = monate",
        "tiere + 1",
        "months_of(2026) = 1",
    ] {
        assert!(check(text, None, None).is_err(), "{text}");
    }
    assert_eq!(run("months_of(jahr)", &[]).unwrap(), "Months(2026)");
    assert!(run("months_of(0)", &[]).is_err());
    assert!(run("months_of(20.5)", &[]).is_err());
}

#[test]
fn modules_must_be_listed() {
    assert!(check("deadline(2026-01-01, 1 month)", None, None).is_err());
    assert!(Expression::parse("per_started(7, 5)").is_err());
}

#[test]
fn per_started() {
    for (text, expected) in [
        ("per_started(4, 5)", "1 1"),
        ("per_started(5, 5)", "1 1"),
        ("per_started(7, 5)", "2 1"),
        ("per_started(0, 5)", "0 1"),
    ] {
        assert_eq!(run(text, &[]).unwrap(), expected, "{text}");
    }
    assert!(run("per_started(1, 0)", &[]).is_err());
}

#[test]
fn monthly_share() {
    for (text, expected) in [
        (
            "monthly_share(120 EUR/year, 2020-01-01, 9999-12-31, 2026)",
            "120 EUR",
        ),
        (
            "monthly_share(120 EUR/year, 2026-04-01, 9999-12-31, 2026)",
            "90 EUR",
        ),
        (
            "monthly_share(120 EUR/year, 2026-04-02, 2026-08-31, 2026)",
            "40 EUR",
        ),
        (
            "monthly_share(120 EUR/year, 2027-01-01, 9999-12-31, 2026)",
            "0 EUR",
        ),
    ] {
        assert_eq!(run(text, &[]).unwrap(), expected, "{text}");
    }
    assert!(
        check(
            "monthly_share(120 EUR, 2026-01-01, 2026-12-31, 2026)",
            None,
            None
        )
        .is_err()
    );
}

#[test]
fn deadline() {
    struct WithDeadlines(World);
    impl Names for WithDeadlines {
        fn type_of(&self, name: &str, lists: &[String]) -> Result<Type, NameError> {
            self.0.type_of(name, lists)
        }
        fn is_list(&self, name: &str) -> bool {
            self.0.is_list(name)
        }
        fn is_input(&self, name: &str, lists: &[String]) -> bool {
            self.0.is_input(name, lists)
        }
        fn table(&self, name: &str) -> Option<&TableSignature> {
            self.0.table(name)
        }
        fn has_module(&self, module: &str) -> bool {
            module == "deadlines/1"
        }
    }
    let names = WithDeadlines(World::new(&[]));
    let check = |text: &str| Syntax::parse(text).unwrap().check(&names, None, None);
    for (text, expected) in [
        ("deadline(2026-03-15, 1 month)", "2026-04-15"),
        ("deadline(2026-01-31, 1 month)", "2026-02-28"),
        ("deadline(2024-02-29, 1 year)", "2025-02-28"),
        ("deadline(2026-12-31, 14 day)", "2027-01-14"),
    ] {
        let value = check(text).unwrap().evaluate_in(&mut World::new(&[]), None);
        let Ok(Value::Date(date)) = value else {
            panic!("{text}: {value:?}")
        };
        assert_eq!(date.to_string(), expected, "{text}");
    }
    assert!(check("deadline(2026-01-01, 1)").is_err());
    assert!(check("deadline(2026-01-01, 1 h)").is_err());
}

#[test]
fn mentioned_names_are_collected() {
    let syntax = Syntax::parse("if(is_set(a), sum(l, b * c), lookup(t, d)) in (e, 1)").unwrap();
    let names: Vec<_> = syntax.names().into_iter().collect();
    assert_eq!(names, ["a", "b", "c", "d", "e", "l"]);
}

#[test]
fn conditions_can_be_joined() {
    let parse = |text: &str| Syntax::parse(text).unwrap();
    let joined = Syntax::any(vec![
        parse("false"),
        Syntax::all(vec![parse("true or false"), parse("false").negated()]).unwrap(),
    ]);
    let checked = joined
        .unwrap()
        .check(&World::new(&[]), None, Some(&Type::Bool))
        .unwrap();
    let value = checked.evaluate_in(&mut World::new(&[]), None);
    assert_eq!(value, Ok(Value::Bool(true)));
    assert!(Syntax::all(Vec::new()).is_none());
}
