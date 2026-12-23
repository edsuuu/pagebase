//! Sorteia instruções SQL e escreve cada uma nos dois dialetos.
//!
//! O mesmo sorteio dá o mesmo roteiro. O gerador conhece o esquema, por isso quase tudo o que emite é
//! válido e bem tipado; uma parte pequena erra de propósito, onde os dois bancos têm de recusar. O que
//! os dois bancos fazem diferente de propósito não é emitido e está em `DIVERGENCIAS.md`.
//!
//! Conta comum não estoura: coluna `Integer` guarda no máximo 1000 em módulo, uma multiplicação tem
//! sempre uma folha de um lado e a profundidade é de no máximo 3, o que dá 10^12. As contas que podem
//! falhar são só as de `checked`, no lugar em que os dois bancos avaliam todas as linhas.
//!
//! A consulta lê uma tabela ou junta até três, e pode agrupar, filtrar grupos e tirar repetidas.

use pagebase::disk::Random;
use pagebase::value::Type;

const TEXTS: [&str; 14] = [
    "", "a", "b", "ab", "aB", "A", "B", "abc", "é", "ção", "a%", "a_b", "z z", "it's",
];
const PATTERNS: [&str; 12] = [
    "%", "", "a%", "A%", "%b", "%b%", "_", "a_", "__%", "é%", "a\\%", "%\\_%",
];
const WIDE_NUMBERS: [&str; 7] = [
    "9223372036854775807",
    "-9223372036854775808",
    "9223372036854775806",
    "-9223372036854775807",
    "4611686018427387904",
    "0",
    "-1",
];
/// `abs` do menor inteiro é a conta que o SQLite recusa. Depende da linha para não ser adiantada.
const SQLITE_FAILURE: &str = "abs(-9223372036854775807 - 1)";
const MAXIMUM_TABLES: usize = 4;
const MAXIMUM_INDEXES: usize = 8;

/// O mesmo trecho de SQL nos dois dialetos.
#[derive(Debug, Clone)]
pub struct Sql {
    pub pagebase: String,
    pub sqlite: String,
}

impl Sql {
    fn same(text: impl Into<String>) -> Sql {
        let text = text.into();
        Sql {
            sqlite: text.clone(),
            pagebase: text,
        }
    }

    fn split(pagebase: impl Into<String>, sqlite: impl Into<String>) -> Sql {
        Sql {
            pagebase: pagebase.into(),
            sqlite: sqlite.into(),
        }
    }

    fn join(parts: &[Sql], separator: &str) -> Sql {
        let texts = |dialect: fn(&Sql) -> &str| {
            parts
                .iter()
                .map(dialect)
                .collect::<Vec<_>>()
                .join(separator)
        };
        Sql {
            pagebase: texts(|part| &part.pagebase),
            sqlite: texts(|part| &part.sqlite),
        }
    }
}

/// Preenche o modelo com o texto de cada dialeto. As partes são variáveis, nunca chamadas: cada uma é
/// lida duas vezes e um sorteio daria textos diferentes.
macro_rules! sql {
    ($template:literal $(, $part:ident)*) => {
        Sql {
            pagebase: format!($template $(, $part.pagebase)*),
            sqlite: format!($template $(, $part.sqlite)*),
        }
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Integer,
    /// Inteiro que vai até os extremos de 64 bits. Só entra em comparação e em `checked`.
    Wide,
    Real,
    Text,
    Boolean,
}

impl Kind {
    const ALL: [Kind; 5] = [
        Kind::Integer,
        Kind::Wide,
        Kind::Real,
        Kind::Text,
        Kind::Boolean,
    ];

    fn value_type(self) -> Type {
        match self {
            Kind::Integer | Kind::Wide => Type::Integer,
            Kind::Real => Type::Real,
            Kind::Text => Type::Text,
            Kind::Boolean => Type::Boolean,
        }
    }

    /// `INT` e não `INTEGER` no SQLite: `INTEGER PRIMARY KEY` lá é o número da linha, e `NULL` ganha
    /// um valor em vez de ser recusado.
    fn declaration(self) -> Sql {
        match self {
            Kind::Integer | Kind::Wide => Sql::split("INTEGER", "INT"),
            Kind::Real => Sql::same("REAL"),
            Kind::Text => Sql::same("TEXT"),
            Kind::Boolean => Sql::split("BOOLEAN", "INT"),
        }
    }
}

#[derive(Debug, Clone)]
struct Column {
    name: String,
    kind: Kind,
    is_not_null: bool,
}

#[derive(Debug, Clone)]
struct Table {
    name: String,
    columns: Vec<Column>,
    /// A primeira coluna é a `PRIMARY KEY`.
    has_key: bool,
}

#[derive(Debug, Clone, Default)]
struct Schema {
    tables: Vec<Table>,
    /// Nome do índice e da tabela dele.
    indexes: Vec<(String, String)>,
}

/// Uma coluna que a expressão pode citar e o nome da tabela na frente dela.
#[derive(Clone)]
struct ScopeColumn {
    qualifier: String,
    column: Column,
}

#[derive(Clone, Default)]
struct Scope {
    columns: Vec<ScopeColumn>,
    /// No `ON`: o SQLite procura o nome no `FROM` inteiro, e não só nas tabelas lidas até ali.
    is_qualified: bool,
}

/// O `FROM` sorteado, as colunas que ele deixa à vista e, se há, o que não se repete entre as linhas.
struct Source {
    from: Sql,
    scope: Scope,
    unique: Option<&'static str>,
}

/// Os pedaços de um `SELECT` antes do `ORDER BY`.
struct Query {
    is_distinct: bool,
    items: Vec<Sql>,
    types: Vec<Type>,
    aliases: Vec<Sql>,
    can_fail: bool,
}

impl Query {
    fn push(&mut self, generator: &mut Generator, item: Sql, value_type: Type) {
        self.types.push(value_type);
        if generator.chance(70) {
            self.items.push(item);
            return;
        }
        let alias = Sql::same(format!("x{}", self.items.len()));
        self.items.push(if generator.chance(50) {
            sql!("{} AS {}", item, alias)
        } else {
            sql!("({}) {}", item, alias)
        });
        self.aliases.push(alias);
    }

    fn head(&self, from: &Sql) -> Sql {
        let distinct = Sql::same(if self.is_distinct { "DISTINCT " } else { "" });
        let items = Sql::join(&self.items, ", ");
        sql!("SELECT {}{} FROM {}", distinct, items, from)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowOrder {
    Total,
    /// Sem `ORDER BY`: as mesmas linhas em qualquer ordem.
    Any,
    /// `LIMIT` sem `ORDER BY`: cada banco escolhe as linhas, e só a quantidade é certa.
    OnlyCount,
}

#[derive(Debug, Clone)]
pub enum Check {
    Success,
    Affected,
    Rows { types: Vec<Type>, order: RowOrder },
}

#[derive(Debug, Clone)]
enum Effect {
    Nothing,
    Schema(Schema),
    Begin,
    Commit,
    Rollback,
}

#[derive(Debug, Clone)]
pub struct Statement {
    pub sql: Sql,
    pub check: Check,
    effect: Effect,
}

impl Statement {
    fn new(sql: Sql, check: Check) -> Statement {
        Statement {
            sql,
            check,
            effect: Effect::Nothing,
        }
    }

    fn changing(sql: Sql, effect: Effect) -> Statement {
        Statement {
            sql,
            check: Check::Success,
            effect,
        }
    }
}

pub struct Generator {
    random: Random,
    schema: Schema,
    /// O esquema de antes do `BEGIN`, enquanto há transação aberta ou abortada.
    schema_before: Option<Schema>,
    is_failed: bool,
    /// A tabela que acabou de nascer recebe linhas antes de ser lida.
    new_table: Option<Table>,
    names: usize,
}

impl Generator {
    pub fn new(seed: u64) -> Generator {
        Generator {
            random: Random::new(seed),
            schema: Schema::default(),
            schema_before: None,
            is_failed: false,
            new_table: None,
            names: 0,
        }
    }

    pub fn next_statement(&mut self) -> Statement {
        if self.is_failed && self.chance(50) {
            return self.end_transaction();
        }
        if self.schema.tables.is_empty() {
            return self.create_table();
        }
        if let Some(table) = self.new_table.take() {
            return self.insert(&table);
        }
        match self.random.below(100) {
            0..46 => self.select(),
            46..68 => {
                let table = self.table();
                self.insert(&table)
            }
            68..78 => self.update(),
            78..83 => self.delete(),
            83..90 => self.schema_change(),
            _ if self.schema_before.is_some() => self.end_transaction(),
            _ => Statement::changing(
                self.pick(&["BEGIN", "START TRANSACTION"], |text| {
                    Sql::split(text, "BEGIN")
                }),
                Effect::Begin,
            ),
        }
    }

    /// Conta ao gerador se a última instrução deu certo, para ele saber quais tabelas existem.
    pub fn observe(&mut self, statement: &Statement, is_ok: bool) {
        if !is_ok {
            if let Some(schema) = &self.schema_before {
                self.schema = schema.clone();
                self.is_failed = true;
            }
            return;
        }
        match &statement.effect {
            Effect::Nothing => {}
            Effect::Schema(schema) => {
                if schema.tables.len() > self.schema.tables.len() {
                    self.new_table = schema.tables.last().cloned();
                }
                self.schema = schema.clone();
            }
            Effect::Begin => self.schema_before = Some(self.schema.clone()),
            // Depois de um erro, `schema` já é o de antes, e `COMMIT` desfaz igual a `ROLLBACK`.
            Effect::Commit => {
                self.schema_before = None;
                self.is_failed = false;
            }
            Effect::Rollback => {
                if let Some(schema) = self.schema_before.take() {
                    self.schema = schema;
                }
                self.is_failed = false;
            }
        }
    }

    /// O `ROLLBACK` que falta para encerrar o roteiro, se ele parou no meio de uma transação.
    pub fn close_transaction(&self) -> Option<Statement> {
        self.schema_before.as_ref()?;
        Some(Statement::changing(Sql::same("ROLLBACK"), Effect::Rollback))
    }

    /// Uma leitura completa de cada tabela, para comparar os dois bancos no fim do roteiro.
    pub fn read_everything(&self) -> Vec<Statement> {
        self.schema
            .tables
            .iter()
            .map(|table| {
                Statement::new(
                    Sql::same(format!("SELECT * FROM {}", table.name)),
                    Check::Rows {
                        types: column_types(&table.columns),
                        order: RowOrder::Any,
                    },
                )
            })
            .collect()
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.random.below(100) < percent
    }

    fn pick<T: Copy, R>(&mut self, options: &[T], build: impl Fn(T) -> R) -> R {
        build(options[self.random.below(options.len())])
    }

    fn new_name(&mut self, prefix: &str) -> String {
        self.names += 1;
        format!("{prefix}{}", self.names)
    }

    fn table(&mut self) -> Table {
        self.schema.tables[self.random.below(self.schema.tables.len())].clone()
    }

    /// Quase sempre o nome da tabela; às vezes um que não existe.
    fn table_name(&mut self, table: &Table) -> String {
        if self.chance(1) {
            return "ausente".to_owned();
        }
        table.name.clone()
    }

    fn end_transaction(&mut self) -> Statement {
        if self.chance(if self.is_failed { 30 } else { 65 }) {
            let sql = self.pick(&["COMMIT", "END"], Sql::same);
            return Statement::changing(sql, Effect::Commit);
        }
        Statement::changing(Sql::same("ROLLBACK"), Effect::Rollback)
    }

    fn schema_change(&mut self) -> Statement {
        match self.random.below(10) {
            0..3 => self.create_table(),
            3..7 => self.create_index(),
            7 => self.drop_table(),
            _ => self.drop_index(),
        }
    }

    fn create_table(&mut self) -> Statement {
        let count = self.schema.tables.len();
        if count >= MAXIMUM_TABLES || (count > 0 && self.chance(20)) {
            let table = self.table();
            let condition = self.pick(&["", "IF NOT EXISTS "], str::to_owned);
            return Statement::new(
                Sql::split(
                    format!("CREATE TABLE {condition}{} (c0 INTEGER)", table.name),
                    format!("CREATE TABLE {condition}{} (c0 INT) STRICT", table.name),
                ),
                Check::Success,
            );
        }

        let has_key = self.chance(70);
        let mut columns = Vec::new();
        let mut definitions = Vec::new();
        for position in 0..2 + self.random.below(4) {
            let is_key = has_key && position == 0;
            let kind = match self.random.below(if is_key { 8 } else { 10 }) {
                0..4 => Kind::Integer,
                4 => Kind::Wide,
                5 => Kind::Real,
                6..8 => Kind::Text,
                _ => Kind::Boolean,
            };
            let is_not_null = is_key || self.chance(20);
            let is_unique = kind != Kind::Boolean && !is_key && self.chance(12);
            let name = format!("c{position}");
            let mut constraints = String::new();
            if is_not_null {
                constraints.push_str(" NOT NULL");
            }
            if is_unique {
                constraints.push_str(" UNIQUE");
            }
            let declaration = kind.declaration();
            // Só o PostgreSQL entende que `PRIMARY KEY` já quer dizer `NOT NULL`.
            let key = if is_key { " PRIMARY KEY" } else { "" };
            let pagebase_constraints = if is_key { "" } else { &constraints };
            definitions.push(Sql::split(
                format!("{name} {}{key}{pagebase_constraints}", declaration.pagebase),
                format!("{name} {}{key}{constraints}", declaration.sqlite),
            ));
            columns.push(Column {
                name,
                kind,
                is_not_null,
            });
        }
        let table = Table {
            name: self.new_name("t"),
            columns,
            has_key,
        };
        let name = Sql::same(&table.name);
        let definitions = Sql::join(&definitions, ", ");
        let mut sql = sql!("CREATE TABLE {} ({})", name, definitions);
        sql.sqlite.push_str(" STRICT");
        let mut schema = self.schema.clone();
        schema.tables.push(table);
        Statement::changing(sql, Effect::Schema(schema))
    }

    fn drop_table(&mut self) -> Statement {
        if self.chance(30) {
            let condition = self.pick(&["", "IF EXISTS "], str::to_owned);
            let sql = Sql::same(format!("DROP TABLE {condition}ausente"));
            return Statement::new(sql, Check::Success);
        }
        let name = self.table().name;
        let mut schema = self.schema.clone();
        schema.tables.retain(|table| table.name != name);
        schema.indexes.retain(|(_, table)| *table != name);
        Statement::changing(
            Sql::same(format!("DROP TABLE {name}")),
            Effect::Schema(schema),
        )
    }

    fn create_index(&mut self) -> Statement {
        let table = self.table();
        let columns = self.some_columns(&table.columns, 3);
        let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        let unique = if self.chance(25) { "UNIQUE " } else { "" };
        let on = format!("ON {} ({})", table.name, names.join(", "));
        if self.schema.indexes.len() >= MAXIMUM_INDEXES || self.chance(10) {
            // O nome já é de uma tabela.
            let sql = Sql::same(format!("CREATE {unique}INDEX {} {on}", table.name));
            return Statement::new(sql, Check::Success);
        }
        let name = self.new_name("i");
        let sql = Sql::same(format!("CREATE {unique}INDEX {name} {on}"));
        let mut schema = self.schema.clone();
        schema.indexes.push((name, table.name));
        Statement::changing(sql, Effect::Schema(schema))
    }

    fn drop_index(&mut self) -> Statement {
        if self.schema.indexes.is_empty() || self.chance(20) {
            let condition = self.pick(&["", "IF EXISTS "], str::to_owned);
            let sql = Sql::same(format!("DROP INDEX {condition}ausente"));
            return Statement::new(sql, Check::Success);
        }
        let mut schema = self.schema.clone();
        let position = self.random.below(schema.indexes.len());
        let (name, _) = schema.indexes.remove(position);
        Statement::changing(
            Sql::same(format!("DROP INDEX {name}")),
            Effect::Schema(schema),
        )
    }

    /// De uma a `maximum` colunas, sem repetir e em ordem sorteada.
    fn some_columns(&mut self, columns: &[Column], maximum: usize) -> Vec<Column> {
        let mut remaining = columns.to_vec();
        let count = 1 + self.random.below(maximum.min(remaining.len()));
        (0..count)
            .map(|_| remaining.remove(self.random.below(remaining.len())))
            .collect()
    }

    fn insert(&mut self, table: &Table) -> Statement {
        let has_list = self.chance(40);
        let columns = if has_list {
            self.some_columns(&table.columns, table.columns.len())
        } else {
            table.columns.clone()
        };
        let has_extra_value = self.chance(1);
        let mut rows = Vec::new();
        for _ in 0..1 + self.random.below(6) {
            let mut values: Vec<Sql> = columns
                .iter()
                .map(|column| self.stored_value(column))
                .collect();
            if has_extra_value {
                values.push(Sql::same("1"));
            }
            let values = Sql::join(&values, ", ");
            rows.push(sql!("({})", values));
        }
        let mut target = self.table_name(table);
        if has_list {
            let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
            target.push_str(&format!(" ({})", names.join(", ")));
        }
        let target = Sql::same(target);
        let rows = Sql::join(&rows, ", ");
        Statement::new(
            sql!("INSERT INTO {} VALUES {}", target, rows),
            Check::Affected,
        )
    }

    /// Um valor fixo para uma coluna: quase sempre do tipo dela, às vezes `NULL` ou de outro tipo.
    fn stored_value(&mut self, column: &Column) -> Sql {
        if self.random.below(400) == 0 && column.kind != Kind::Text {
            return Sql::same("'x'");
        }
        if self.random.below(400) == 0 && column.kind.value_type() == Type::Integer {
            return Sql::same("1.5");
        }
        if self.chance(if column.is_not_null { 1 } else { 12 }) {
            return Sql::same("NULL");
        }
        let nothing = Scope::default();
        if self.chance(85) {
            return self.literal(column.kind);
        }
        self.assigned(&nothing, column)
    }

    /// O que uma coluna pode receber sem sair do tamanho que as contas supõem.
    fn assigned(&mut self, scope: &Scope, column: &Column) -> Sql {
        if self.chance(35) {
            return self.literal(column.kind);
        }
        let number = self.integer(scope, 2);
        match column.kind {
            Kind::Integer => sql!("({}) % 1000", number),
            Kind::Wide => self.checked(scope),
            Kind::Real if self.chance(30) => number,
            Kind::Real => {
                let left = self.leaf(scope, Kind::Real);
                let right = self.nonzero_real();
                match self.random.below(3) {
                    0 => sql!("{} + {}", left, right),
                    1 => sql!("{} - {}", left, right),
                    _ => sql!("{} / {}", left, right),
                }
            }
            Kind::Text => {
                let left = self.leaf(scope, Kind::Text);
                let right = self.literal(Kind::Text);
                sql!("{} || {}", left, right)
            }
            Kind::Boolean => self.condition(scope, 1),
        }
    }

    fn update(&mut self) -> Statement {
        let table = self.table();
        let scope = scope_of(&table, &table.name);
        let mut assignments = Vec::new();
        for column in self.some_columns(&table.columns, 2) {
            let value = if !column.is_not_null && self.chance(8) {
                Sql::same("NULL")
            } else {
                self.assigned(&scope, &column)
            };
            let name = Sql::same(&column.name);
            assignments.push(sql!("{} = {}", name, value));
        }
        // O SQLite atualiza na ordem da leitura. Sem índice ela é a da tabela, como aqui, e a ordem
        // decide se um valor único ainda está ocupado.
        let name = self.table_name(&table);
        let target = Sql::split(&name, format!("{name} NOT INDEXED"));
        let assignments = Sql::join(&assignments, ", ");
        let filter = self.filter(&scope, 80);
        Statement::new(
            sql!("UPDATE {} SET {}{}", target, assignments, filter),
            Check::Affected,
        )
    }

    fn delete(&mut self) -> Statement {
        let table = self.table();
        let scope = scope_of(&table, &table.name);
        let name = Sql::same(self.table_name(&table));
        let filter = self.filter(&scope, 96);
        Statement::new(sql!("DELETE FROM {}{}", name, filter), Check::Affected)
    }

    fn filter(&mut self, scope: &Scope, percent: usize) -> Sql {
        if !self.chance(percent) {
            return Sql::same("");
        }
        let condition = self.condition(scope, 2);
        sql!(" WHERE {}", condition)
    }

    fn select(&mut self) -> Statement {
        if self.chance(4) {
            return self.select_without_table();
        }
        let source = self.source();
        if self.chance(40) {
            return self.grouped_select(source);
        }
        self.plain_select(source)
    }

    /// Uma tabela ou até três juntas.
    fn source(&mut self) -> Source {
        let table = self.table();
        if self.chance(60) {
            let alias = self.chance(30);
            let scope = scope_of(&table, if alias { "z" } else { &table.name });
            let mut from = self.table_name(&table);
            if alias {
                from.push_str(self.pick(&[" z", " AS z"], |text| text));
            }
            return Source {
                from: Sql::same(from),
                scope,
                unique: table.has_key.then_some("c0"),
            };
        }

        let mut scope = scope_of(&table, "j0");
        let mut from = Sql::same(format!("{} j0", self.table_name(&table)));
        for position in 1..=1 + usize::from(self.chance(30)) {
            let table = self.table();
            let is_used = scope
                .columns
                .iter()
                .any(|other| other.qualifier == table.name);
            let alias = format!("j{position}");
            let (reference, qualifier) = if !is_used && self.chance(30) {
                (table.name.clone(), table.name.clone())
            } else {
                (format!("{} {alias}", self.table_name(&table)), alias)
            };
            let joined = scope_of(&table, &qualifier);
            let condition = self.join_condition(&scope, &joined, table.has_key);
            scope.columns.extend(joined.columns);
            let join = self.pick(
                &["JOIN", "INNER JOIN", "LEFT JOIN", "LEFT OUTER JOIN"],
                Sql::same,
            );
            let reference = Sql::same(reference);
            from = sql!("{} {} {} ON {}", from, join, reference, condition);
        }
        Source {
            from,
            scope,
            unique: None,
        }
    }

    /// Quase sempre uma igualdade entre uma coluna de cada lado, às vezes com mais uma condição: é o
    /// que o índice da tabela nova atende.
    fn join_condition(&mut self, outer: &Scope, inner: &Scope, has_key: bool) -> Sql {
        let mut both = outer.clone();
        both.is_qualified = true;
        both.columns.extend(inner.columns.iter().cloned());
        let position = if has_key && self.chance(50) {
            0
        } else {
            self.random.below(inner.columns.len())
        };
        let new = &inner.columns[position];
        let wanted = new.column.kind.value_type();
        let partners: Vec<&ScopeColumn> = outer
            .columns
            .iter()
            .filter(|old| {
                let found = old.column.kind.value_type();
                found == wanted || (is_number(found) && is_number(wanted))
            })
            .collect();
        if partners.is_empty() || self.chance(15) {
            return self.condition(&both, 1);
        }
        let old = partners[self.random.below(partners.len())];
        let old = Sql::same(format!("{}.{}", old.qualifier, old.column.name));
        let new = Sql::same(format!("{}.{}", new.qualifier, new.column.name));
        let equality = if self.chance(50) {
            sql!("{} = {}", new, old)
        } else {
            sql!("{} = {}", old, new)
        };
        if self.chance(85) {
            return equality;
        }
        let more = self.predicate(&both);
        sql!("{} AND {}", equality, more)
    }

    fn plain_select(&mut self, source: Source) -> Statement {
        let Source {
            from,
            scope,
            unique,
        } = source;
        let mut query = Query {
            is_distinct: self.chance(15),
            items: Vec::new(),
            types: Vec::new(),
            aliases: Vec::new(),
            can_fail: false,
        };
        for _ in 0..1 + self.random.below(4) {
            if self.chance(20) {
                let qualifier = scope.columns[self.random.below(scope.columns.len())]
                    .qualifier
                    .clone();
                let qualified = format!("{qualifier}.*");
                let item = self.pick(&["*", &qualified], Sql::same);
                let is_everything = item.pagebase == "*";
                query.types.extend(
                    scope
                        .columns
                        .iter()
                        .filter(|column| is_everything || column.qualifier == qualifier)
                        .map(|column| column.column.kind.value_type()),
                );
                query.items.push(item);
                continue;
            }
            let (item, value_type) = if self.chance(6) {
                query.can_fail = true;
                (self.checked(&scope), Type::Integer)
            } else if self.chance(2) {
                (Sql::same("NULL"), Type::Text)
            } else {
                let kind = self.pick(&Kind::ALL, |kind| kind);
                (self.expression(&scope, kind), kind.value_type())
            };
            query.push(self, item, value_type);
        }
        // O nome sem a tabela, existindo em mais de uma, os dois bancos recusam.
        let is_shared = scope
            .columns
            .iter()
            .filter(|c| c.column.name == "c0")
            .count()
            > 1;
        if is_shared && self.chance(2) {
            query.items.push(Sql::same("c0"));
            query.types.push(Type::Integer);
        }

        let percent = if unique.is_some() { 50 } else { 30 };
        let filter = self.filter(&scope, percent);
        let head = query.head(&from);
        let sql = sql!("{}{}", head, filter);
        // Com `DISTINCT`, só o que está na saída ordena.
        let scope = (!query.is_distinct).then_some(&scope);
        let unique = if query.is_distinct { None } else { unique };
        self.finish(sql, query, scope, unique)
    }

    /// O `ORDER BY` e o `LIMIT`. `scope` traz as colunas que também podem ordenar.
    fn finish(
        &mut self,
        mut sql: Sql,
        query: Query,
        scope: Option<&Scope>,
        unique: Option<&str>,
    ) -> Statement {
        let mut order = RowOrder::Any;
        if self.chance(75) {
            order = RowOrder::Total;
            let keys = self.total_order(scope, unique, query.types.len(), &query.aliases);
            sql = sql!("{} ORDER BY {}", sql, keys);
        }
        // Com `LIMIT` cada banco calcula as linhas que quiser, e só um poderia falhar.
        if !query.can_fail && self.chance(35) {
            let limit = self.limit();
            sql = sql!("{}{}", sql, limit);
            if order == RowOrder::Any {
                order = RowOrder::OnlyCount;
            }
        }
        Statement::new(
            sql,
            Check::Rows {
                types: query.types,
                order,
            },
        )
    }

    /// Com `GROUP BY`, `HAVING` ou só agregadas. Fora de agregada, só aparece o que o grupo tem.
    fn grouped_select(&mut self, source: Source) -> Statement {
        let Source { from, scope, .. } = source;
        let keys: Vec<(Sql, Type)> = (0..self.pick(&[0, 1, 1, 1, 2, 2, 2, 2], |count| count))
            .map(|_| self.group_key(&scope))
            .collect();
        let mut query = Query {
            is_distinct: self.chance(8),
            items: Vec::new(),
            types: Vec::new(),
            aliases: Vec::new(),
            can_fail: false,
        };
        // Onde cada chave apareceu na saída, para o `GROUP BY` poder citar posição ou apelido.
        let mut shown: Vec<Option<(usize, Option<Sql>)>> = vec![None; keys.len()];
        for _ in 0..1 + self.random.below(4) {
            let position = query.items.len();
            if !keys.is_empty() && self.chance(45) {
                let chosen = self.random.below(keys.len());
                let (key, value_type) = keys[chosen].clone();
                if self.chance(15) {
                    let item = sql!("({}) IS NULL", key);
                    query.push(self, item, Type::Boolean);
                    continue;
                }
                let aliases = query.aliases.len();
                query.push(self, key, value_type);
                let alias = query.aliases.get(aliases).cloned();
                shown[chosen] = Some((position + 1, alias));
                continue;
            }
            if self.chance(4) {
                query.can_fail = true;
                let argument = self.checked(&scope);
                let item = sql!("count({})", argument);
                query.push(self, item, Type::Integer);
                continue;
            }
            let (item, value_type) = self.aggregate(&scope);
            query.push(self, item, value_type);
        }

        let mut filter = self.filter(&scope, 25);
        // Agregada no `WHERE` e agregada dentro de outra os dois recusam.
        if self.chance(1) {
            filter = Sql::same(" WHERE count(*) > 0");
        }
        if self.chance(1) {
            query.items.push(Sql::same("sum(count(*))"));
            query.types.push(Type::Integer);
        }
        let head = query.head(&from);
        let mut sql = sql!("{}{}", head, filter);
        if !keys.is_empty() {
            let mut group = Vec::new();
            for ((key, _), shown) in keys.iter().zip(shown) {
                group.push(match shown {
                    Some((_, Some(alias))) if self.chance(30) => alias,
                    Some((position, _)) if self.chance(30) => Sql::same(position.to_string()),
                    _ => key.clone(),
                });
            }
            let group = Sql::join(&group, ", ");
            sql = sql!("{} GROUP BY {}", sql, group);
        }
        // Sem `GROUP BY` e sem agregada na saída, só o `HAVING` faz o grupo.
        let has_aggregate = query.items.iter().any(|item| {
            ["count(", "sum(", "avg(", "min(", "max("]
                .iter()
                .any(|name| item.pagebase.contains(name))
        });
        // O `HAVING` sobre a chave pode ser aplicado antes de agrupar, e aí a conta que falha nem roda.
        if (keys.is_empty() && !has_aggregate) || (!query.can_fail && self.chance(60)) {
            let having = self.having(&scope, &keys, 1);
            sql = sql!("{} HAVING {}", sql, having);
        }
        self.finish(sql, query, None, None)
    }

    /// Uma coluna ou uma conta sobre ela. Nunca só valor fixo, que no `GROUP BY` seria posição ou erro.
    fn group_key(&mut self, scope: &Scope) -> (Sql, Type) {
        let chosen = &scope.columns[self.random.below(scope.columns.len())];
        let kind = chosen.column.kind;
        let value_type = kind.value_type();
        let column = Sql::same(format!("{}.{}", chosen.qualifier, chosen.column.name));
        match self.random.below(10) {
            6 if value_type == Type::Integer => (sql!("({} % 3)", column), Type::Integer),
            6 if kind == Kind::Text => (sql!("({} || 'x')", column), Type::Text),
            7 => (sql!("({} IS NULL)", column), Type::Boolean),
            8 if kind == Kind::Text => (sql!("length({})", column), Type::Integer),
            9 => {
                let other = self.literal(kind);
                (sql!("coalesce({}, {})", column, other), value_type)
            }
            _ => (column, value_type),
        }
    }

    /// A agregada e o tipo dela. `SUM` e `AVG` não pegam os inteiros grandes: o SQLite estoura na soma
    /// parcial, e aqui só no total.
    fn aggregate(&mut self, scope: &Scope) -> (Sql, Type) {
        match self.random.below(12) {
            0 => (Sql::same("count(*)"), Type::Integer),
            1 | 2 => {
                let kind = self.pick(&Kind::ALL, |kind| kind);
                let argument = self.expression(scope, kind);
                (sql!("count({})", argument), Type::Integer)
            }
            3 | 4 => {
                let argument = self.integer(scope, 1);
                (sql!("sum({})", argument), Type::Integer)
            }
            5 => {
                let argument = self.real(scope, 1);
                (sql!("sum({})", argument), Type::Real)
            }
            6 => {
                let argument = self.integer(scope, 1);
                (sql!("avg({})", argument), Type::Real)
            }
            7 => {
                let argument = self.real(scope, 1);
                (sql!("avg({})", argument), Type::Real)
            }
            choice => {
                let kind = self.pick(
                    &[Kind::Integer, Kind::Wide, Kind::Real, Kind::Text],
                    |kind| kind,
                );
                let argument = self.expression(scope, kind);
                let function = Sql::same(if choice < 10 { "min" } else { "max" });
                (sql!("{}({})", function, argument), kind.value_type())
            }
        }
    }

    fn having(&mut self, scope: &Scope, keys: &[(Sql, Type)], depth: usize) -> Sql {
        if depth > 0 && self.chance(30) {
            let left = self.having(scope, keys, depth - 1);
            if self.chance(30) {
                return sql!("NOT ({})", left);
            }
            let right = self.having(scope, keys, depth - 1);
            let joiner = self.pick(&["AND", "OR"], Sql::same);
            return sql!("({} {} {})", left, joiner, right);
        }
        // Mais desigualdade que igualdade, para sobrar grupo.
        let operator = self.pick(&["=", "<>", "<=", ">=", "<=", ">=", "<", ">"], Sql::same);
        match self.random.below(if keys.is_empty() { 4 } else { 6 }) {
            0 => {
                let number = Sql::same(self.random.below(4).to_string());
                sql!("count(*) {} {}", operator, number)
            }
            1 => {
                let argument = self.integer(scope, 1);
                let function = self.pick(&["sum", "avg", "min", "max"], Sql::same);
                let number = self.literal(Kind::Integer);
                sql!("{}({}) {} {}", function, argument, operator, number)
            }
            2 => {
                let kind = self.pick(&[Kind::Real, Kind::Text], |kind| kind);
                let argument = self.column(scope, Some(kind));
                let function = self.pick(&["min", "max"], Sql::same);
                let fixed = self.literal(kind);
                sql!("{}({}) {} {}", function, argument, operator, fixed)
            }
            3 => {
                let chosen = &scope.columns[self.random.below(scope.columns.len())];
                let column = Sql::same(format!("{}.{}", chosen.qualifier, chosen.column.name));
                let not = Sql::same(if self.chance(50) { "NOT " } else { "" });
                sql!("count({}) {}BETWEEN 1 AND 3", column, not)
            }
            4 => {
                let (key, _) = keys[self.random.below(keys.len())].clone();
                let not = Sql::same(if self.chance(70) { "NOT " } else { "" });
                sql!("({}) IS {}NULL", key, not)
            }
            _ => {
                let (key, value_type) = keys[self.random.below(keys.len())].clone();
                let kind = match value_type {
                    Type::Integer => Kind::Integer,
                    Type::Real => Kind::Real,
                    Type::Text => Kind::Text,
                    Type::Boolean => Kind::Boolean,
                };
                let fixed = self.literal(kind);
                sql!("({}) {} {}", key, operator, fixed)
            }
        }
    }

    fn select_without_table(&mut self) -> Statement {
        let nothing = Scope::default();
        let kind = self.pick(&Kind::ALL, |kind| kind);
        let (item, value_type) = if self.chance(40) {
            (self.checked(&nothing), Type::Integer)
        } else {
            (self.expression(&nothing, kind), kind.value_type())
        };
        Statement::new(
            sql!("SELECT {}", item),
            Check::Rows {
                types: vec![value_type],
                order: RowOrder::Total,
            },
        )
    }

    /// Até duas chaves quaisquer e, no fim, o que desempata: a chave primária ou todas as colunas de
    /// saída. Linhas que ainda empatam são iguais.
    fn total_order(
        &mut self,
        scope: Option<&Scope>,
        unique: Option<&str>,
        outputs: usize,
        aliases: &[Sql],
    ) -> Sql {
        let mut keys = Vec::new();
        for _ in 0..self.random.below(3) {
            let choice = self.random.below(4);
            let key = match (choice, scope) {
                (1, _) if !aliases.is_empty() => aliases[self.random.below(aliases.len())].clone(),
                (2, Some(scope)) => {
                    // Um valor fixo sozinho seria a posição de uma coluna ou um erro.
                    let kind = self.pick(&Kind::ALL, |kind| kind);
                    let (first, second) = (self.expression(scope, kind), self.literal(kind));
                    sql!("coalesce({}, {})", first, second)
                }
                // Sem coluna do tipo, `column` daria um valor fixo.
                (3, Some(scope)) => self.column(scope, None),
                _ => Sql::same((1 + self.random.below(outputs)).to_string()),
            };
            keys.push(self.directed(key));
        }
        if let Some(unique) = unique {
            let key = self.directed(Sql::same(unique));
            keys.push(key);
        } else {
            for position in 1..=outputs {
                let key = self.directed(Sql::same(position.to_string()));
                keys.push(key);
            }
        }
        Sql::join(&keys, ", ")
    }

    fn directed(&mut self, key: Sql) -> Sql {
        let direction = self.pick(
            &[
                ("", " NULLS LAST"),
                (" ASC", " ASC NULLS LAST"),
                (" DESC", " DESC NULLS FIRST"),
            ],
            |(pagebase, sqlite)| Sql::split(pagebase, sqlite),
        );
        sql!("{}{}", key, direction)
    }

    fn limit(&mut self) -> Sql {
        let limit = self.random.below(12);
        let offset = self.random.below(6);
        match self.random.below(4) {
            0 => Sql::split(
                format!(" OFFSET {offset}"),
                format!(" LIMIT -1 OFFSET {offset}"),
            ),
            1 => Sql::same(format!(" LIMIT {limit} OFFSET {offset}")),
            _ => Sql::same(format!(" LIMIT {limit}")),
        }
    }

    fn literal(&mut self, kind: Kind) -> Sql {
        match kind {
            Kind::Integer => {
                let limit = if self.chance(80) { 12 } else { 1000 };
                let number = self.random.below(2 * limit + 1) as i64 - limit as i64;
                Sql::same(number.to_string())
            }
            Kind::Wide => self.pick(&WIDE_NUMBERS, Sql::same),
            // Múltiplo de um quarto é exato em binário: a leitura do número não pode divergir.
            Kind::Real => {
                let quarters = self.random.below(97) as f64 - 48.0;
                let number = if quarters == 0.0 { 0.0 } else { quarters / 4.0 };
                Sql::same(format!("{number:?}"))
            }
            Kind::Text => self.pick(&TEXTS, |text| Sql::same(quoted(text))),
            Kind::Boolean => self.pick(&["TRUE", "FALSE"], Sql::same),
        }
    }

    fn nonzero_integer(&mut self) -> Sql {
        self.pick(&["2", "3", "7", "-1", "-4", "10"], Sql::same)
    }

    fn nonzero_real(&mut self) -> Sql {
        self.pick(&["0.5", "-1.25", "3.0", "10.0", "-2.0"], Sql::same)
    }

    /// Uma coluna do tipo pedido, com o nome da tabela quando ele é preciso e às vezes sem precisar.
    /// Sem coluna assim, um valor fixo.
    fn column(&mut self, scope: &Scope, kind: Option<Kind>) -> Sql {
        let candidates: Vec<&ScopeColumn> = scope
            .columns
            .iter()
            .filter(|column| kind.is_none_or(|kind| column.column.kind == kind))
            .collect();
        if candidates.is_empty() {
            return self.literal(kind.unwrap_or(Kind::Integer));
        }
        let chosen = candidates[self.random.below(candidates.len())];
        let name = &chosen.column.name;
        let is_shared = scope
            .columns
            .iter()
            .filter(|other| other.column.name == *name)
            .count()
            > 1;
        if is_shared || scope.is_qualified || self.chance(25) {
            return Sql::same(format!("{}.{name}", chosen.qualifier));
        }
        Sql::same(name)
    }

    /// Nunca o `NULL` escrito: ele não tem tipo, e o do resultado dependeria do resto da conta. Os
    /// `NULL` das contas vêm das colunas.
    fn leaf(&mut self, scope: &Scope, kind: Kind) -> Sql {
        if self.chance(68) {
            return self.column(scope, Some(kind));
        }
        self.literal(kind)
    }

    fn expression(&mut self, scope: &Scope, kind: Kind) -> Sql {
        match kind {
            Kind::Integer => self.integer(scope, 3),
            Kind::Wide => self.column(scope, Some(Kind::Wide)),
            Kind::Real => self.real(scope, 3),
            Kind::Text => self.text(scope, 2),
            Kind::Boolean => self.condition(scope, 2),
        }
    }

    /// Às vezes sem parênteses, para a precedência também ser comparada. Só vale para `+`, `-` e `*`:
    /// reagrupar esses não muda o tipo nem cria divisão por zero.
    fn chained(&mut self, chain: Sql) -> Sql {
        if self.chance(40) {
            return chain;
        }
        sql!("({})", chain)
    }

    fn integer(&mut self, scope: &Scope, depth: usize) -> Sql {
        if depth == 0 {
            return self.leaf(scope, Kind::Integer);
        }
        let choice = self.random.below(12);
        if choice < 4 {
            return self.leaf(scope, Kind::Integer);
        }
        let left = self.integer(scope, depth - 1);
        match choice {
            4 => {
                let right = self.integer(scope, depth - 1);
                self.chained(sql!("{} + {}", left, right))
            }
            5 => {
                let right = self.integer(scope, depth - 1);
                self.chained(sql!("{} - {}", left, right))
            }
            6 => {
                let right = self.leaf(scope, Kind::Integer);
                self.chained(sql!("{} * {}", right, left))
            }
            7 => {
                let right = self.nonzero_integer();
                sql!("(({}) / {})", left, right)
            }
            8 => {
                let right = self.leaf(scope, Kind::Integer);
                sql!("(({}) % (abs({}) + 1))", left, right)
            }
            9 => sql!("(- ({}))", left),
            10 => {
                let right = self.leaf(scope, Kind::Integer);
                sql!("coalesce({}, NULL, abs({}))", left, right)
            }
            _ => {
                let text = self.text(scope, 1);
                sql!("length({})", text)
            }
        }
    }

    /// Sempre com um `REAL` de um lado, então o resultado é `REAL` nos dois bancos.
    fn real(&mut self, scope: &Scope, depth: usize) -> Sql {
        if depth == 0 {
            return self.leaf(scope, Kind::Real);
        }
        let choice = self.random.below(10);
        if choice < 4 {
            return self.leaf(scope, Kind::Real);
        }
        let left = self.real(scope, depth - 1);
        let right = if self.chance(50) {
            self.leaf(scope, Kind::Integer)
        } else {
            self.leaf(scope, Kind::Real)
        };
        match choice {
            4 => self.chained(sql!("{} + {}", left, right)),
            5 => self.chained(sql!("{} - {}", right, left)),
            6 => self.chained(sql!("{} * {}", left, right)),
            7 => sql!("(({}) / (abs({}) + 1))", left, right),
            8 => sql!("abs(- ({}))", left),
            _ => {
                // Com tipos misturados o resultado aqui é `REAL`; o SQLite devolveria o inteiro.
                let mixed = sql!("coalesce({}, {})", right, left);
                Sql::split(mixed.pagebase, format!("(0.0 + {})", mixed.sqlite))
            }
        }
    }

    fn text(&mut self, scope: &Scope, depth: usize) -> Sql {
        let choice = self.random.below(10);
        if depth == 0 || choice < 6 {
            return self.leaf(scope, Kind::Text);
        }
        let left = self.text(scope, depth - 1);
        let right = self.leaf(scope, Kind::Text);
        if choice < 8 {
            return sql!("({} || {})", left, right);
        }
        sql!("coalesce(NULL, {}, {})", left, right)
    }

    fn condition(&mut self, scope: &Scope, depth: usize) -> Sql {
        let choice = self.random.below(10);
        if depth == 0 || choice < 5 {
            return self.predicate(scope);
        }
        let left = self.condition(scope, depth - 1);
        if choice == 5 {
            return sql!("NOT {}", left);
        }
        let right = self.condition(scope, depth - 1);
        let chain = if choice < 8 {
            sql!("{} AND {}", left, right)
        } else {
            sql!("{} OR {}", left, right)
        };
        self.chained(chain)
    }

    fn predicate(&mut self, scope: &Scope) -> Sql {
        let kind = self.pick(&Kind::ALL, |kind| kind);
        let not = Sql::same(if self.chance(30) { "NOT " } else { "" });
        match self.random.below(12) {
            // Coluna contra valor fixo, dos dois lados: é o que o índice atende.
            0..4 => {
                let column = self.column(scope, Some(kind));
                let fixed = self.comparable_literal(kind);
                let operator = self.comparison();
                if self.chance(30) {
                    return sql!("{} {} {}", fixed, operator, column);
                }
                sql!("{} {} {}", column, operator, fixed)
            }
            4 => {
                let left = self.operand(scope, kind);
                let right = self.operand(scope, comparable(kind));
                let operator = self.comparison();
                sql!("{} {} {}", left, operator, right)
            }
            5..7 => {
                let operand = self.column(scope, Some(kind));
                let low = self.comparable_literal(kind);
                let high = self.comparable_literal(kind);
                sql!("{} {}BETWEEN {} AND {}", operand, not, low, high)
            }
            7 | 8 => {
                let operand = self.operand(scope, kind);
                let mut list = Vec::new();
                for _ in 0..1 + self.random.below(4) {
                    list.push(if self.chance(6) {
                        Sql::same("NULL")
                    } else {
                        self.comparable_literal(kind)
                    });
                }
                let list = Sql::join(&list, ", ");
                sql!("{} {}IN ({})", operand, not, list)
            }
            9 => {
                let text = self.text(scope, 1);
                let pattern = if self.chance(4) {
                    "NULL".to_owned()
                } else {
                    self.pick(&PATTERNS, quoted)
                };
                let pattern = Sql::split(&pattern, format!("{pattern} ESCAPE '\\'"));
                sql!("{} {}LIKE {}", text, not, pattern)
            }
            10 => {
                let operand = self.operand(scope, kind);
                sql!("{} IS {}NULL", operand, not)
            }
            _ => self.column(scope, Some(Kind::Boolean)),
        }
    }

    fn comparison(&mut self) -> Sql {
        self.pick(&["=", "=", "<>", "!=", "<", "<=", ">", ">="], Sql::same)
    }

    fn operand(&mut self, scope: &Scope, kind: Kind) -> Sql {
        if self.chance(4) {
            return Sql::same("NULL");
        }
        match kind {
            Kind::Integer => self.integer(scope, 1),
            Kind::Real => self.real(scope, 1),
            Kind::Text => self.text(scope, 1),
            Kind::Wide => self.leaf(scope, Kind::Wide),
            Kind::Boolean => {
                let condition = self.predicate(scope);
                sql!("({})", condition)
            }
        }
    }

    /// `INTEGER` e `REAL` se comparam entre si, e o planejador trata os dois casos de forma diferente.
    fn comparable_literal(&mut self, kind: Kind) -> Sql {
        if self.chance(30) {
            return self.literal(comparable(kind));
        }
        self.literal(kind)
    }

    /// Conta inteira que pode estourar ou dividir por zero. O SQLite devolveria `REAL` ou `NULL`; o
    /// texto dele troca isso por uma conta que ele recusa.
    fn checked(&mut self, scope: &Scope) -> Sql {
        let left = self.checked_operand(scope);
        let right = self.checked_operand(scope);
        let operator = self.pick(&["+", "-", "*", "/", "%"], |text| text);
        let pagebase = format!("({} {operator} {})", left.pagebase, right.pagebase);
        let (left, right) = (left.sqlite, right.sqlite);
        let by_zero = if operator == "/" || operator == "%" {
            format!("WHEN {left} IS NOT NULL AND {right} = 0 THEN {SQLITE_FAILURE} ")
        } else {
            String::new()
        };
        // `MIN % -1` é zero nos dois bancos; nas outras, `REAL` quer dizer que estourou.
        let sqlite = format!(
            "(CASE {by_zero}WHEN typeof({left} {operator} {right}) = 'real' THEN {SQLITE_FAILURE} ELSE {left} {operator} {right} END)"
        );
        Sql { pagebase, sqlite }
    }

    fn checked_operand(&mut self, scope: &Scope) -> Sql {
        if self.chance(35) {
            return self.leaf(scope, Kind::Wide);
        }
        self.leaf(scope, Kind::Integer)
    }
}

/// O outro tipo que se compara com este.
fn comparable(kind: Kind) -> Kind {
    match kind {
        Kind::Integer => Kind::Real,
        Kind::Real => Kind::Integer,
        Kind::Wide => Kind::Integer,
        Kind::Text | Kind::Boolean => kind,
    }
}

fn scope_of(table: &Table, qualifier: &str) -> Scope {
    let columns = table.columns.iter().map(|column| ScopeColumn {
        qualifier: qualifier.to_owned(),
        column: column.clone(),
    });
    Scope {
        columns: columns.collect(),
        is_qualified: false,
    }
}

fn is_number(value_type: Type) -> bool {
    value_type == Type::Integer || value_type == Type::Real
}

fn column_types(columns: &[Column]) -> Vec<Type> {
    columns
        .iter()
        .map(|column| column.kind.value_type())
        .collect()
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}
