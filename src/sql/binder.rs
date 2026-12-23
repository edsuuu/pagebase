//! Troca nomes por posições e confere os tipos antes de qualquer linha ser lida.
//!
//! A tipagem é estrita: a única conversão implícita é de `INTEGER` para `REAL`. O `NULL` escrito não
//! tem tipo (`None`) e serve no lugar de qualquer um.

use super::ast::{self, AggregateFunction, Arithmetic, BinaryOperator, Function};
use super::catalog::{CATALOG_COLUMNS, CATALOG_TABLE, Table};
use super::expression::{Aggregate, Expression};
use crate::error::{
    AMBIGUOUS_COLUMN, Error, GROUPING_ERROR, Result, TYPE_MISMATCH, UNDEFINED_COLUMN,
    UNDEFINED_FUNCTION, UNDEFINED_TABLE,
};
use crate::value::Type;

/// Uma expressão pronta para calcular e o tipo do resultado.
#[derive(Debug, Clone, PartialEq)]
pub struct Typed {
    pub expression: Expression,
    pub value_type: Option<Type>,
}

impl Typed {
    fn new(expression: Expression, value_type: impl Into<Option<Type>>) -> Typed {
        Typed {
            expression,
            value_type: value_type.into(),
        }
    }

    fn fits(&self, wanted: Type) -> bool {
        self.value_type.is_none_or(|found| found == wanted)
    }

    fn is_number(&self) -> bool {
        self.fits(Type::Integer) || self.fits(Type::Real)
    }

    fn type_name(&self) -> String {
        self.value_type
            .map_or_else(|| "NULL".to_owned(), |found| found.to_string())
    }

    fn boxed(self) -> Box<Expression> {
        Box::new(self.expression)
    }

    /// Prepara o valor para uma coluna ou um resultado do tipo `wanted`; `place` vai na mensagem.
    pub fn convert(self, wanted: Type, place: &str) -> Result<Expression> {
        if self.fits(wanted) {
            return Ok(self.expression);
        }
        if wanted == Type::Real && self.fits(Type::Integer) {
            return Ok(Expression::ToReal(self.boxed()));
        }
        Err(Error::new(
            TYPE_MISMATCH,
            format!("{place} é {wanted} e o valor é {}", self.type_name()),
        ))
    }
}

#[derive(Debug, Clone)]
pub struct ScopeColumn {
    /// O apelido da tabela no `FROM` ou, sem apelido, o nome dela.
    pub table: String,
    pub name: String,
    pub column_type: Type,
}

/// As colunas que uma expressão enxerga, na ordem em que a linha as traz.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub columns: Vec<ScopeColumn>,
    /// Verdade só na lista do `SELECT`, no `HAVING` e no `ORDER BY`.
    pub accepts_aggregates: bool,
}

impl Scope {
    pub fn of_table(table: &Table, alias: Option<&str>) -> Scope {
        let columns = table.columns.iter().map(|column| ScopeColumn {
            table: alias.unwrap_or(&table.name).to_owned(),
            name: column.name.clone(),
            column_type: column.column_type,
        });
        Scope {
            columns: columns.collect(),
            accepts_aggregates: false,
        }
    }

    pub fn of_catalog(alias: Option<&str>) -> Scope {
        let columns = CATALOG_COLUMNS.iter().map(|name| ScopeColumn {
            table: alias.unwrap_or(CATALOG_TABLE).to_owned(),
            name: (*name).to_owned(),
            column_type: Type::Text,
        });
        Scope {
            columns: columns.collect(),
            accepts_aggregates: false,
        }
    }

    pub fn column(&self, table: Option<&str>, name: &str) -> Result<Typed> {
        if let Some(table) = table
            && !self.columns.iter().any(|column| column.table == table)
        {
            return Err(undefined_table(table));
        }
        let mut found = self.columns.iter().enumerate().filter(|(_, column)| {
            column.name == name && table.is_none_or(|table| column.table == table)
        });
        let Some((position, column)) = found.next() else {
            return Err(Error::new(
                UNDEFINED_COLUMN,
                format!("a coluna \"{name}\" não existe"),
            ));
        };
        if found.next().is_some() {
            return Err(Error::new(
                AMBIGUOUS_COLUMN,
                format!("a coluna \"{name}\" existe em mais de uma tabela"),
            ));
        }
        Ok(Typed::new(Expression::Column(position), column.column_type))
    }

    /// Para `WHERE`: a condição tem de ser `BOOLEAN`.
    pub fn bind_condition(&self, source: &ast::Expression, place: &str) -> Result<Expression> {
        self.bind(source)?.convert(Type::Boolean, place)
    }

    pub fn bind(&self, source: &ast::Expression) -> Result<Typed> {
        match source {
            ast::Expression::Literal(value) => Ok(Typed::new(
                Expression::Literal(value.clone()),
                value.value_type(),
            )),
            ast::Expression::Column { table, name } => self.column(table.as_deref(), name),
            ast::Expression::Not(operand) => {
                let operand = self.bind_condition(operand, "o operando de NOT")?;
                Ok(Typed::new(
                    Expression::Not(Box::new(operand)),
                    Type::Boolean,
                ))
            }
            ast::Expression::Negate(operand) => {
                let operand = self.bind(operand)?;
                if !operand.is_number() {
                    return Err(undefined("o operador -", &[&operand]));
                }
                let value_type = operand.value_type;
                Ok(Typed::new(Expression::Negate(operand.boxed()), value_type))
            }
            ast::Expression::IsNull(operand) => Ok(Typed::new(
                Expression::IsNull(self.bind(operand)?.boxed()),
                Type::Boolean,
            )),
            ast::Expression::Binary {
                operator,
                left,
                right,
            } => self.bind_binary(*operator, left, right),
            ast::Expression::Between { operand, low, high } => {
                let operand = self.bind(operand)?;
                let (low, high) = (self.bind(low)?, self.bind(high)?);
                require_comparable(&operand, &low)?;
                require_comparable(&operand, &high)?;
                let between = Expression::Between {
                    operand: operand.boxed(),
                    low: low.boxed(),
                    high: high.boxed(),
                };
                Ok(Typed::new(between, Type::Boolean))
            }
            ast::Expression::In { operand, list } => {
                let operand = self.bind(operand)?;
                let mut items = Vec::with_capacity(list.len());
                for item in list {
                    let item = self.bind(item)?;
                    require_comparable(&operand, &item)?;
                    items.push(item.expression);
                }
                let membership = Expression::In {
                    operand: operand.boxed(),
                    list: items,
                };
                Ok(Typed::new(membership, Type::Boolean))
            }
            ast::Expression::Call {
                function,
                arguments,
            } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.bind(argument))
                    .collect::<Result<Vec<_>>>()?;
                bind_call(*function, arguments)
            }
            ast::Expression::Aggregate { function, argument } => {
                if !self.accepts_aggregates {
                    return Err(Error::new(
                        GROUPING_ERROR,
                        "função de agregação não é aceita aqui",
                    ));
                }
                let mut argument = argument
                    .as_deref()
                    .map(|argument| self.bind(argument))
                    .transpose()?;
                if argument
                    .as_mut()
                    .is_some_and(|argument| argument.expression.has_aggregate())
                {
                    return Err(Error::new(
                        GROUPING_ERROR,
                        "função de agregação não pode ficar dentro de outra",
                    ));
                }
                bind_aggregate(*function, argument)
            }
        }
    }

    fn bind_binary(
        &self,
        operator: BinaryOperator,
        left: &ast::Expression,
        right: &ast::Expression,
    ) -> Result<Typed> {
        if operator == BinaryOperator::And || operator == BinaryOperator::Or {
            let left = Box::new(self.bind_condition(left, "o operando de AND e OR")?);
            let right = Box::new(self.bind_condition(right, "o operando de AND e OR")?);
            let condition = match operator {
                BinaryOperator::And => Expression::And(left, right),
                _ => Expression::Or(left, right),
            };
            return Ok(Typed::new(condition, Type::Boolean));
        }

        let (left, right) = (self.bind(left)?, self.bind(right)?);
        let are_texts = left.fits(Type::Text) && right.fits(Type::Text);
        match operator {
            BinaryOperator::Compare(comparison) => {
                require_comparable(&left, &right)?;
                Ok(Typed::new(
                    Expression::Compare(comparison, left.boxed(), right.boxed()),
                    Type::Boolean,
                ))
            }
            BinaryOperator::Like if are_texts => Ok(Typed::new(
                Expression::Like(left.boxed(), right.boxed()),
                Type::Boolean,
            )),
            BinaryOperator::Concatenate if are_texts => Ok(Typed::new(
                Expression::Concatenate(left.boxed(), right.boxed()),
                Type::Text,
            )),
            BinaryOperator::Arithmetic(arithmetic) if left.is_number() && right.is_number() => {
                let value_type = if left.fits(Type::Integer) && right.fits(Type::Integer) {
                    Type::Integer
                } else {
                    Type::Real
                };
                if arithmetic == Arithmetic::Remainder && value_type == Type::Real {
                    return Err(undefined("o operador %", &[&left, &right]));
                }
                Ok(Typed::new(
                    Expression::Calculate(arithmetic, left.boxed(), right.boxed()),
                    value_type,
                ))
            }
            _ => Err(undefined("esse operador", &[&left, &right])),
        }
    }
}

fn bind_call(function: Function, mut arguments: Vec<Typed>) -> Result<Typed> {
    if function == Function::Coalesce {
        return bind_coalesce(arguments);
    }
    let (name, is_accepted): (_, fn(&Typed) -> bool) = match function {
        Function::Length => ("a função length", |argument| argument.fits(Type::Text)),
        _ => ("a função abs", Typed::is_number),
    };
    if arguments.len() != 1 || !is_accepted(&arguments[0]) {
        return Err(undefined(name, &arguments.iter().collect::<Vec<_>>()));
    }
    let argument = arguments.remove(0);
    let value_type = argument.value_type;
    if function == Function::Length {
        return Ok(Typed::new(
            Expression::Length(argument.boxed()),
            Type::Integer,
        ));
    }
    Ok(Typed::new(
        Expression::Absolute(argument.boxed()),
        value_type,
    ))
}

/// `SUM` e `AVG` pedem número; `MIN` e `MAX` não aceitam `BOOLEAN`, como no PostgreSQL.
fn bind_aggregate(function: AggregateFunction, argument: Option<Typed>) -> Result<Typed> {
    if let Some(argument) = &argument {
        let (name, is_accepted) = match function {
            AggregateFunction::Count => ("a função count", true),
            AggregateFunction::Sum => ("a função sum", argument.is_number()),
            AggregateFunction::Average => ("a função avg", argument.is_number()),
            AggregateFunction::Minimum => {
                ("a função min", argument.value_type != Some(Type::Boolean))
            }
            AggregateFunction::Maximum => {
                ("a função max", argument.value_type != Some(Type::Boolean))
            }
        };
        if !is_accepted {
            return Err(undefined(name, &[argument]));
        }
    }
    let value_type = match function {
        AggregateFunction::Count => Some(Type::Integer),
        AggregateFunction::Average => Some(Type::Real),
        _ => argument.as_ref().and_then(|argument| argument.value_type),
    };
    let aggregate = Aggregate {
        function,
        argument: argument.map(|argument| argument.expression),
    };
    Ok(Typed::new(
        Expression::Aggregate(Box::new(aggregate)),
        value_type,
    ))
}

/// O tipo é o do primeiro argumento que tem um, ou `REAL` se há `INTEGER` e `REAL` misturados.
fn bind_coalesce(arguments: Vec<Typed>) -> Result<Typed> {
    let mut types = arguments.iter().filter_map(|argument| argument.value_type);
    let Some(first) = types.next() else {
        return Ok(Typed::new(Expression::Coalesce(Vec::new()), None::<Type>));
    };
    let value_type = if first == Type::Integer && types.any(|found| found == Type::Real) {
        Type::Real
    } else {
        first
    };
    let arguments = arguments
        .into_iter()
        .map(|argument| argument.convert(value_type, "o resultado de COALESCE"))
        .collect::<Result<Vec<_>>>()?;
    Ok(Typed::new(Expression::Coalesce(arguments), value_type))
}

fn require_comparable(left: &Typed, right: &Typed) -> Result<()> {
    let are_comparable = match (left.value_type, right.value_type) {
        (Some(left_type), Some(right_type)) => {
            left_type == right_type || (left.is_number() && right.is_number())
        }
        _ => true,
    };
    if !are_comparable {
        return Err(undefined("a comparação", &[left, right]));
    }
    Ok(())
}

pub fn undefined_table(name: &str) -> Error {
    Error::new(
        UNDEFINED_TABLE,
        format!("a tabela \"{name}\" não está no FROM"),
    )
}

fn undefined(what: &str, operands: &[&Typed]) -> Error {
    let types: Vec<String> = operands.iter().map(|operand| operand.type_name()).collect();
    Error::new(
        UNDEFINED_FUNCTION,
        format!("{what} não existe para {}", types.join(" e ")),
    )
}
