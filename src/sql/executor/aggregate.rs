//! Junta as linhas em grupos e calcula as agregadas de cada um.
//!
//! A linha que sai traz os valores do `GROUP BY` e, depois, o de cada agregada. Na memória ficam os
//! grupos, não as linhas. `NULL` não entra em agregada nenhuma, e sem valor só `COUNT` não dá `NULL`.
//!
//! A soma de `INTEGER` é feita em 128 bits: estoura só se o total não couber em 64, em qualquer ordem
//! das linhas. A de `REAL` é compensada (Neumaier), como a do SQLite: o que cada parcela perde no
//! arredondamento é somado à parte, então a ordem das linhas, que muda com o índice, quase não pesa.

use std::collections::BTreeMap;
use std::slice;

use super::query::{Row, Rows};
use crate::error::{Error, NUMBER_OUT_OF_RANGE, Result};
use crate::sql::ast::AggregateFunction;
use crate::sql::planner::Aggregation;
use crate::value::{Value, encode_key};

/// O que já se sabe de uma agregada em um grupo.
#[derive(Clone, Default)]
struct State {
    count: i64,
    integer_sum: i128,
    /// `Some` quando a soma é de `REAL`.
    real_sum: Option<RealSum>,
    /// O menor ou o maior até aqui.
    extreme: Option<Value>,
}

#[derive(Clone, Copy, Default)]
struct RealSum {
    total: f64,
    /// O que os arredondamentos de `total` deixaram para trás.
    lost: f64,
}

impl RealSum {
    fn add(&mut self, number: f64) {
        let total = self.total + number;
        self.lost += if self.total.abs() > number.abs() {
            (self.total - total) + number
        } else {
            (number - total) + self.total
        };
        self.total = total;
    }

    fn value(self) -> f64 {
        self.total + self.lost
    }
}

impl State {
    fn add(&mut self, function: AggregateFunction, value: Value) {
        if value == Value::Null {
            return;
        }
        self.count += 1;
        match function {
            AggregateFunction::Count => {}
            AggregateFunction::Sum | AggregateFunction::Average => match value {
                Value::Integer(number) => self.integer_sum += i128::from(number),
                Value::Real(number) => self.real_sum.get_or_insert_default().add(number),
                _ => {}
            },
            AggregateFunction::Minimum | AggregateFunction::Maximum => {
                let key = |value| encode_key(slice::from_ref(value));
                let is_better = self.extreme.as_ref().is_none_or(|extreme| {
                    if function == AggregateFunction::Minimum {
                        key(&value) < key(extreme)
                    } else {
                        key(&value) > key(extreme)
                    }
                });
                if is_better {
                    self.extreme = Some(value);
                }
            }
        }
    }

    fn finish(self, function: AggregateFunction) -> Result<Value> {
        match function {
            AggregateFunction::Count => Ok(Value::Integer(self.count)),
            AggregateFunction::Minimum | AggregateFunction::Maximum => {
                Ok(self.extreme.unwrap_or(Value::Null))
            }
            _ if self.count == 0 => Ok(Value::Null),
            AggregateFunction::Sum => match self.real_sum {
                Some(sum) => real(sum.value()),
                None => i64::try_from(self.integer_sum)
                    .map(Value::Integer)
                    .map_err(|_| out_of_range("INTEGER de 64 bits")),
            },
            AggregateFunction::Average => {
                let sum = self
                    .real_sum
                    .map_or(self.integer_sum as f64, RealSum::value);
                real(sum / self.count as f64)
            }
        }
    }
}

/// Uma linha por grupo que passa no `HAVING`, na ordem das chaves.
pub fn aggregate(rows: Rows, aggregation: &Aggregation) -> Result<Vec<Row>> {
    let empty = vec![State::default(); aggregation.aggregates.len()];
    let mut groups: BTreeMap<Vec<u8>, (Vec<Value>, Vec<State>)> = BTreeMap::new();
    if aggregation.keys.is_empty() {
        groups.insert(Vec::new(), (Vec::new(), empty.clone()));
    }
    for row in rows {
        let (_, row) = row?;
        let values = aggregation
            .keys
            .iter()
            .map(|key| key.evaluate(&row))
            .collect::<Result<Vec<_>>>()?;
        let (_, states) = groups
            .entry(encode_key(&values))
            .or_insert_with(|| (values, empty.clone()));
        for (state, aggregate) in states.iter_mut().zip(&aggregation.aggregates) {
            let value = match &aggregate.argument {
                Some(argument) => argument.evaluate(&row)?,
                // `COUNT(*)` conta a linha, com qualquer valor.
                None => Value::Boolean(true),
            };
            state.add(aggregate.function, value);
        }
    }

    let mut finished = Vec::new();
    for (mut row, states) in groups.into_values() {
        for (state, aggregate) in states.into_iter().zip(&aggregation.aggregates) {
            row.push(state.finish(aggregate.function)?);
        }
        let is_wanted = match &aggregation.having {
            Some(having) => having.truth(&row)? == Some(true),
            None => true,
        };
        if is_wanted {
            finished.push((0, row));
        }
    }
    Ok(finished)
}

fn real(number: f64) -> Result<Value> {
    if !number.is_finite() {
        return Err(out_of_range("REAL"));
    }
    Ok(Value::Real(number))
}

fn out_of_range(type_name: &str) -> Error {
    Error::new(
        NUMBER_OUT_OF_RANGE,
        format!("o resultado da agregação não cabe em {type_name}"),
    )
}
