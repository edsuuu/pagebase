//! Duzentas mil linhas com índice secundário no disco de verdade, conferidas antes e depois de religar.

use std::fs;
use std::path::Path;
use std::time::Instant;

use pagebase::database::{Database, Outcome};
use pagebase::disk::Random;
use pagebase::value::Value;

const ROWS: usize = 200_000;
const ROWS_PER_TRANSACTION: usize = 1000;
const GROUPS: usize = 1000;

/// Os `id` que a consulta devolve, na ordem dela.
fn select_ids(database: &Database, sql: &str) -> Vec<usize> {
    let response = database.session().execute(sql);
    assert_eq!(response.error, None, "{sql}");
    let [Outcome::Selected { rows, .. }] = response.outcomes.as_slice() else {
        panic!("{sql}: {:?}", response.outcomes);
    };
    rows.iter()
        .map(|row| match row[0] {
            Value::Integer(id) => id as usize,
            _ => panic!("{sql}: {row:?}"),
        })
        .collect()
}

fn check(database: &Database, groups: &[usize]) {
    database.verify().unwrap();
    assert_eq!(select_ids(database, "SELECT count(*) FROM medida"), [ROWS]);
    let ids = select_ids(database, "SELECT id FROM medida");
    assert!(ids.into_iter().eq(0..ROWS));
    for group in [0, 1, GROUPS / 2, GROUPS - 1] {
        let expected: Vec<usize> = (0..ROWS).filter(|id| groups[*id] == group).collect();
        let sql = format!("SELECT id FROM medida WHERE grupo = {group} ORDER BY id");
        assert_eq!(select_ids(database, &sql), expected);
    }
    let last = ROWS - 1;
    let sql = format!("SELECT id FROM medida WHERE id >= {last}");
    assert_eq!(select_ids(database, &sql), [last]);
}

#[test]
fn two_hundred_thousand_rows_with_a_secondary_index() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("volume");
    if directory.exists() {
        fs::remove_dir_all(&directory).unwrap();
    }
    let started = Instant::now();
    let mut random = Random::new(200_000);
    let groups: Vec<usize> = (0..ROWS).map(|_| random.below(GROUPS)).collect();
    let database = Database::open(&directory).unwrap();
    let mut session = database.session();
    let created = session.execute(
        "CREATE TABLE medida (id INTEGER PRIMARY KEY, grupo INTEGER NOT NULL, nome TEXT);
         CREATE INDEX medida_grupo ON medida (grupo)",
    );
    assert_eq!(created.error, None);
    for start in (0..ROWS).step_by(ROWS_PER_TRANSACTION) {
        let rows: Vec<String> = (start..start + ROWS_PER_TRANSACTION)
            .map(|id| format!("({id}, {}, 'medida {id}')", groups[id]))
            .collect();
        let response = session.execute(&format!("INSERT INTO medida VALUES {}", rows.join(",")));
        assert_eq!(response.error, None);
    }
    drop(session);
    let loaded = started.elapsed().as_secs_f64();

    check(&database, &groups);
    drop(database);
    check(&Database::open(&directory).unwrap(), &groups);
    let size = fs::metadata(directory.join("pagebase.db")).unwrap().len();
    fs::remove_dir_all(&directory).unwrap();
    println!(
        "{ROWS} linhas com PRIMARY KEY e índice secundário: carga em {loaded:.1} s, {:.1} s com as conferências, arquivo de {} MiB",
        started.elapsed().as_secs_f64(),
        size >> 20
    );
}
