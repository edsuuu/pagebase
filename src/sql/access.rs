//! Escolhe entre varrer a tabela e procurar em um índice.
//!
//! O índice só diminui o que é lido. O filtro e o `ON` inteiros são aplicados de novo em cada linha,
//! então uma escolha ruim custa tempo e nunca muda o resultado.
//!
//! Uma condição serve ao índice quando compara a primeira coluna dele com um valor do mesmo tipo,
//! ligada às outras por `AND`. O valor é fixo, no `WHERE`, ou vem da linha já lida, no `ON`. `INTEGER`
//! vira `REAL` para uma coluna `REAL`. O contrário não acontece: em `id < 5.5` a coluna é que seria
//! convertida, e chaves de tipos diferentes não se comparam.

use super::ast::Comparison;
use super::binder::ScopeColumn;
use super::catalog::{Index, Table};
use super::expression::Expression;
use crate::value::{Type, Value, encode_key, key_after};

pub enum Access {
    Full,
    Index(IndexRange),
    /// Só na tabela de dentro de uma junção: cada linha de fora procura no índice o valor que ela tem
    /// na coluna `outer`.
    Lookup {
        index: usize,
        outer: usize,
    },
}

/// As chaves do índice de `start` até antes de `end`.
pub struct IndexRange {
    /// Posição em `Table::indexes`.
    pub index: usize,
    pub start: Vec<u8>,
    pub end: Vec<u8>,
    pub is_equality: bool,
}

/// Procura no `ON` uma igualdade entre a primeira coluna de um índice da tabela nova, cujas colunas
/// começam em `offset`, e uma coluna das tabelas anteriores. Entre várias, prefere índice único.
pub fn choose_lookup(
    table: &Table,
    offset: usize,
    columns: &[ScopeColumn],
    condition: &Expression,
) -> Access {
    let mut equalities = Vec::new();
    collect_equalities(condition, &mut equalities);
    equalities
        .into_iter()
        .flat_map(|(left, right)| [(left, right), (right, left)])
        .filter(|&(inner, outer)| inner >= offset && outer < offset)
        .filter(|&(inner, outer)| {
            let (inner, outer) = (columns[inner].column_type, columns[outer].column_type);
            inner == outer || (inner == Type::Real && outer == Type::Integer)
        })
        .flat_map(|(inner, outer)| {
            table
                .indexes
                .iter()
                .enumerate()
                .filter(move |(_, index)| index.columns[0] == inner - offset)
                .map(move |(position, index)| (position, outer, index.is_unique))
        })
        .max_by_key(|&(_, _, is_unique)| is_unique)
        .map_or(Access::Full, |(index, outer, _)| Access::Lookup {
            index,
            outer,
        })
}

/// Pares de colunas que toda linha aceita pela condição tem iguais.
fn collect_equalities(condition: &Expression, equalities: &mut Vec<(usize, usize)>) {
    match condition {
        Expression::And(left, right) => {
            collect_equalities(left, equalities);
            collect_equalities(right, equalities);
        }
        Expression::Compare(Comparison::Equal, left, right) => {
            if let (Expression::Column(left), Expression::Column(right)) = (&**left, &**right) {
                equalities.push((*left, *right));
            }
        }
        _ => {}
    }
}

/// Entre os índices com alguma condição, prefere igualdade e, nela, índice único.
pub fn choose_access(table: &Table, filter: Option<&Expression>) -> Access {
    let mut conditions = Vec::new();
    if let Some(filter) = filter {
        collect_conditions(filter, &mut conditions);
    }
    table
        .indexes
        .iter()
        .enumerate()
        .filter_map(|(position, index)| index_range(table, position, index, &conditions))
        .max_by_key(|range| (range.is_equality, table.indexes[range.index].is_unique))
        .map_or(Access::Full, Access::Index)
}

/// Coluna, comparação e valor fixo de uma condição que toda linha do resultado cumpre.
type Condition = (usize, Comparison, Value);

fn collect_conditions(filter: &Expression, conditions: &mut Vec<Condition>) {
    match filter {
        Expression::And(left, right) => {
            collect_conditions(left, conditions);
            collect_conditions(right, conditions);
        }
        Expression::Compare(comparison, left, right) => {
            collect_comparison(*comparison, left, right, conditions);
        }
        Expression::Between { operand, low, high } => {
            collect_comparison(Comparison::GreaterOrEqual, operand, low, conditions);
            collect_comparison(Comparison::LessOrEqual, operand, high, conditions);
        }
        _ => {}
    }
}

/// Um lado é fixo se dá para calcular sem ler coluna nenhuma. Se a conta falha, a condição não vai
/// para o índice e a varredura mostra o erro, se houver linha.
fn collect_comparison(
    comparison: Comparison,
    left: &Expression,
    right: &Expression,
    conditions: &mut Vec<Condition>,
) {
    let (column, comparison, fixed) = match (left, right) {
        (Expression::Column(column), fixed) => (*column, comparison, fixed),
        (fixed, Expression::Column(column)) => (*column, mirrored(comparison), fixed),
        _ => return,
    };
    if let Ok(value) = fixed.evaluate(&[]) {
        conditions.push((column, comparison, value));
    }
}

/// `5 > id` é `id < 5`.
fn mirrored(comparison: Comparison) -> Comparison {
    match comparison {
        Comparison::Less => Comparison::Greater,
        Comparison::LessOrEqual => Comparison::GreaterOrEqual,
        Comparison::Greater => Comparison::Less,
        Comparison::GreaterOrEqual => Comparison::LessOrEqual,
        Comparison::Equal | Comparison::NotEqual => comparison,
    }
}

/// A faixa em que todas as condições sobre a primeira coluna do índice valem juntas.
fn index_range(
    table: &Table,
    position: usize,
    index: &Index,
    conditions: &[Condition],
) -> Option<IndexRange> {
    let column = index.columns[0];
    let column_type = table.columns[column].column_type;
    let mut range = IndexRange {
        index: position,
        start: Vec::new(),
        // Os NULL ficam no fim do índice e nenhuma comparação os aceita.
        end: encode_key(&[Value::Null]),
        is_equality: false,
    };
    let mut is_useful = false;
    for (condition_column, comparison, value) in conditions {
        if *condition_column != column {
            continue;
        }
        let value = match value {
            Value::Integer(number) if column_type == Type::Real => Value::Real(*number as f64),
            value => value.clone(),
        };
        if value.value_type() != Some(column_type) || *comparison == Comparison::NotEqual {
            continue;
        }
        is_useful = true;
        range.is_equality |= *comparison == Comparison::Equal;
        let first = encode_key(&[value]);
        let after = key_after(&first);
        let (start, end) = match comparison {
            Comparison::Less => (None, Some(first)),
            Comparison::LessOrEqual => (None, Some(after)),
            Comparison::Greater => (Some(after), None),
            Comparison::GreaterOrEqual => (Some(first), None),
            Comparison::Equal | Comparison::NotEqual => (Some(first), Some(after)),
        };
        range.start = range.start.max(start.unwrap_or_default());
        range.end = end.map_or(range.end.clone(), |end| range.end.min(end));
    }
    is_useful.then_some(range)
}
