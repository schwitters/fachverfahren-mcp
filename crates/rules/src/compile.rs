//! Turns the YAML form into a checked ruleset.

use std::collections::{BTreeMap, BTreeSet};

use fachverfahren_expr::{Expression, MODULES, Syntax, Type, dates};

use crate::error::{Problem, Problems};
use crate::field_type::{Resolved, TypeResolver, parse_date};
use crate::from_model;
use crate::input::Input;
use crate::law_text::LawText;
use crate::ruleset::{
    AnswerText, Deadline, DeadlineTime, Header, OpenQuestion, Outputs, Parameter, Rule, RuleType,
    Ruleset, Step, StepPart, Term,
};
use crate::scope::{NameKind, Scope};
use crate::source::{
    AnswerSpec, Condition, DeadlineSpec, HeaderSpec, Origin, QuestionSpec, RuleSpec, Source,
    StepSpec,
};
use crate::table::Table;
use crate::template::{self, Segment};

/// The version of the core this server understands.
const LANGUAGE: &str = "admin-rules/1";

const MIN_TESTS: usize = 5;

/// Longest chain of rules that use each other; bounds the stack.
const MAX_RULE_DEPTH: usize = 32;

/// Deepest nesting of `all`, `any`, and `not`; bounds the stack.
const MAX_CONDITION_DEPTH: usize = 8;

/// The fields of an element of `months_of`.
const MONTH_FIELDS: [&str; 2] = ["first", "last"];

/// Fewest letters of the words that tell services apart.
const MIN_SERVICE_WORD: usize = 4;

/// Any year without February 29, to check annual days.
const COMMON_YEAR: &str = "2001";

/// What is known before any expression is checked.
struct Declarations {
    scope: Scope,
    inputs: Vec<Input>,
    parameters: BTreeMap<String, Parameter>,
    tables: BTreeMap<String, Table>,
    rule_types: BTreeMap<String, RuleType>,
}

pub(crate) fn compile(source: &Source, law: Option<&str>) -> Result<Ruleset, Vec<Problem>> {
    let mut problems = Problems::default();
    let header = header(&source.ruleset, &mut problems);
    check_general(source, &mut problems);
    let law = law_text(source, law, &mut problems);
    let declarations = declare(source, &mut problems);
    // Missing declarations would only cause misleading errors in expressions.
    let Some(header) = header.filter(|_| problems.is_empty()) else {
        return Err(problems.into_vec());
    };

    let Declarations {
        scope,
        inputs,
        parameters,
        tables,
        rule_types,
    } = declarations;
    let mut compiler = Compiler {
        scope: &scope,
        problems: &mut problems,
    };
    let version_date = source.ruleset.version_date.as_ref().and_then(|text| {
        compiler.expression(text, None, Some(&Type::Date), "ruleset.version_date")
    });
    let relevance = compiler.relevance(source);
    let rules = compiler.rules(source, rule_types);
    let outputs = compiler.outputs(source, &rules, &inputs);
    let explanation = compiler.explanation(source);
    let deadlines = source
        .deadlines
        .iter()
        .filter_map(|(name, spec)| compiler.deadline(name, spec))
        .collect();
    let open_questions = source
        .open_questions
        .iter()
        .filter_map(|spec| compiler.open_question(spec, source))
        .collect();
    check_human_decision(source, &inputs, &mut problems);
    check_dependencies(source, &mut problems);

    let Some(outputs) = outputs.filter(|_| problems.is_empty()) else {
        return Err(problems.into_vec());
    };
    Ok(Ruleset {
        header,
        terms: terms(source),
        inputs,
        law,
        parameters,
        tables,
        rules,
        outputs,
        explanation,
        deadlines,
        human_steps: source.human_decision.steps.clone(),
        open_questions,
        passed_tests: 0,
        version_date,
        relevance,
    })
}

fn header(spec: &HeaderSpec, problems: &mut Problems) -> Option<Header> {
    for (key, text) in [
        ("id", &spec.id),
        ("title", &spec.title),
        ("issuer", &spec.issuer),
        ("source", &spec.source),
    ] {
        require_text(&format!("ruleset.{key}"), text, problems);
    }
    for (key, words) in [
        ("shared_words", &spec.shared_words),
        ("own_words", &spec.own_words),
        ("not_covered", &spec.not_covered),
    ] {
        for word in words {
            // Shorter ones would be found within other words.
            if word.chars().count() < MIN_SERVICE_WORD || !word.chars().all(char::is_alphabetic) {
                let message =
                    format!("{word:?} must be one word of {MIN_SERVICE_WORD} letters or more");
                problems.add(format!("ruleset.{key}"), message);
            }
        }
    }
    if spec.legal_basis.is_empty() {
        problems.add("ruleset.legal_basis", "must not be empty");
    }
    let mut date =
        |key: &str, text: &str| problems.check(&format!("ruleset.{key}"), parse_date(text));
    let valid_from = date("valid_from", &spec.valid_from);
    let valid_to = spec
        .valid_to
        .as_ref()
        .and_then(|text| date("valid_to", text));
    let enacted = spec.enacted.as_ref().and_then(|text| date("enacted", text));
    let valid_from = valid_from?;
    if valid_to.is_some_and(|last| last < valid_from) {
        problems.add("ruleset.valid_to", "is before `valid_from`");
    }
    Some(Header {
        id: spec.id.clone(),
        title: spec.title.clone(),
        name: spec.name.clone().unwrap_or_else(|| spec.title.clone()),
        examples: spec.examples.clone(),
        shared_words: spec.shared_words.clone(),
        own_words: spec.own_words.clone(),
        not_covered: spec.not_covered.clone(),
        summary: spec.summary.as_deref().map(|text| text.trim().to_owned()),
        issuer: spec.issuer.clone(),
        enacted,
        valid_from,
        valid_to,
        replaces: spec.replaces.clone(),
        legal_basis: spec.legal_basis.clone(),
        source: spec.source.clone(),
    })
}

/// Reads the wording of the law and checks that every reference leads to it.
fn law_text(source: &Source, text: Option<&str>, problems: &mut Problems) -> Option<LawText> {
    let name = source.ruleset.text_file.as_ref()?;
    let Some(text) = text else {
        let message = format!("{name:?} must be the name of a file next to the ruleset");
        problems.add("ruleset.text_file", message);
        return None;
    };
    let law = LawText::parse(text, problems);
    if law.sections.is_empty() {
        return None;
    }
    for (location, legal_ref) in legal_refs(source) {
        problems.check(&location, law.passages(legal_ref));
    }
    Some(law)
}

/// All references to the law, with the place where they are written.
fn legal_refs(source: &Source) -> Vec<(String, &str)> {
    let terms = source
        .terms
        .iter()
        .map(|(name, spec)| ("terms", name, spec.legal_ref.as_deref()));
    let parameters = source
        .parameters
        .iter()
        .map(|(name, spec)| ("parameters", name, spec.legal_ref.as_deref()));
    let tables = source
        .tables
        .iter()
        .map(|(name, spec)| ("tables", name, Some(spec.legal_ref.as_str())));
    let rules = source
        .rules
        .iter()
        .map(|(name, spec)| ("rules", name, Some(spec.legal_ref.as_str())));
    let deadlines = source
        .deadlines
        .iter()
        .map(|(name, spec)| ("deadlines", name, Some(spec.legal_ref.as_str())));
    let questions = source.open_questions.iter().map(|spec| {
        (
            "open_questions",
            spec.id.as_str(),
            Some(spec.legal_ref.as_str()),
        )
    });
    let steps = source.explanation.iter().enumerate();
    let steps = steps.map(|(index, spec)| {
        let location = format!("explanation[{index}].legal_ref");
        (location, spec.legal_ref.as_str())
    });
    terms
        .chain(parameters)
        .chain(tables)
        .chain(rules)
        .chain(deadlines)
        .chain(questions)
        .filter_map(|(kind, name, legal_ref)| {
            Some((format!("{kind}.{name}.legal_ref"), legal_ref?))
        })
        .chain(steps)
        .collect()
}

fn terms(source: &Source) -> Vec<Term> {
    source
        .terms
        .iter()
        .map(|(name, spec)| Term {
            name: name.to_owned(),
            description: spec.description.trim().to_owned(),
            legal_ref: spec.legal_ref.clone(),
            synonyms: spec.synonyms.clone(),
        })
        .collect()
}

/// Whether an answer can show the value of this name.
fn has_single_value(
    name: &str,
    source: &Source,
    rules: &BTreeMap<String, Rule>,
    inputs: &[Input],
) -> bool {
    let single_input = inputs
        .iter()
        .any(|input| matches!(input, Input::Field(field) if field.name == name));
    let is_list = rules
        .get(name)
        .is_some_and(|rule| matches!(rule.result, RuleType::Months));
    let rule = source.rules.get(name);
    single_input || rule.is_some_and(|rule| rule.for_each.is_none()) && !is_list
}

fn require_text(location: &str, text: &str, problems: &mut Problems) {
    if text.trim().is_empty() {
        problems.add(location, "must not be empty");
    }
}

fn check_general(source: &Source, problems: &mut Problems) {
    if source.language != LANGUAGE {
        problems.add(
            "language",
            format!("expected {LANGUAGE}, found {}", source.language),
        );
    }
    for module in &source.uses {
        if !MODULES.contains(&module.as_str()) {
            problems.add("uses", format!("unknown module {module}"));
        }
    }
    if source.terms.iter().next().is_none() {
        problems.add("terms", "must not be empty");
    }
    for (name, term) in source.terms.iter() {
        require_text(&format!("terms.{name}"), &term.description, problems);
    }
    if source.tests.len() < MIN_TESTS {
        problems.add("tests", format!("needs at least {MIN_TESTS} cases"));
    }
    let tests = source.tests.iter().map(|test| test.id.as_str());
    check_unique("tests", tests, problems);
    let questions = source.open_questions.iter().map(|spec| spec.id.as_str());
    check_unique("open_questions", questions, problems);
}

fn check_unique<'a>(location: &str, ids: impl Iterator<Item = &'a str>, problems: &mut Problems) {
    let mut seen = BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            problems.add(location, format!("the id {id} is repeated"));
        }
    }
}

/// Collects all names with their types.
fn declare(source: &Source, problems: &mut Problems) -> Declarations {
    let types = TypeResolver::new(&source.types);
    types.check_named(problems);
    let mut scope = Scope::new(source.uses.clone());
    let inputs = declare_inputs(source, &types, &mut scope, problems);
    from_model::check(&inputs, problems);

    let mut parameters = BTreeMap::new();
    for (name, spec) in source.parameters.iter() {
        let location = format!("parameters.{name}");
        let Some(kind) = types.value(&spec.kind.0, &location, problems) else {
            continue;
        };
        if let Some(value) = problems.check(&location, kind.parse(&spec.value)) {
            let legal_ref = spec.legal_ref.clone();
            parameters.insert(name.to_owned(), Parameter { value, legal_ref });
        }
        let value_type = kind.expression_type();
        scope.declare(
            name,
            None,
            NameKind::Parameter,
            value_type,
            &location,
            problems,
        );
    }

    let mut tables = BTreeMap::new();
    for (name, spec) in source.tables.iter() {
        require_text(
            &format!("tables.{name}.legal_ref"),
            &spec.legal_ref,
            problems,
        );
        if let Some((table, signature)) = Table::compile(name, spec, &types, problems) {
            tables.insert(name.to_owned(), table);
            scope.declare_table(name, signature);
        }
    }

    let mut rule_types = BTreeMap::new();
    for (name, spec) in source.rules.iter() {
        if let Some(rule_type) = declare_rule(name, spec, &types, &mut scope, problems) {
            rule_types.insert(name.to_owned(), rule_type);
        }
    }
    Declarations {
        scope,
        inputs,
        parameters,
        tables,
        rule_types,
    }
}

fn declare_inputs(
    source: &Source,
    types: &TypeResolver<'_>,
    scope: &mut Scope,
    problems: &mut Problems,
) -> Vec<Input> {
    let mut inputs = Vec::new();
    for (name, spec) in source.inputs.iter() {
        let location = format!("inputs.{name}");
        let Some(input) = Input::compile(name, spec, types, &location, problems) else {
            continue;
        };
        let value_type = match &input {
            Input::Field(field) => field.kind.expression_type(),
            Input::List(list) => {
                for field in &list.fields {
                    let place = format!("{location}.{}", field.name);
                    let value_type = field.kind.expression_type();
                    let owner = Some(name);
                    scope.declare(
                        &field.name,
                        owner,
                        NameKind::Input,
                        value_type,
                        &place,
                        problems,
                    );
                }
                Type::List
            }
        };
        scope.declare(name, None, NameKind::Input, value_type, &location, problems);
        inputs.push(input);
    }
    inputs
}

fn declare_rule(
    name: &str,
    spec: &RuleSpec,
    types: &TypeResolver<'_>,
    scope: &mut Scope,
    problems: &mut Problems,
) -> Option<RuleType> {
    let location = format!("rules.{name}");
    require_text(&format!("{location}.legal_ref"), &spec.legal_ref, problems);
    let list = spec.for_each.as_deref();
    let (rule_type, value_type) = match types.resolve(&spec.kind.0, &location, problems)? {
        Resolved::Value(kind) => {
            if kind.has_limits() {
                problems.add(
                    &location,
                    "limits such as `min` or `integer` are checked only for inputs",
                );
            }
            let value_type = kind.expression_type();
            (RuleType::Value(kind), value_type)
        }
        Resolved::Object => {
            problems.add(&location, "a rule yields a single value or a list");
            return None;
        }
        Resolved::List(item_type) => {
            if list.is_some() {
                problems.add(&location, "a rule with `for_each` cannot yield a list");
            }
            let fields = types.object(&item_type, &location, problems)?;
            let is_month = fields.iter().count() == MONTH_FIELDS.len()
                && MONTH_FIELDS.iter().all(|field| {
                    let kind = fields.get(field).map(|spec| spec.kind.0.kind.as_str());
                    kind == Some("date")
                });
            if !is_month {
                problems.add(
                    &location,
                    "elements of a computed list have exactly the fields `first` and `last`, both `date`",
                );
            }
            for field in MONTH_FIELDS {
                scope.declare(
                    field,
                    Some(name),
                    NameKind::Input,
                    Type::Date,
                    &location,
                    problems,
                );
            }
            (RuleType::Months, Type::Months)
        }
    };
    scope.declare(name, list, NameKind::Rule, value_type, &location, problems);
    Some(rule_type)
}

/// Checks everything that contains expressions.
struct Compiler<'a> {
    scope: &'a Scope,
    problems: &'a mut Problems,
}

impl Compiler<'_> {
    fn expression(
        &mut self,
        text: &str,
        list: Option<&str>,
        expected: Option<&Type>,
        location: &str,
    ) -> Option<Expression> {
        let syntax = self.problems.check(location, Syntax::parse(text))?;
        self.checked(syntax, list, expected, location)
    }

    fn checked(
        &mut self,
        syntax: Syntax,
        list: Option<&str>,
        expected: Option<&Type>,
        location: &str,
    ) -> Option<Expression> {
        let checked = syntax.check(self.scope, list, expected);
        self.problems.check(location, checked)
    }

    /// Checks that `for_each` names a list.
    fn for_each(&mut self, list: Option<&str>, location: &str) -> bool {
        use fachverfahren_expr::Names;
        let Some(name) = list.filter(|name| !self.scope.is_list(name)) else {
            return true;
        };
        self.problems.add(
            format!("{location}.for_each"),
            format!("`{name}` is not a list"),
        );
        false
    }

    fn rules(
        &mut self,
        source: &Source,
        mut rule_types: BTreeMap<String, RuleType>,
    ) -> BTreeMap<String, Rule> {
        let mut rules = BTreeMap::new();
        for (name, spec) in source.rules.iter() {
            let Some(rule_type) = rule_types.remove(name) else {
                continue;
            };
            if let Some(rule) = self.rule(name, spec, rule_type) {
                rules.insert(name.to_owned(), rule);
            }
        }
        rules
    }

    fn rule(&mut self, name: &str, spec: &RuleSpec, result: RuleType) -> Option<Rule> {
        let location = format!("rules.{name}");
        let list = spec.for_each.as_deref();
        if !self.for_each(list, &location) {
            return None;
        }
        let expected = match &result {
            RuleType::Value(kind) => kind.expression_type(),
            RuleType::Months => Type::Months,
        };
        let expression = match (&spec.when, &spec.value) {
            (Some(condition), None) => {
                let place = format!("{location}.when");
                if expected != Type::Bool {
                    self.problems
                        .add(&place, "a rule with `when` has the type `bool`");
                    return None;
                }
                let syntax = self
                    .problems
                    .check(&place, condition_syntax(condition, 0))?;
                self.checked(syntax, list, Some(&Type::Bool), &place)?
            }
            (None, Some(text)) => {
                let place = format!("{location}.value");
                self.expression(text, list, Some(&expected), &place)?
            }
            (Some(_), Some(_)) | (None, None) => {
                self.problems
                    .add(&location, "needs either `when` or `value`");
                return None;
            }
        };
        Some(Rule {
            name: name.to_owned(),
            legal_ref: spec.legal_ref.clone(),
            result,
            kind: spec.application,
            for_each: spec.for_each.clone(),
            expression,
        })
    }

    fn outputs(
        &mut self,
        source: &Source,
        rules: &BTreeMap<String, Rule>,
        inputs: &[Input],
    ) -> Option<Outputs> {
        let spec = &source.outputs;
        if spec.result.is_empty() {
            self.problems.add("outputs.result", "must not be empty");
        }
        for (key, names) in [("result", &spec.result), ("derived", &spec.derived)] {
            for name in names {
                // Rules with errors of their own are not reported again here.
                let declared = source.rules.get(name).is_some();
                let is_list = rules
                    .get(name)
                    .is_some_and(|rule| matches!(rule.result, RuleType::Months));
                if !declared || is_list {
                    let message = format!("`{name}` is not a rule with a value");
                    self.problems.add(format!("outputs.{key}"), message);
                }
            }
        }
        let answer_template = self.answer_template(source, rules, inputs)?;
        Some(Outputs {
            result: spec.result.clone(),
            derived: spec.derived.clone(),
            answer_template,
        })
    }

    fn answer_template(
        &mut self,
        source: &Source,
        rules: &BTreeMap<String, Rule>,
        inputs: &[Input],
    ) -> Option<Vec<AnswerText>> {
        const LOCATION: &str = "outputs.answer_template";
        let parts = match &source.outputs.answer_template {
            AnswerSpec::Text(text) => vec![(LOCATION.to_owned(), text, None)],
            AnswerSpec::Parts(parts) => {
                if parts.is_empty() {
                    self.problems.add(LOCATION, "must not be empty");
                }
                let placed = parts.iter().enumerate().map(|(index, part)| {
                    let place = format!("{LOCATION}[{index}]");
                    (place, &part.text, part.applies_when.as_ref())
                });
                placed.collect()
            }
        };
        let mut compiled = Vec::new();
        for (location, text, condition) in parts {
            let segments = self.problems.check(&location, template::parse(text))?;
            for segment in &segments {
                if let Segment::Placeholder(name) = segment
                    && !has_single_value(name, source, rules, inputs)
                {
                    let message = format!("`{name}` is not an input or rule with a single value");
                    self.problems.add(&location, message);
                }
            }
            let applies_when = match condition {
                Some(text) => {
                    let place = format!("{location}.applies_when");
                    Some(self.expression(text, None, Some(&Type::Bool), &place)?)
                }
                None => None,
            };
            compiled.push(AnswerText {
                applies_when,
                segments,
            });
        }
        Some(compiled)
    }

    fn explanation(&mut self, source: &Source) -> Vec<Step> {
        let steps = source.explanation.iter().enumerate();
        steps
            .filter_map(|(index, spec)| self.step(index, spec))
            .collect()
    }

    fn step(&mut self, index: usize, spec: &StepSpec) -> Option<Step> {
        let location = format!("explanation[{index}]");
        let list = spec.for_each.as_deref();
        if !self.for_each(list, &location) {
            return None;
        }
        let applies_when = match &spec.applies_when {
            Some(text) => {
                let place = format!("{location}.applies_when");
                Some(self.expression(text, list, Some(&Type::Bool), &place)?)
            }
            None => None,
        };
        let place = format!("{location}.text");
        require_text(&place, &spec.text, self.problems);
        let segments = self.problems.check(&place, template::parse(&spec.text))?;
        let mut text = Vec::new();
        for segment in segments {
            text.push(match segment {
                Segment::Text(text) => StepPart::Text(text),
                Segment::Placeholder(value) => {
                    let value = self.expression(&value, list, None, &place)?;
                    if matches!(value.result_type(), Type::List | Type::Months) {
                        self.problems.add(&place, "a list cannot be shown");
                        return None;
                    }
                    StepPart::Value(value)
                }
            });
        }
        Some(Step {
            legal_ref: spec.legal_ref.clone(),
            for_each: spec.for_each.clone(),
            applies_when,
            text,
        })
    }

    fn relevance(&mut self, source: &Source) -> BTreeMap<String, Expression> {
        let mut conditions = BTreeMap::new();
        for (name, spec) in source.inputs.iter() {
            let Some(text) = &spec.relevant_when else {
                continue;
            };
            let place = format!("inputs.{name}.relevant_when");
            if !spec.optional {
                self.problems.add(&place, "needs `optional: true`");
            }
            if let Some(condition) = self.expression(text, None, Some(&Type::Bool), &place) {
                conditions.insert(name.to_owned(), condition);
            }
        }
        conditions
    }

    fn deadline(&mut self, name: &str, spec: &DeadlineSpec) -> Option<Deadline> {
        let location = format!("deadlines.{name}");
        require_text(
            &format!("{location}.legal_ref"),
            &spec.legal_ref,
            self.problems,
        );
        let list = spec.for_each.as_deref();
        if !self.for_each(list, &location) {
            return None;
        }
        let applies_when = match &spec.applies_when {
            Some(text) => {
                let place = format!("{location}.applies_when");
                Some(self.expression(text, list, Some(&Type::Bool), &place)?)
            }
            None => None,
        };
        let time = match (&spec.from, &spec.from_event, &spec.duration, &spec.annual) {
            (Some(from), None, Some(duration), None) => DeadlineTime::AfterDay {
                from: self.expression(
                    from,
                    list,
                    Some(&Type::Date),
                    &format!("{location}.from"),
                )?,
                duration: self.duration(duration, &location)?,
            },
            (None, Some(event), Some(duration), None) => DeadlineTime::AfterEvent {
                event: event.clone(),
                duration: self.duration(duration, &location)?,
            },
            (None, None, None, Some(text)) => self.annual(text, &location)?,
            _ => {
                self.problems.add(
                    &location,
                    "needs `from` with `duration`, `from_event` with `duration`, or `annual`",
                );
                return None;
            }
        };
        Some(Deadline {
            name: name.to_owned(),
            legal_ref: spec.legal_ref.clone(),
            for_each: spec.for_each.clone(),
            applies_when,
            time,
            form: spec.form.clone(),
            note: spec.note.clone(),
        })
    }

    fn duration(&mut self, text: &str, location: &str) -> Option<Expression> {
        let place = format!("{location}.duration");
        let expression = self.expression(text, None, None, &place)?;
        let is_duration = match expression.result_type() {
            Type::Quantity(unit) => unit.as_date_unit().is_some(),
            Type::Bool
            | Type::Text
            | Type::Date
            | Type::Time
            | Type::Enum(_)
            | Type::Months
            | Type::List => false,
        };
        if !is_duration {
            self.problems
                .add(&place, "must be a duration in day, month, or year");
            return None;
        }
        Some(expression)
    }

    fn annual(&mut self, text: &str, location: &str) -> Option<DeadlineTime> {
        use chrono::Datelike;
        let day = dates::parse_iso(&format!("{COMMON_YEAR}-{text}"));
        if day.is_none() {
            self.problems.add(
                format!("{location}.annual"),
                format!("expected a day MM-DD, found {text:?}"),
            );
        }
        day.map(|day| DeadlineTime::Annual {
            month: day.month(),
            day: day.day(),
        })
    }

    fn open_question(&mut self, spec: &QuestionSpec, source: &Source) -> Option<OpenQuestion> {
        let location = format!("open_questions.{}", spec.id);
        require_text(
            &format!("{location}.legal_ref"),
            &spec.legal_ref,
            self.problems,
        );
        for name in &spec.affects {
            if source.rules.get(name).is_none() {
                self.problems.add(
                    format!("{location}.affects"),
                    format!("unknown rule `{name}`"),
                );
            }
        }
        let applies_when = match &spec.applies_when {
            Some(text) => {
                let place = format!("{location}.applies_when");
                Some(self.expression(text, None, Some(&Type::Bool), &place)?)
            }
            None => None,
        };
        Some(OpenQuestion {
            id: spec.id.clone(),
            legal_ref: spec.legal_ref.clone(),
            question: spec.question.trim().to_owned(),
            affects: spec.affects.clone(),
            applies_when,
            assumption: spec.assumption.as_ref().map(|text| text.trim().to_owned()),
        })
    }
}

/// Joins nested conditions into one expression.
fn condition_syntax(condition: &Condition, depth: usize) -> Result<Syntax, String> {
    if depth > MAX_CONDITION_DEPTH {
        return Err("conditions are nested too deeply".to_owned());
    }
    let inner = depth.saturating_add(1);
    let parts = |conditions: &[Condition]| {
        conditions
            .iter()
            .map(|condition| condition_syntax(condition, inner))
            .collect::<Result<Vec<_>, _>>()
    };
    let empty = || "`all` and `any` need at least one condition".to_owned();
    match condition {
        Condition::Expression(text) => Syntax::parse(text).map_err(|error| error.to_string()),
        Condition::All(conditions) => Syntax::all(parts(conditions)?).ok_or_else(empty),
        Condition::Any(conditions) => Syntax::any(parts(conditions)?).ok_or_else(empty),
        Condition::Not(condition) => Ok(condition_syntax(condition, inner)?.negated()),
    }
}

/// Checks that `human_decision.fields` lists exactly the inputs with
/// `origin: human`.
fn check_human_decision(source: &Source, inputs: &[Input], problems: &mut Problems) {
    let mut human = BTreeSet::new();
    for input in inputs {
        match input {
            Input::Field(field) if field.origin == Origin::Human => {
                human.insert(field.name.clone());
            }
            Input::Field(_) => {}
            Input::List(list) => human.extend(
                list.fields
                    .iter()
                    .filter(|field| field.origin == Origin::Human)
                    .map(|field| format!("{}.{}", list.name, field.name)),
            ),
        }
    }
    let listed: BTreeSet<String> = source.human_decision.fields.iter().cloned().collect();
    let location = "human_decision.fields";
    for path in listed.difference(&human) {
        problems.add(
            location,
            format!("`{path}` is no input with `origin: human`"),
        );
    }
    for path in human.difference(&listed) {
        problems.add(location, format!("`{path}` is missing"));
    }
}

/// Rejects rules that depend on themselves and overly long chains.
fn check_dependencies(source: &Source, problems: &mut Problems) {
    let mut uses: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (name, spec) in source.rules.iter() {
        // Rules that cannot be parsed have been reported before.
        let syntax = match (&spec.when, &spec.value) {
            (Some(condition), _) => condition_syntax(condition, 0).ok(),
            (None, Some(text)) => Syntax::parse(text).ok(),
            (None, None) => None,
        };
        let mut names = syntax.map(|syntax| syntax.names()).unwrap_or_default();
        names.extend(spec.for_each.clone());
        names.retain(|used| source.rules.get(used).is_some());
        uses.insert(name, names);
    }
    // Repeatedly remove rules that use only removed rules. Each round is one
    // step of depth; whatever remains is part of a cycle or uses one.
    for _ in 0..MAX_RULE_DEPTH {
        let ready: Vec<&str> = uses
            .iter()
            .filter(|(_, names)| names.iter().all(|used| !uses.contains_key(used.as_str())))
            .map(|(name, _)| *name)
            .collect();
        for name in ready {
            uses.remove(name);
        }
    }
    if !uses.is_empty() {
        let names: Vec<&str> = uses.into_keys().collect();
        problems.add(
            "rules",
            format!(
                "these rules depend on themselves or form a chain of more than {MAX_RULE_DEPTH}: {}",
                names.join(", ")
            ),
        );
    }
}
