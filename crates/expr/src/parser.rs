//! Recursive-descent parser.
//!
//! Binding strength, weakest first: `or`, `and`, `not`, comparison, `+ -`,
//! `* /`, unary minus. Comparisons do not chain.

use std::iter::Peekable;
use std::sync::OnceLock;
use std::vec::IntoIter;

use rust_decimal::Decimal;

use crate::ast::{BinaryOperator, Expr, ExprKind};
use crate::dates::DateUnit;
use crate::error::ExprError;
use crate::function::{self, Function};
use crate::lexer::{Token, TokenKind};
use crate::unit::Unit;
use crate::value::Value;

/// Deepest accepted nesting; bounds the recursion of parser, check, and evaluation.
const MAX_DEPTH: usize = 16;

/// Most accepted binary operators; bounds the height of the syntax tree, which
/// is dropped recursively.
const MAX_OPERATORS: usize = 200;

const COMPARISONS: [(&str, BinaryOperator); 6] = [
    ("=", BinaryOperator::Equal),
    ("!=", BinaryOperator::NotEqual),
    ("<", BinaryOperator::Less),
    ("<=", BinaryOperator::LessOrEqual),
    (">", BinaryOperator::Greater),
    (">=", BinaryOperator::GreaterOrEqual),
];
const SUMS: [(&str, BinaryOperator); 2] =
    [("+", BinaryOperator::Add), ("-", BinaryOperator::Subtract)];
const PRODUCTS: [(&str, BinaryOperator); 2] = [
    ("*", BinaryOperator::Multiply),
    ("/", BinaryOperator::Divide),
];

/// Words with a fixed meaning, which cannot be used as names.
pub(crate) const RESERVED_WORDS: [&str; 6] = ["and", "or", "not", "in", "true", "false"];

pub(crate) fn parse(tokens: Vec<Token>) -> Result<Expr, ExprError> {
    let mut parser = Parser {
        tokens: tokens.into_iter().peekable(),
        remaining_depth: MAX_DEPTH,
        remaining_operators: MAX_OPERATORS,
    };
    let root = parser.disjunction()?;
    match parser.tokens.next() {
        None => Ok(root),
        Some(token) => Err(unexpected(&token)),
    }
}

fn unexpected(token: &Token) -> ExprError {
    ExprError::UnexpectedToken {
        found: token.kind.describe(),
        position: token.position,
    }
}

struct Parser {
    tokens: Peekable<IntoIter<Token>>,
    remaining_depth: usize,
    remaining_operators: usize,
}

impl Parser {
    fn disjunction(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.conjunction()?;
        while let Some(position) = self.take_word("or") {
            let right = self.conjunction()?;
            left = self.binary(BinaryOperator::Or, position, left, right)?;
        }
        Ok(left)
    }

    fn conjunction(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.negation()?;
        while let Some(position) = self.take_word("and") {
            let right = self.negation()?;
            left = self.binary(BinaryOperator::And, position, left, right)?;
        }
        Ok(left)
    }

    fn negation(&mut self) -> Result<Expr, ExprError> {
        let Some(position) = self.take_word("not") else {
            return self.comparison();
        };
        let operand = self.nested(Self::negation)?;
        Ok(Expr {
            kind: ExprKind::Not(Box::new(operand)),
            position,
        })
    }

    fn comparison(&mut self) -> Result<Expr, ExprError> {
        let left = self.sum()?;
        if let Some(position) = self.take_word("in") {
            return self.membership(&left, position);
        }
        let Some((operator, position)) = self.take_operator(&COMPARISONS) else {
            return Ok(left);
        };
        let right = self.sum()?;
        self.binary(operator, position, left, right)
    }

    /// Reads the options of `x in (a, b)` and turns it into `x = a or x = b`.
    fn membership(&mut self, left: &Expr, position: usize) -> Result<Expr, ExprError> {
        self.expect_symbol("(")?;
        let options = self.nested(Self::arguments)?;
        let mut result: Option<Expr> = None;
        for option in options {
            let equal = self.binary(BinaryOperator::Equal, position, left.clone(), option)?;
            result = Some(match result {
                Some(previous) => self.binary(BinaryOperator::Or, position, previous, equal)?,
                None => equal,
            });
        }
        result.ok_or(ExprError::UnexpectedToken {
            found: ")".to_owned(),
            position,
        })
    }

    fn sum(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.product()?;
        while let Some((operator, position)) = self.take_operator(&SUMS) {
            let right = self.product()?;
            left = self.binary(operator, position, left, right)?;
        }
        Ok(left)
    }

    fn product(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.signed()?;
        while let Some((operator, position)) = self.take_operator(&PRODUCTS) {
            let right = self.signed()?;
            left = self.binary(operator, position, left, right)?;
        }
        Ok(left)
    }

    fn signed(&mut self) -> Result<Expr, ExprError> {
        let Some(position) = self.take_symbol("-") else {
            return self.primary();
        };
        let operand = self.nested(Self::signed)?;
        Ok(Expr {
            kind: ExprKind::Negate(Box::new(operand)),
            position,
        })
    }

    fn primary(&mut self) -> Result<Expr, ExprError> {
        let token = self.tokens.next().ok_or(ExprError::UnexpectedEnd)?;
        let position = token.position;
        let kind = match token.kind {
            TokenKind::Number(number) => ExprKind::Literal(self.quantity(number)?),
            TokenKind::Date(date) => ExprKind::Literal(Value::Date(date)),
            TokenKind::Time(time) => ExprKind::Literal(Value::Time(time)),
            TokenKind::Text(text) => ExprKind::Literal(Value::Text(text)),
            TokenKind::Word(word) => self.word(word, position)?,
            TokenKind::Symbol("(") => {
                let inner = self.nested(Self::disjunction)?;
                self.expect_symbol(")")?;
                return Ok(inner);
            }
            TokenKind::Symbol(_) => return Err(unexpected(&token)),
        };
        Ok(Expr { kind, position })
    }

    /// Reads the unit after a number, if there is one: `120 EUR/year`.
    fn quantity(&mut self, number: Decimal) -> Result<Value, ExprError> {
        let Some(mut unit) = self.take_unit() else {
            return Ok(Value::number(number));
        };
        while self.divisor_unit_follows() {
            self.expect_symbol("/")?;
            let divisor = self.take_unit().ok_or(ExprError::UnexpectedEnd)?;
            unit = unit.divide(&divisor).ok_or(ExprError::Overflow)?;
        }
        Ok(Value::Quantity(number, unit))
    }

    fn take_unit(&mut self) -> Option<Unit> {
        let TokenKind::Word(word) = &self.tokens.peek()?.kind else {
            return None;
        };
        let unit = Unit::from_symbol(word)?;
        self.tokens.next();
        Some(unit)
    }

    /// Distinguishes `120 EUR/year` from `120 EUR / year(...)` and `120 EUR / 2`.
    fn divisor_unit_follows(&self) -> bool {
        // Cloning the iterator is cheap enough here: expressions are short.
        let mut ahead = self.tokens.clone().map(|token| token.kind);
        let slash = ahead.next() == Some(TokenKind::Symbol("/"));
        let unit = matches!(ahead.next(), Some(TokenKind::Word(word)) if Unit::from_symbol(&word).is_some());
        let call = ahead.next() == Some(TokenKind::Symbol("("));
        slash && unit && !call
    }

    fn word(&mut self, word: String, position: usize) -> Result<ExprKind, ExprError> {
        match word.as_str() {
            "true" => return Ok(ExprKind::Literal(Value::Bool(true))),
            "false" => return Ok(ExprKind::Literal(Value::Bool(false))),
            _ => {}
        }
        if self.take_symbol("(").is_none() {
            if RESERVED_WORDS.contains(&word.as_str()) {
                return Err(ExprError::UnexpectedToken {
                    found: word,
                    position,
                });
            }
            return Ok(ExprKind::Name(word));
        }
        match word.as_str() {
            "is_set" => {
                let name = self.name()?;
                self.expect_symbol(")")?;
                Ok(ExprKind::IsSet(name))
            }
            "count" => self.nested(Self::count_arguments),
            "sum" => self.nested(Self::sum_arguments),
            "lookup" => self.nested(Self::lookup_arguments),
            "months_of" => {
                let [year] = self.exactly("months_of")?;
                Ok(ExprKind::MonthsOf(Box::new(year)))
            }
            "monthly_share" => {
                let arguments = self.exactly("monthly_share")?;
                Ok(ExprKind::MonthlyShare(Box::new(arguments)))
            }
            "if" => self.nested(Self::if_arguments),
            "date_add" => self.nested(Self::date_add_arguments),
            _ => self.call(word, position),
        }
    }

    /// Reads a plain name, as `count` and `lookup` take in first place.
    fn name(&mut self) -> Result<String, ExprError> {
        let token = self.tokens.next().ok_or(ExprError::UnexpectedEnd)?;
        match token.kind {
            TokenKind::Word(word) if !RESERVED_WORDS.contains(&word.as_str()) => Ok(word),
            TokenKind::Word(_)
            | TokenKind::Number(_)
            | TokenKind::Date(_)
            | TokenKind::Time(_)
            | TokenKind::Text(_)
            | TokenKind::Symbol(_) => Err(unexpected(&token)),
        }
    }

    fn list_and_body(&mut self) -> Result<(String, Box<Expr>), ExprError> {
        let list = self.name()?;
        self.expect_symbol(",")?;
        let body = self.disjunction()?;
        self.expect_symbol(")")?;
        Ok((list, Box::new(body)))
    }

    fn count_arguments(&mut self) -> Result<ExprKind, ExprError> {
        let (list, condition) = self.list_and_body()?;
        Ok(ExprKind::Count { list, condition })
    }

    fn sum_arguments(&mut self) -> Result<ExprKind, ExprError> {
        let (list, term) = self.list_and_body()?;
        Ok(ExprKind::Sum {
            list,
            term,
            unit: OnceLock::new(),
        })
    }

    fn lookup_arguments(&mut self) -> Result<ExprKind, ExprError> {
        let table = self.name()?;
        self.expect_symbol(",")?;
        let keys = self.arguments()?;
        Ok(ExprKind::Lookup { table, keys })
    }

    /// Reads exactly `N` arguments.
    fn exactly<const N: usize>(&mut self, function: &str) -> Result<[Expr; N], ExprError> {
        let arguments = self.nested(Self::arguments)?;
        let found = arguments.len();
        <[Expr; N]>::try_from(arguments).map_err(|_| ExprError::ArgumentCount {
            function: function.to_owned(),
            expected: N,
            found,
        })
    }

    fn if_arguments(&mut self) -> Result<ExprKind, ExprError> {
        let condition = self.disjunction()?;
        self.expect_symbol(",")?;
        let then = self.disjunction()?;
        self.expect_symbol(",")?;
        let otherwise = self.disjunction()?;
        self.expect_symbol(")")?;
        Ok(ExprKind::If {
            condition: Box::new(condition),
            then: Box::new(then),
            otherwise: Box::new(otherwise),
        })
    }

    fn date_add_arguments(&mut self) -> Result<ExprKind, ExprError> {
        let date = self.disjunction()?;
        self.expect_symbol(",")?;
        let amount = self.disjunction()?;
        self.expect_symbol(",")?;
        let token = self.tokens.next().ok_or(ExprError::UnexpectedEnd)?;
        let unit = match &token.kind {
            TokenKind::Word(word) => DateUnit::from_symbol(word),
            TokenKind::Number(_)
            | TokenKind::Date(_)
            | TokenKind::Time(_)
            | TokenKind::Text(_)
            | TokenKind::Symbol(_) => None,
        };
        let unit = unit.ok_or_else(|| unexpected(&token))?;
        self.expect_symbol(")")?;
        Ok(ExprKind::DateAdd {
            date: Box::new(date),
            amount: Box::new(amount),
            unit,
        })
    }

    fn call(&mut self, word: String, position: usize) -> Result<ExprKind, ExprError> {
        let Some((name, function)) = function::find(&word) else {
            return Err(ExprError::UnknownFunction {
                name: word,
                position,
            });
        };
        match function {
            Function::Unary(function) => {
                let [operand] = self.exactly(name)?;
                Ok(ExprKind::CallUnary {
                    function,
                    operand: Box::new(operand),
                })
            }
            Function::Binary(function) => {
                let [first, second] = self.exactly(name)?;
                Ok(ExprKind::CallBinary {
                    function,
                    first: Box::new(first),
                    second: Box::new(second),
                })
            }
        }
    }

    /// Reads arguments up to and including the closing parenthesis.
    fn arguments(&mut self) -> Result<Vec<Expr>, ExprError> {
        if self.take_symbol(")").is_some() {
            return Ok(Vec::new());
        }
        let mut arguments = vec![self.disjunction()?];
        while self.take_symbol(",").is_some() {
            arguments.push(self.disjunction()?);
        }
        self.expect_symbol(")")?;
        Ok(arguments)
    }

    fn binary(
        &mut self,
        operator: BinaryOperator,
        position: usize,
        left: Expr,
        right: Expr,
    ) -> Result<Expr, ExprError> {
        self.remaining_operators = self
            .remaining_operators
            .checked_sub(1)
            .ok_or(ExprError::TooManyOperators { max: MAX_OPERATORS })?;
        Ok(Expr {
            kind: ExprKind::Binary {
                operator,
                left: Box::new(left),
                right: Box::new(right),
            },
            position,
        })
    }

    fn nested<T>(
        &mut self,
        parse: impl FnOnce(&mut Self) -> Result<T, ExprError>,
    ) -> Result<T, ExprError> {
        let outer = self.remaining_depth;
        self.remaining_depth = outer
            .checked_sub(1)
            .ok_or(ExprError::TooDeep { max: MAX_DEPTH })?;
        let result = parse(self);
        self.remaining_depth = outer;
        result
    }

    fn take_word(&mut self, expected: &str) -> Option<usize> {
        let token = self
            .tokens
            .next_if(|token| matches!(&token.kind, TokenKind::Word(word) if word == expected))?;
        Some(token.position)
    }

    fn take_symbol(&mut self, expected: &'static str) -> Option<usize> {
        let token = self
            .tokens
            .next_if(|token| token.kind == TokenKind::Symbol(expected))?;
        Some(token.position)
    }

    fn take_operator(
        &mut self,
        operators: &[(&'static str, BinaryOperator)],
    ) -> Option<(BinaryOperator, usize)> {
        for (symbol, operator) in operators {
            if let Some(position) = self.take_symbol(symbol) {
                return Some((*operator, position));
            }
        }
        None
    }

    fn expect_symbol(&mut self, expected: &'static str) -> Result<(), ExprError> {
        let token = self.tokens.next().ok_or(ExprError::UnexpectedEnd)?;
        if token.kind == TokenKind::Symbol(expected) {
            Ok(())
        } else {
            Err(unexpected(&token))
        }
    }
}
