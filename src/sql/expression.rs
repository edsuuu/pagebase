//! Conta e comparação sobre uma linha, com a lógica de três valores do SQL.
//!
//! As expressões daqui já passaram pelo `binder`: coluna é posição e os tipos combinam. Um valor de
//! tipo inesperado só aparece se o arquivo foi adulterado, e vira erro interno, nunca pânico.
//!
//! `NULL` é "não sei": conta e comparação com ele dão `NULL`. `AND` e `OR` só dão `NULL` quando o
//! outro lado não decide sozinho. `REAL` é sempre finito: resultado infinito ou não numérico é erro.
//!
//! Agregada não se calcula sobre uma linha: o `planner` troca cada uma pela coluna em que o grupo a
//! entrega, antes de qualquer conta.

use std::cmp::Ordering;

use super::ast::{AggregateFunction, Arithmetic, Comparison};
use crate::error::{
    DIVISION_BY_ZERO, Error, INTERNAL_ERROR, INVALID_ESCAPE, NUMBER_OUT_OF_RANGE, Result,
};
use crate::value::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Expression {
    Literal(Value),
    Column(usize),
    /// A conversão implícita de `INTEGER`, quando o resultado tem de ser guardado como `REAL`. Conta
    /// e comparação misturam os dois sem precisar dela.
    ToReal(Box<Expression>),
    Not(Box<Expression>),
    Negate(Box<Expression>),
    IsNull(Box<Expression>),
    Or(Box<Expression>, Box<Expression>),
    And(Box<Expression>, Box<Expression>),
    Compare(Comparison, Box<Expression>, Box<Expression>),
    Like(Box<Expression>, Box<Expression>),
    Concatenate(Box<Expression>, Box<Expression>),
    Calculate(Arithmetic, Box<Expression>, Box<Expression>),
    Between {
        operand: Box<Expression>,
        low: Box<Expression>,
        high: Box<Expression>,
    },
    In {
        operand: Box<Expression>,
        list: Vec<Expression>,
    },
    Coalesce(Vec<Expression>),
    Length(Box<Expression>),
    Absolute(Box<Expression>),
    Aggregate(Box<Aggregate>),
}

/// Sem argumento, é `COUNT(*)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Aggregate {
    pub function: AggregateFunction,
    pub argument: Option<Expression>,
}

impl Expression {
    /// As expressões logo abaixo desta.
    pub fn children_mut(&mut self) -> Vec<&mut Expression> {
        match self {
            Expression::Literal(_) | Expression::Column(_) => Vec::new(),
            Expression::ToReal(operand)
            | Expression::Not(operand)
            | Expression::Negate(operand)
            | Expression::IsNull(operand)
            | Expression::Length(operand)
            | Expression::Absolute(operand) => vec![operand],
            Expression::Or(left, right)
            | Expression::And(left, right)
            | Expression::Like(left, right)
            | Expression::Concatenate(left, right)
            | Expression::Compare(_, left, right)
            | Expression::Calculate(_, left, right) => vec![left, right],
            Expression::Between { operand, low, high } => vec![operand, low, high],
            Expression::In { operand, list } => {
                std::iter::once(&mut **operand).chain(list).collect()
            }
            Expression::Coalesce(arguments) => arguments.iter_mut().collect(),
            Expression::Aggregate(aggregate) => aggregate.argument.iter_mut().collect(),
        }
    }

    pub fn has_aggregate(&mut self) -> bool {
        matches!(self, Expression::Aggregate(_))
            || self
                .children_mut()
                .into_iter()
                .any(Expression::has_aggregate)
    }

    pub fn evaluate(&self, row: &[Value]) -> Result<Value> {
        match self {
            Expression::Literal(value) => Ok(value.clone()),
            Expression::Column(position) => row.get(*position).cloned().ok_or_else(unexpected),
            Expression::ToReal(operand) => Ok(match operand.evaluate(row)? {
                Value::Integer(number) => Value::Real(number as f64),
                other => other,
            }),
            Expression::Not(operand) => Ok(from_truth(operand.truth(row)?.map(|truth| !truth))),
            Expression::Negate(operand) => negate(operand.evaluate(row)?),
            Expression::IsNull(operand) => {
                Ok(Value::Boolean(operand.evaluate(row)? == Value::Null))
            }
            Expression::Or(left, right) => match left.truth(row)? {
                Some(true) => Ok(Value::Boolean(true)),
                left => Ok(from_truth(or(left, right.truth(row)?))),
            },
            Expression::And(left, right) => match left.truth(row)? {
                Some(false) => Ok(Value::Boolean(false)),
                left => Ok(from_truth(and(left, right.truth(row)?))),
            },
            Expression::Compare(comparison, left, right) => {
                let truth = compare(*comparison, &left.evaluate(row)?, &right.evaluate(row)?)?;
                Ok(from_truth(truth))
            }
            Expression::Like(text, pattern) => {
                match (text.evaluate(row)?, pattern.evaluate(row)?) {
                    (Value::Null, _) | (_, Value::Null) => Ok(Value::Null),
                    (Value::Text(text), Value::Text(pattern)) => {
                        Ok(Value::Boolean(is_like(&text, &pattern)?))
                    }
                    _ => Err(unexpected()),
                }
            }
            Expression::Concatenate(left, right) => {
                match (left.evaluate(row)?, right.evaluate(row)?) {
                    (Value::Null, _) | (_, Value::Null) => Ok(Value::Null),
                    (Value::Text(left), Value::Text(right)) => Ok(Value::Text(left + &right)),
                    _ => Err(unexpected()),
                }
            }
            Expression::Calculate(arithmetic, left, right) => {
                calculate(*arithmetic, left.evaluate(row)?, right.evaluate(row)?)
            }
            Expression::Between { operand, low, high } => {
                let operand = operand.evaluate(row)?;
                let low = compare(Comparison::GreaterOrEqual, &operand, &low.evaluate(row)?)?;
                let high = compare(Comparison::LessOrEqual, &operand, &high.evaluate(row)?)?;
                Ok(from_truth(and(low, high)))
            }
            Expression::In { operand, list } => {
                let operand = operand.evaluate(row)?;
                let mut truth = Some(false);
                for item in list {
                    truth = or(
                        truth,
                        compare(Comparison::Equal, &operand, &item.evaluate(row)?)?,
                    );
                    if truth == Some(true) {
                        break;
                    }
                }
                Ok(from_truth(truth))
            }
            Expression::Coalesce(arguments) => {
                for argument in arguments {
                    let value = argument.evaluate(row)?;
                    if value != Value::Null {
                        return Ok(value);
                    }
                }
                Ok(Value::Null)
            }
            Expression::Length(operand) => match operand.evaluate(row)? {
                Value::Null => Ok(Value::Null),
                Value::Text(text) => Ok(Value::Integer(text.chars().count() as i64)),
                _ => Err(unexpected()),
            },
            Expression::Absolute(operand) => match operand.evaluate(row)? {
                Value::Integer(number) if number < 0 => negate(Value::Integer(number)),
                Value::Real(number) => Ok(Value::Real(number.abs())),
                other => Ok(other),
            },
            Expression::Aggregate(_) => Err(unexpected()),
        }
    }

    /// `None` é o `NULL`. Uma linha passa por um filtro só com `Some(true)`.
    pub fn truth(&self, row: &[Value]) -> Result<Option<bool>> {
        match self.evaluate(row)? {
            Value::Null => Ok(None),
            Value::Boolean(truth) => Ok(Some(truth)),
            _ => Err(unexpected()),
        }
    }
}

fn unexpected() -> Error {
    Error::new(
        INTERNAL_ERROR,
        "a expressão recebeu um valor de tipo inesperado",
    )
}

fn from_truth(truth: Option<bool>) -> Value {
    truth.map_or(Value::Null, Value::Boolean)
}

fn and(left: Option<bool>, right: Option<bool>) -> Option<bool> {
    match (left, right) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn or(left: Option<bool>, right: Option<bool>) -> Option<bool> {
    match (left, right) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

fn compare(comparison: Comparison, left: &Value, right: &Value) -> Result<Option<bool>> {
    let ordering = match (left, right) {
        (Value::Null, _) | (_, Value::Null) => return Ok(None),
        (Value::Boolean(left), Value::Boolean(right)) => Some(left.cmp(right)),
        (Value::Integer(left), Value::Integer(right)) => Some(left.cmp(right)),
        (Value::Real(left), Value::Real(right)) => left.partial_cmp(right),
        (Value::Integer(left), Value::Real(right)) => (*left as f64).partial_cmp(right),
        (Value::Real(left), Value::Integer(right)) => left.partial_cmp(&(*right as f64)),
        (Value::Text(left), Value::Text(right)) => Some(left.cmp(right)),
        _ => None,
    };
    let ordering = ordering.ok_or_else(unexpected)?;
    Ok(Some(match comparison {
        Comparison::Equal => ordering == Ordering::Equal,
        Comparison::NotEqual => ordering != Ordering::Equal,
        Comparison::Less => ordering == Ordering::Less,
        Comparison::LessOrEqual => ordering != Ordering::Greater,
        Comparison::Greater => ordering == Ordering::Greater,
        Comparison::GreaterOrEqual => ordering != Ordering::Less,
    }))
}

fn negate(value: Value) -> Result<Value> {
    match value {
        Value::Null => Ok(Value::Null),
        Value::Integer(number) => integer(number.checked_neg()),
        Value::Real(number) => Ok(Value::Real(-number)),
        _ => Err(unexpected()),
    }
}

fn calculate(arithmetic: Arithmetic, left: Value, right: Value) -> Result<Value> {
    let (left, right) = match (left, right) {
        (Value::Null, _) | (_, Value::Null) => return Ok(Value::Null),
        (Value::Integer(left), Value::Integer(right)) => {
            return calculate_integer(arithmetic, left, right);
        }
        (Value::Real(left), Value::Real(right)) => (left, right),
        (Value::Integer(left), Value::Real(right)) => (left as f64, right),
        (Value::Real(left), Value::Integer(right)) => (left, right as f64),
        _ => return Err(unexpected()),
    };
    let result = match arithmetic {
        Arithmetic::Add => left + right,
        Arithmetic::Subtract => left - right,
        Arithmetic::Multiply => left * right,
        Arithmetic::Divide if right == 0.0 => return Err(division_by_zero()),
        Arithmetic::Divide => left / right,
        Arithmetic::Remainder => return Err(unexpected()),
    };
    if !result.is_finite() {
        return Err(Error::new(
            NUMBER_OUT_OF_RANGE,
            "o resultado não cabe em REAL",
        ));
    }
    Ok(Value::Real(result))
}

fn calculate_integer(arithmetic: Arithmetic, left: i64, right: i64) -> Result<Value> {
    integer(match arithmetic {
        Arithmetic::Add => left.checked_add(right),
        Arithmetic::Subtract => left.checked_sub(right),
        Arithmetic::Multiply => left.checked_mul(right),
        Arithmetic::Divide | Arithmetic::Remainder if right == 0 => return Err(division_by_zero()),
        Arithmetic::Divide => left.checked_div(right),
        // O resto de MIN por -1 é zero, embora a divisão estoure.
        Arithmetic::Remainder => Some(left.wrapping_rem(right)),
    })
}

fn integer(result: Option<i64>) -> Result<Value> {
    result.map(Value::Integer).ok_or_else(|| {
        Error::new(
            NUMBER_OUT_OF_RANGE,
            "o resultado não cabe em INTEGER de 64 bits",
        )
    })
}

fn division_by_zero() -> Error {
    Error::new(DIVISION_BY_ZERO, "divisão por zero")
}

enum PatternItem {
    AnyText,
    AnyCharacter,
    Exactly(char),
}

/// `%` é qualquer texto, `_` um caractere e `\` tira o sentido especial do próximo.
///
/// Quando um caractere não casa, o último `%` engole um a mais e a comparação volta para depois dele.
/// ponytail: no pior caso é texto vezes padrão; um texto guardado tem no máximo 1000 bytes.
fn is_like(text: &str, pattern: &str) -> Result<bool> {
    let text: Vec<char> = text.chars().collect();
    let pattern = read_pattern(pattern)?;
    let (mut text_index, mut pattern_index) = (0, 0);
    let mut last_any: Option<(usize, usize)> = None;
    while text_index < text.len() {
        match pattern.get(pattern_index) {
            Some(PatternItem::AnyText) => {
                pattern_index += 1;
                last_any = Some((text_index, pattern_index));
                continue;
            }
            Some(PatternItem::AnyCharacter) => {
                text_index += 1;
                pattern_index += 1;
                continue;
            }
            Some(PatternItem::Exactly(character)) if *character == text[text_index] => {
                text_index += 1;
                pattern_index += 1;
                continue;
            }
            _ => {}
        }
        let Some((swallowed, after_any)) = last_any else {
            return Ok(false);
        };
        text_index = swallowed + 1;
        pattern_index = after_any;
        last_any = Some((text_index, after_any));
    }
    Ok(pattern[pattern_index..]
        .iter()
        .all(|item| matches!(item, PatternItem::AnyText)))
}

fn read_pattern(pattern: &str) -> Result<Vec<PatternItem>> {
    let mut items = Vec::new();
    let mut characters = pattern.chars();
    while let Some(character) = characters.next() {
        items.push(match character {
            '%' => PatternItem::AnyText,
            '_' => PatternItem::AnyCharacter,
            '\\' => PatternItem::Exactly(characters.next().ok_or_else(|| {
                Error::new(INVALID_ESCAPE, "o padrão do LIKE não pode terminar em \\")
            })?),
            other => PatternItem::Exactly(other),
        });
    }
    Ok(items)
}
