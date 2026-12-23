//! Monta o plano de um `SELECT`: de onde vêm as linhas, como juntam, agrupam, filtram e ordenam.
//!
//! Depois do agrupamento, a linha que as expressões leem é a do grupo: os valores do `GROUP BY` e,
//! em seguida, o de cada agregada. Toda expressão que sobra depois dele é reescrita para essa linha, e
//! a que ainda citar uma coluna solta é recusada.

pub use super::access::{Access, IndexRange};
use super::access::{choose_access, choose_lookup};
use super::ast::{self, Select, SelectItem};
use super::binder::{Scope, Typed, undefined_table};
use super::catalog::{self, CATALOG_TABLE, Table};
use super::expression::{Aggregate, Expression};
use crate::error::{
    AMBIGUOUS_COLUMN, DUPLICATE_ALIAS, Error, GROUPING_ERROR, INVALID_COLUMN_REFERENCE,
    INVALID_LIMIT, INVALID_OFFSET, LIMIT_EXCEEDED, Result, SYNTAX_ERROR,
};
use crate::storage::pager::Pager;
use crate::value::{Type, Value};

/// Colunas de saída, chaves de ordenação, de grupo e agregadas de um `SELECT`. O protocolo conta as
/// colunas em 2 bytes, cada chave de ordenação guarda um valor por linha e cada agregada, um por grupo.
const MAX_COLUMNS: usize = 1664;

/// De onde vêm as linhas e qual condição elas têm de cumprir.
pub struct Scan {
    pub source: Source,
    pub joins: Vec<Join>,
    pub filter: Option<Expression>,
}

pub enum Source {
    /// `SELECT` sem `FROM`: uma linha sem colunas.
    SingleRow,
    Catalog,
    Table(Table, Access),
}

/// Junta `source` às linhas das tabelas anteriores.
pub struct Join {
    pub source: Source,
    pub is_left: bool,
    pub condition: Expression,
    /// Quantos `NULL` completam uma linha que o `LEFT JOIN` não casou.
    pub width: usize,
}

pub struct Aggregation {
    /// As expressões do `GROUP BY`. Vazio faz um grupo só, mesmo sem linha nenhuma.
    pub keys: Vec<Expression>,
    pub aggregates: Vec<Aggregate>,
    /// Lê a linha do grupo, como o que vem depois.
    pub having: Option<Expression>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputColumn {
    pub name: String,
    pub column_type: Type,
}

pub struct SortKey {
    pub expression: Expression,
    pub is_descending: bool,
}

pub struct SelectPlan {
    pub scan: Scan,
    pub aggregation: Option<Aggregation>,
    pub is_distinct: bool,
    pub columns: Vec<OutputColumn>,
    /// Uma expressão para cada coluna de `columns`.
    pub outputs: Vec<Expression>,
    pub order: Vec<SortKey>,
    pub limit: Option<usize>,
    pub offset: usize,
}

pub fn plan_select(pager: &Pager, select: &Select) -> Result<SelectPlan> {
    let (mut scope, mut source, joins) = plan_from(pager, select.from.as_ref())?;
    let filter = bind_filter(&scope, select.filter.as_ref())?;
    if let Source::Table(table, access) = &mut source {
        *access = choose_access(table, filter.as_ref());
    }

    scope.accepts_aggregates = true;
    let mut columns = Vec::new();
    let mut outputs = Vec::new();
    for item in &select.items {
        for (name, typed) in bind_item(&scope, item)? {
            columns.push(OutputColumn {
                name,
                // Um NULL sem tipo vai ao cliente como texto, igual ao PostgreSQL.
                column_type: typed.value_type.unwrap_or(Type::Text),
            });
            outputs.push(typed.expression);
        }
        check_width(columns.len())?;
    }
    check_width(select.order_by.len())?;
    let mut order: Vec<SortKey> = Vec::new();
    for item in &select.order_by {
        let expression = bind_sort_expression(&scope, &columns, &outputs, &item.expression)?;
        // Ordenar de novo pela mesma expressão não muda nada, e copiaria o valor em cada linha.
        if order.iter().all(|key| key.expression != expression) {
            order.push(SortKey {
                expression,
                is_descending: item.is_descending,
            });
        }
    }
    let mut having = select
        .having
        .as_ref()
        .map(|having| scope.bind_condition(having, "a condição do HAVING"))
        .transpose()?;

    scope.accepts_aggregates = false;
    let keys = bind_group_keys(&scope, &columns, &outputs, &select.group_by)?;
    let is_aggregated = !keys.is_empty()
        || having.is_some()
        || outputs.iter_mut().any(Expression::has_aggregate)
        || order.iter_mut().any(|key| key.expression.has_aggregate());
    let aggregation = if is_aggregated {
        let mut aggregation = Aggregation {
            keys,
            aggregates: Vec::new(),
            having: None,
        };
        let expressions = outputs
            .iter_mut()
            .chain(order.iter_mut().map(|key| &mut key.expression))
            .chain(having.iter_mut());
        for expression in expressions {
            read_from_group(&scope, expression, &mut aggregation)?;
        }
        aggregation.having = having;
        Some(aggregation)
    } else {
        None
    };
    if select.is_distinct && order.iter().any(|key| !outputs.contains(&key.expression)) {
        return Err(Error::new(
            INVALID_COLUMN_REFERENCE,
            "com DISTINCT, o ORDER BY só usa o que está na lista do SELECT",
        ));
    }

    Ok(SelectPlan {
        scan: Scan {
            source,
            joins,
            filter,
        },
        aggregation,
        is_distinct: select.is_distinct,
        columns,
        outputs,
        order,
        limit: row_count(select.limit.as_ref(), "LIMIT", INVALID_LIMIT)?,
        offset: row_count(select.offset.as_ref(), "OFFSET", INVALID_OFFSET)?.unwrap_or(0),
    })
}

/// As colunas que o `FROM` deixa à vista, a primeira tabela e as junções.
fn plan_from(pager: &Pager, from: Option<&ast::From>) -> Result<(Scope, Source, Vec<Join>)> {
    let mut scope = Scope::default();
    let Some(from) = from else {
        return Ok((scope, Source::SingleRow, Vec::new()));
    };
    let source = add_table(pager, &mut scope, &from.table)?;
    let mut joins = Vec::new();
    for join in &from.joins {
        let offset = scope.columns.len();
        let mut source = add_table(pager, &mut scope, &join.table)?;
        // O `ON` só enxerga as tabelas lidas até aqui.
        let condition = scope.bind_condition(&join.condition, "a condição do ON")?;
        if let Source::Table(table, access) = &mut source {
            *access = choose_lookup(table, offset, &scope.columns, &condition);
        }
        joins.push(Join {
            source,
            is_left: join.is_left,
            condition,
            width: scope.columns.len() - offset,
        });
    }
    Ok((scope, source, joins))
}

/// Põe as colunas da tabela no fim do escopo.
fn add_table(pager: &Pager, scope: &mut Scope, reference: &ast::TableReference) -> Result<Source> {
    let alias = reference.alias.as_deref();
    let visible = alias.unwrap_or(&reference.name);
    if scope.columns.iter().any(|column| column.table == visible) {
        return Err(Error::new(
            DUPLICATE_ALIAS,
            format!("\"{visible}\" aparece mais de uma vez no FROM: use apelidos diferentes"),
        ));
    }
    if reference.name == CATALOG_TABLE {
        scope.columns.extend(Scope::of_catalog(alias).columns);
        return Ok(Source::Catalog);
    }
    let table = catalog::table(pager, &reference.name)?;
    scope.columns.extend(Scope::of_table(&table, alias).columns);
    Ok(Source::Table(table, Access::Full))
}

/// A leitura que acha os alvos de um `UPDATE` ou `DELETE`.
pub fn plan_targets(table: Table, filter: Option<&ast::Expression>) -> Result<Scan> {
    let filter = bind_filter(&Scope::of_table(&table, None), filter)?;
    let access = choose_access(&table, filter.as_ref());
    Ok(Scan {
        source: Source::Table(table, access),
        joins: Vec::new(),
        filter,
    })
}

/// As linhas do `EXPLAIN`: cada passo recebe o que os de baixo, mais recuados, entregam.
pub fn describe(plan: &SelectPlan) -> Vec<String> {
    let mut steps = Vec::new();
    if plan.limit.is_some() || plan.offset > 0 {
        steps.push("Limite");
    }
    if !plan.order.is_empty() {
        steps.push("Ordenação");
    }
    if plan.is_distinct {
        steps.push("Linhas distintas");
    }
    if let Some(aggregation) = &plan.aggregation {
        if aggregation.having.is_some() {
            steps.push("Filtro do HAVING");
        }
        steps.push("Agregação");
    }
    if plan.scan.filter.is_some() {
        steps.push("Filtro");
    }
    let mut lines: Vec<String> = steps
        .iter()
        .enumerate()
        .map(|(depth, step)| indented(depth, step))
        .collect();
    describe_rows(&plan.scan.source, &plan.scan.joins, steps.len(), &mut lines);
    lines
}

/// A última junção fica em cima: recebe as anteriores e a tabela dela.
fn describe_rows(source: &Source, joins: &[Join], depth: usize, lines: &mut Vec<String>) {
    let Some((join, previous)) = joins.split_last() else {
        lines.push(indented(depth, &describe_source(source)));
        return;
    };
    let step = if join.is_left {
        "Junção à esquerda por laço aninhado"
    } else {
        "Junção por laço aninhado"
    };
    lines.push(indented(depth, step));
    describe_rows(source, previous, depth + 1, lines);
    lines.push(indented(depth + 1, &describe_source(&join.source)));
}

fn describe_source(source: &Source) -> String {
    let (table, index, kind) = match source {
        Source::SingleRow => return "Uma linha, sem tabela".to_owned(),
        Source::Catalog => return format!("Varredura completa de {CATALOG_TABLE}"),
        Source::Table(table, Access::Full) => {
            return format!("Varredura completa de {}", table.name);
        }
        Source::Table(table, Access::Index(range)) if range.is_equality => {
            (table, range.index, "igualdade")
        }
        Source::Table(table, Access::Index(range)) => (table, range.index, "faixa"),
        Source::Table(table, Access::Lookup { index, .. }) => (table, *index, "igualdade"),
    };
    let index = &table.indexes[index];
    format!(
        "Busca em {} pelo índice {} ({kind} em {})",
        table.name, index.name, table.columns[index.columns[0]].name
    )
}

fn indented(depth: usize, step: &str) -> String {
    format!("{}{step}", "  ".repeat(depth))
}

fn check_width(count: usize) -> Result<()> {
    if count > MAX_COLUMNS {
        return Err(Error::new(
            LIMIT_EXCEEDED,
            format!(
                "o SELECT passa de {MAX_COLUMNS} colunas, chaves de ordenação, de grupo ou agregadas"
            ),
        ));
    }
    Ok(())
}

fn bind_filter(scope: &Scope, filter: Option<&ast::Expression>) -> Result<Option<Expression>> {
    filter
        .map(|filter| scope.bind_condition(filter, "a condição do WHERE"))
        .transpose()
}

/// As colunas de saída que um item do `SELECT` gera, com o nome de cada uma.
fn bind_item(scope: &Scope, item: &SelectItem) -> Result<Vec<(String, Typed)>> {
    let table = match item {
        SelectItem::Expression { expression, alias } => {
            let name = alias.as_deref().unwrap_or(default_name(expression));
            return Ok(vec![(name.to_owned(), scope.bind(expression)?)]);
        }
        SelectItem::Everything(table) => table.as_deref(),
    };
    let columns = scope
        .columns
        .iter()
        .filter(|column| table.is_none_or(|table| column.table == table))
        .map(|column| {
            let typed = scope.column(Some(&column.table), &column.name)?;
            Ok((column.name.clone(), typed))
        })
        .collect::<Result<Vec<_>>>()?;
    if !columns.is_empty() {
        return Ok(columns);
    }
    Err(match table {
        Some(table) => undefined_table(table),
        None => Error::new(SYNTAX_ERROR, "SELECT * precisa de uma tabela no FROM"),
    })
}

/// O nome que o PostgreSQL dá a uma coluna de saída sem apelido.
fn default_name(expression: &ast::Expression) -> &str {
    match expression {
        ast::Expression::Column { name, .. } => name,
        ast::Expression::Call { function, .. } => match function {
            ast::Function::Coalesce => "coalesce",
            ast::Function::Length => "length",
            ast::Function::Absolute => "abs",
        },
        ast::Expression::Aggregate { function, .. } => match function {
            ast::AggregateFunction::Count => "count",
            ast::AggregateFunction::Sum => "sum",
            ast::AggregateFunction::Average => "avg",
            ast::AggregateFunction::Minimum => "min",
            ast::AggregateFunction::Maximum => "max",
        },
        _ => "?column?",
    }
}

/// Um nome sozinho procura primeiro nas colunas de saída, e um número é a posição de uma delas.
fn bind_sort_expression(
    scope: &Scope,
    columns: &[OutputColumn],
    outputs: &[Expression],
    source: &ast::Expression,
) -> Result<Expression> {
    match source {
        ast::Expression::Literal(Value::Integer(position)) => {
            output_at(outputs, *position, "ORDER BY")
        }
        ast::Expression::Literal(_) => Err(Error::new(
            SYNTAX_ERROR,
            "ORDER BY por um valor fixo não ordena nada",
        )),
        ast::Expression::Column { table: None, name } => {
            match output_named(columns, outputs, name, "ORDER BY")? {
                Some(output) => Ok(output),
                None => Ok(scope.bind(source)?.expression),
            }
        }
        _ => Ok(scope.bind(source)?.expression),
    }
}

/// Como no `ORDER BY`, número é posição. Já o nome procura primeiro nas tabelas, como no PostgreSQL.
fn bind_group_keys(
    scope: &Scope,
    columns: &[OutputColumn],
    outputs: &[Expression],
    sources: &[ast::Expression],
) -> Result<Vec<Expression>> {
    check_width(sources.len())?;
    let mut keys = Vec::new();
    for source in sources {
        let mut key = match source {
            ast::Expression::Literal(Value::Integer(position)) => {
                output_at(outputs, *position, "GROUP BY")?
            }
            ast::Expression::Literal(_) => {
                return Err(Error::new(
                    SYNTAX_ERROR,
                    "GROUP BY por um valor fixo não agrupa nada",
                ));
            }
            ast::Expression::Column { table: None, name }
                if !scope.columns.iter().any(|column| column.name == *name) =>
            {
                match output_named(columns, outputs, name, "GROUP BY")? {
                    Some(output) => output,
                    None => scope.bind(source)?.expression,
                }
            }
            _ => scope.bind(source)?.expression,
        };
        if key.has_aggregate() {
            return Err(Error::new(
                GROUPING_ERROR,
                "o GROUP BY não aceita função de agregação",
            ));
        }
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    Ok(keys)
}

fn output_at(outputs: &[Expression], position: i64, clause: &str) -> Result<Expression> {
    usize::try_from(position)
        .ok()
        .and_then(|position| outputs.get(position.checked_sub(1)?))
        .cloned()
        .ok_or_else(|| {
            Error::new(
                INVALID_COLUMN_REFERENCE,
                format!("{clause} {position}: o SELECT não tem essa coluna"),
            )
        })
}

/// A coluna de saída com esse nome, se há. Duas com o mesmo nome e contas diferentes são ambíguas.
fn output_named(
    columns: &[OutputColumn],
    outputs: &[Expression],
    name: &str,
    clause: &str,
) -> Result<Option<Expression>> {
    let mut matches = columns
        .iter()
        .zip(outputs)
        .filter(|(column, _)| column.name == name)
        .map(|(_, output)| output);
    let first = matches.next();
    if matches.any(|other| Some(other) != first) {
        return Err(Error::new(
            AMBIGUOUS_COLUMN,
            format!("{clause} {name}: o SELECT tem mais de uma coluna com esse nome"),
        ));
    }
    Ok(first.cloned())
}

/// Troca o que o grupo entrega, chave ou agregada, pela coluna da linha do grupo.
fn read_from_group(
    scope: &Scope,
    expression: &mut Expression,
    aggregation: &mut Aggregation,
) -> Result<()> {
    if let Some(position) = aggregation.keys.iter().position(|key| key == expression) {
        *expression = Expression::Column(position);
        return Ok(());
    }
    let position = match expression {
        Expression::Column(column) => {
            let column = &scope.columns[*column];
            return Err(Error::new(
                GROUPING_ERROR,
                format!(
                    "a coluna \"{}.{}\" precisa estar no GROUP BY ou dentro de uma função de agregação",
                    column.table, column.name
                ),
            ));
        }
        Expression::Aggregate(aggregate) => {
            let found = aggregation
                .aggregates
                .iter()
                .position(|known| known == &**aggregate);
            match found {
                Some(position) => position,
                None => {
                    aggregation.aggregates.push((**aggregate).clone());
                    check_width(aggregation.aggregates.len())?;
                    aggregation.aggregates.len() - 1
                }
            }
        }
        _ => {
            for child in expression.children_mut() {
                read_from_group(scope, child, aggregation)?;
            }
            return Ok(());
        }
    };
    *expression = Expression::Column(aggregation.keys.len() + position);
    Ok(())
}

/// Valor de `LIMIT` ou `OFFSET`. `NULL` é o mesmo que não escrever a cláusula.
fn row_count(
    source: Option<&ast::Expression>,
    clause: &str,
    code: &'static str,
) -> Result<Option<usize>> {
    let Some(source) = source else {
        return Ok(None);
    };
    let count = Scope::default()
        .bind(source)?
        .convert(Type::Integer, clause)?;
    match count.evaluate(&[])? {
        Value::Integer(count) => usize::try_from(count)
            .map(Some)
            .map_err(|_| Error::new(code, format!("{clause} não pode ser negativo"))),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::SimulatedDisk;
    use crate::sql::ast::Statement;
    use crate::sql::parser::parse;

    /// Sem isso, 1664 vezes `ORDER BY 1` guardaria 1664 cópias do valor em cada linha.
    #[test]
    fn repeated_sort_key_is_kept_once() {
        let pager = Pager::open(Box::new(SimulatedDisk::new()), 1000).unwrap();
        let statement = parse("SELECT 'a', 'b' ORDER BY 1, 1 DESC, 2, 1").unwrap();
        let Some(Statement::Select(select)) = statement.first() else {
            panic!("não é um SELECT");
        };
        assert_eq!(plan_select(&pager, select).unwrap().order.len(), 2);
    }
}
