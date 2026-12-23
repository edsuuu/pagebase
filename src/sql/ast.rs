//! Instruções SQL já analisadas, ainda com nomes no lugar de colunas e sem conferência de tipos.
//!
//! Nomes chegam aqui em minúsculas. Nenhuma árvore de `Expression` passa de 200 níveis: quem percorre
//! uma delas, ou só a libera, pode usar recursão. Quem garante é o analisador.

use crate::value::{Type, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    CreateTable {
        name: String,
        columns: Vec<ColumnDefinition>,
        if_not_exists: bool,
        /// Texto original, que o catálogo guarda para reconstruir as colunas.
        sql: String,
    },
    CreateIndex {
        name: String,
        table: String,
        columns: Vec<String>,
        is_unique: bool,
        if_not_exists: bool,
        sql: String,
    },
    DropTable {
        name: String,
        if_exists: bool,
    },
    DropIndex {
        name: String,
        if_exists: bool,
    },
    Insert {
        table: String,
        columns: Option<Vec<String>>,
        rows: Vec<Vec<Expression>>,
    },
    Update {
        table: String,
        assignments: Vec<(String, Expression)>,
        filter: Option<Expression>,
    },
    Delete {
        table: String,
        filter: Option<Expression>,
    },
    Select(Box<Select>),
    Explain(Box<Select>),
    Begin,
    Commit,
    Rollback,
    /// Instrução que cita `pg_catalog`. Não é analisada: só existe para ser recusada.
    SystemCatalog,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDefinition {
    pub name: String,
    pub column_type: Type,
    pub is_primary_key: bool,
    pub is_not_null: bool,
    pub is_unique: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    pub is_distinct: bool,
    pub items: Vec<SelectItem>,
    pub from: Option<From>,
    pub filter: Option<Expression>,
    pub group_by: Vec<Expression>,
    pub having: Option<Expression>,
    pub order_by: Vec<OrderItem>,
    pub limit: Option<Expression>,
    pub offset: Option<Expression>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SelectItem {
    /// `*` ou, com a tabela, `t.*`.
    Everything(Option<String>),
    Expression {
        expression: Expression,
        alias: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct From {
    pub table: TableReference,
    pub joins: Vec<Join>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableReference {
    pub name: String,
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Join {
    pub is_left: bool,
    pub table: TableReference,
    pub condition: Expression,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderItem {
    pub expression: Expression,
    pub is_descending: bool,
}

/// `NOT IN`, `NOT LIKE`, `NOT BETWEEN` e `IS NOT NULL` chegam como `Not` em volta da forma simples.
#[derive(Debug, Clone, PartialEq)]
pub enum Expression {
    Literal(Value),
    Column {
        table: Option<String>,
        name: String,
    },
    Not(Box<Expression>),
    Negate(Box<Expression>),
    IsNull(Box<Expression>),
    Binary {
        operator: BinaryOperator,
        left: Box<Expression>,
        right: Box<Expression>,
    },
    Between {
        operand: Box<Expression>,
        low: Box<Expression>,
        high: Box<Expression>,
    },
    In {
        operand: Box<Expression>,
        list: Vec<Expression>,
    },
    Call {
        function: Function,
        arguments: Vec<Expression>,
    },
    /// Sem argumento, é `COUNT(*)`.
    Aggregate {
        function: AggregateFunction,
        argument: Option<Box<Expression>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    Or,
    And,
    Compare(Comparison),
    Like,
    Concatenate,
    Arithmetic(Arithmetic),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Coalesce,
    Length,
    Absolute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggregateFunction {
    Count,
    Sum,
    Average,
    Minimum,
    Maximum,
}
