//! O mesmo roteiro no pagebase e no SQLite: qualquer resposta diferente é defeito.
//!
//! O SQLite não tem os estados de transação do PostgreSQL. Quem os imita é `Oracle`: um erro dentro de
//! `BEGIN` desfaz a transação, e daí até o fim dela tudo é recusado.
//!
//! `PAGEBASE_SEED=n` roda só a semente `n` e mostra o roteiro dela. `PAGEBASE_SEEDS=n` troca a quantidade.

mod generator;

use std::env;
use std::time::Instant;

use generator::{Check, Generator, RowOrder, Statement};
use pagebase::database::{Database, Outcome, Response, Session, TransactionStatus};
use pagebase::disk::SimulatedDisk;
use pagebase::value::{Type, Value, encode_key};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ffi};

const SEEDS: u64 = 300;
const STATEMENTS: usize = 50;
const CHECKPOINT_FRAMES: usize = 8;
const TRANSACTION_FAILED: &str = "25P02";

type Rows = Vec<Vec<Value>>;

#[derive(Debug, PartialEq)]
enum Answer {
    Done,
    Affected(usize),
    Rows(Rows),
    /// Os SQLSTATE que servem para este erro. Vazio quando o SQLite não diz qual regra falhou.
    Refused(Vec<&'static str>),
}

struct Oracle {
    connection: Connection,
    is_failed: bool,
}

impl Oracle {
    fn new() -> Oracle {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("PRAGMA case_sensitive_like = ON")
            .unwrap();
        Oracle {
            connection,
            is_failed: false,
        }
    }

    fn execute(&mut self, statement: &Statement) -> Answer {
        let sql = statement.sql.sqlite.as_str();
        if self.is_failed {
            if !["COMMIT", "END", "ROLLBACK"].contains(&sql) {
                return Answer::Refused(vec![TRANSACTION_FAILED]);
            }
            self.is_failed = false;
            return Answer::Done;
        }
        self.run(statement).unwrap_or_else(|error| {
            if !self.connection.is_autocommit() {
                self.connection.execute_batch("ROLLBACK").unwrap();
                self.is_failed = true;
            }
            Answer::Refused(expected_codes(sql, &error))
        })
    }

    fn run(&self, statement: &Statement) -> rusqlite::Result<Answer> {
        let sql = &statement.sql.sqlite;
        match &statement.check {
            Check::Success => {
                self.connection.execute(sql, [])?;
                Ok(Answer::Done)
            }
            Check::Affected => Ok(Answer::Affected(self.connection.execute(sql, [])?)),
            Check::Rows { types, .. } => {
                let mut prepared = self.connection.prepare(sql)?;
                assert_eq!(prepared.column_count(), types.len(), "{sql}");
                let mut found = prepared.query([])?;
                let mut rows = Rows::new();
                while let Some(row) = found.next()? {
                    rows.push(
                        types
                            .iter()
                            .enumerate()
                            .map(|(index, wanted)| Ok(value(row.get_ref(index)?, *wanted)))
                            .collect::<rusqlite::Result<_>>()?,
                    );
                }
                Ok(Answer::Rows(rows))
            }
        }
    }
}

/// Só o `BOOLEAN` precisa de tradução. Nos outros tipos, um valor de tipo inesperado aparece como
/// divergência.
fn value(found: ValueRef, wanted: Type) -> Value {
    match found {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(0) if wanted == Type::Boolean => Value::Boolean(false),
        ValueRef::Integer(1) if wanted == Type::Boolean => Value::Boolean(true),
        ValueRef::Integer(number) => Value::Integer(number),
        ValueRef::Real(number) => Value::Real(number),
        ValueRef::Text(text) => Value::Text(String::from_utf8(text.to_vec()).unwrap()),
        ValueRef::Blob(_) => panic!("nenhum tipo do pagebase vira BLOB"),
    }
}

/// Qualquer erro fora desta lista é defeito do gerador, e o teste pára para mostrar.
fn expected_codes(sql: &str, error: &rusqlite::Error) -> Vec<&'static str> {
    let code = error
        .sqlite_error()
        .map_or(0, |failure| failure.extended_code.get());
    let message = error.to_string();
    let codes: &[&str] = match code {
        // Em um `UPDATE` de várias linhas cada banco pode parar em uma regra diferente.
        ffi::SQLITE_CONSTRAINT_UNIQUE
        | ffi::SQLITE_CONSTRAINT_PRIMARYKEY
        | ffi::SQLITE_CONSTRAINT_NOTNULL
            if sql.starts_with("UPDATE") =>
        {
            &[]
        }
        ffi::SQLITE_CONSTRAINT_UNIQUE | ffi::SQLITE_CONSTRAINT_PRIMARYKEY => &["23505"],
        // Uma linha pode ter dois erros. O de tipo sai primeiro aqui, antes da conta, e no SQLite só
        // depois da conta e do `NOT NULL`.
        ffi::SQLITE_CONSTRAINT_NOTNULL => &["23502", "42804"],
        ffi::SQLITE_CONSTRAINT_DATATYPE => &["42804"],
        _ if message.contains("ambiguous column name") => &["42702"],
        _ if message.contains("misuse of aggregate") => &["42803"],
        _ if message.contains("integer overflow") && sql.starts_with("INSERT") => {
            &["22003", "22012", "42804"]
        }
        _ if message.contains("integer overflow") => &["22003", "22012"],
        _ if message.contains("no such table") => &["42P01"],
        _ if message.contains("no such index") => &["42704"],
        _ if message.contains("already") => &["42P07"],
        _ if message.contains("values for") || message.contains("values were supplied") => {
            &["42601"]
        }
        _ => panic!("o SQLite recusou o que o gerador emitiu: {message}\n{sql}"),
    };
    codes.to_vec()
}

/// A resposta do pagebase no mesmo formato, ou o que ela tem de errado por si só.
fn answer(statement: &Statement, response: Response) -> Result<Answer, String> {
    if let Some(error) = response.error {
        if !response.outcomes.is_empty() {
            return Err("respondeu e recusou a mesma instrução".to_owned());
        }
        return Ok(Answer::Refused(vec![error.code]));
    }
    let [outcome] = <[Outcome; 1]>::try_from(response.outcomes)
        .map_err(|outcomes| format!("uma instrução teve {} respostas", outcomes.len()))?;
    match (outcome, &statement.check) {
        (Outcome::Inserted(count) | Outcome::Updated(count) | Outcome::Deleted(count), _) => {
            Ok(Answer::Affected(count))
        }
        (Outcome::Selected { columns, rows }, Check::Rows { types, .. }) => {
            let found: Vec<Type> = columns.iter().map(|column| column.column_type).collect();
            if found != *types {
                return Err(format!("as colunas são {found:?} e deveriam ser {types:?}"));
            }
            Ok(Answer::Rows(rows))
        }
        (_, Check::Success) => Ok(Answer::Done),
        (outcome, _) => Err(format!("resposta de outra instrução: {}", outcome.tag())),
    }
}

fn agree(statement: &Statement, found: &Answer, expected: &Answer) -> bool {
    match (found, expected) {
        (Answer::Refused(found), Answer::Refused(expected)) => {
            expected.is_empty() || expected.contains(&found[0])
        }
        (Answer::Rows(found), Answer::Rows(expected)) => {
            let Check::Rows { order, .. } = &statement.check else {
                return false;
            };
            match order {
                RowOrder::Total => found == expected,
                RowOrder::Any => sorted(found) == sorted(expected),
                RowOrder::OnlyCount => found.len() == expected.len(),
            }
        }
        _ => found == expected,
    }
}

fn sorted(rows: &Rows) -> Rows {
    let mut rows = rows.clone();
    rows.sort_by_key(|row| encode_key(row));
    rows
}

#[derive(Debug, Default)]
struct Totals {
    statements: usize,
    refused: usize,
    after_failure: usize,
    selects: usize,
    selects_with_rows: usize,
    ordered: usize,
    rows: usize,
    changed_rows: usize,
    /// Consultas respondidas com pelo menos uma linha, por recurso usado.
    joins: usize,
    left_joins: usize,
    groups: usize,
    havings: usize,
    aggregates: usize,
    distincts: usize,
}

impl Totals {
    fn count(&mut self, statement: &Statement, answer: &Answer) {
        self.statements += 1;
        match answer {
            Answer::Refused(codes) if codes[0] == TRANSACTION_FAILED => self.after_failure += 1,
            Answer::Refused(_) => self.refused += 1,
            Answer::Affected(count) => self.changed_rows += count,
            Answer::Rows(rows) => {
                self.selects += 1;
                self.selects_with_rows += usize::from(!rows.is_empty());
                self.rows += rows.len();
                let is_ordered = matches!(
                    statement.check,
                    Check::Rows {
                        order: RowOrder::Total,
                        ..
                    }
                );
                self.ordered += usize::from(is_ordered && rows.len() > 1);
                if !rows.is_empty() {
                    let sql = &statement.sql.pagebase;
                    let uses = |word: &str| usize::from(sql.contains(word));
                    self.joins += uses(" JOIN ");
                    self.left_joins += uses(" LEFT ");
                    self.groups += uses(" GROUP BY ");
                    self.havings += uses(" HAVING ");
                    self.aggregates += ["count(", "sum(", "avg(", "min(", "max("]
                        .iter()
                        .map(|name| uses(name))
                        .max()
                        .unwrap_or(0);
                    self.distincts += uses("DISTINCT ");
                }
            }
            Answer::Done => {}
        }
    }
}

struct Comparison<'a> {
    seed: u64,
    oracle: Oracle,
    script: Vec<Statement>,
    totals: &'a mut Totals,
}

impl Comparison<'_> {
    /// Roda a instrução nos dois bancos e devolve se ela deu certo. Diferença encerra o teste com o que
    /// é preciso para repetir.
    fn run(&mut self, session: &mut Session, statement: Statement) -> bool {
        self.script.push(statement.clone());
        let expected = self.oracle.execute(&statement);
        let found = answer(&statement, session.execute(&statement.sql.pagebase))
            .unwrap_or_else(|problem| self.fail(&problem));
        if !agree(&statement, &found, &expected) {
            self.fail(&format!("pagebase: {found:?}\nSQLite:   {expected:?}"));
        }
        let is_failed = session.status() == TransactionStatus::Failed;
        let is_open = session.status() == TransactionStatus::Open;
        if is_failed != self.oracle.is_failed || is_open == self.oracle.connection.is_autocommit() {
            self.fail(&format!(
                "a transação ficou em {:?} e no SQLite não",
                session.status()
            ));
        }
        self.totals.count(&statement, &found);
        !matches!(found, Answer::Refused(_))
    }

    fn fail(&self, problem: &str) -> ! {
        self.print_script();
        panic!(
            "divergência na semente {}, instrução {}\n{problem}\nPara repetir: PAGEBASE_SEED={} cargo test --test differential -- --nocapture",
            self.seed,
            self.script.len(),
            self.seed
        );
    }

    fn print_script(&self) {
        for (index, statement) in self.script.iter().enumerate() {
            println!("{:>2} pagebase: {}", index + 1, statement.sql.pagebase);
            if statement.sql.sqlite != statement.sql.pagebase {
                println!("   SQLite:   {}", statement.sql.sqlite);
            }
        }
    }
}

fn open(disk: &SimulatedDisk) -> Database {
    Database::with_disk(Box::new(disk.clone()), CHECKPOINT_FRAMES).unwrap()
}

/// Um roteiro inteiro e, no fim, o conteúdo de todas as tabelas, a verificação de integridade e tudo de
/// novo depois de reabrir o banco.
fn compare(seed: u64, prints_script: bool, totals: &mut Totals) {
    let disk = SimulatedDisk::new();
    let database = open(&disk);
    let mut session = database.session();
    let mut generator = Generator::new(seed);
    let mut comparison = Comparison {
        seed,
        oracle: Oracle::new(),
        script: Vec::new(),
        totals,
    };
    for _ in 0..STATEMENTS {
        let statement = generator.next_statement();
        let is_ok = comparison.run(&mut session, statement.clone());
        generator.observe(&statement, is_ok);
    }
    if let Some(rollback) = generator.close_transaction() {
        comparison.run(&mut session, rollback.clone());
        generator.observe(&rollback, true);
    }
    drop(session);
    let check = |database: &Database, comparison: &mut Comparison| {
        if let Err(error) = database.verify() {
            comparison.fail(&format!("a verificação de integridade acusou: {error}"));
        }
        for statement in generator.read_everything() {
            comparison.run(&mut database.session(), statement);
        }
    };
    check(&database, &mut comparison);
    drop(database);
    check(&open(&disk), &mut comparison);
    if prints_script {
        comparison.print_script();
    }
}

fn number_from(variable: &str) -> Option<u64> {
    let text = env::var(variable).ok()?;
    Some(
        text.parse()
            .unwrap_or_else(|_| panic!("{variable} precisa ser um número")),
    )
}

#[test]
fn same_answers_as_sqlite() {
    let started = Instant::now();
    let mut totals = Totals::default();
    if let Some(seed) = number_from("PAGEBASE_SEED") {
        compare(seed, true, &mut totals);
        return;
    }
    let seeds = number_from("PAGEBASE_SEEDS").unwrap_or(SEEDS);
    for seed in 0..seeds {
        compare(seed, false, &mut totals);
    }
    println!(
        "zero divergência do SQLite {} em {seeds} sementes de {STATEMENTS} instruções, em {:.1} s\n{totals:?}",
        rusqlite::version(),
        started.elapsed().as_secs_f64()
    );

    // Um gerador que só errasse, ou que só lesse tabela vazia, também não divergiria.
    assert!(totals.statements >= seeds as usize * STATEMENTS);
    assert!(totals.refused * 100 >= totals.statements * 3);
    assert!(totals.refused * 100 <= totals.statements * 25);
    assert!(totals.selects_with_rows * 2 > totals.selects);
    assert!(totals.ordered * 5 > totals.selects);
    for (name, count) in [
        ("JOIN", totals.joins),
        ("LEFT JOIN", totals.left_joins),
        ("GROUP BY", totals.groups),
        ("HAVING", totals.havings),
        ("agregadas", totals.aggregates),
        ("DISTINCT", totals.distincts),
    ] {
        assert!(count * 20 > totals.selects, "poucas consultas com {name}");
    }
}
