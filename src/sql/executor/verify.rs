//! Verificação do banco inteiro: a forma das árvores e o acordo entre tabela e índice.

use super::query::table_rows;
use super::write::index_key;
use crate::error::{DATA_CORRUPTED, Error, Result};
use crate::sql::catalog::{self, EntryKind};
use crate::storage::pager::Pager;
use crate::storage::{btree, check};

/// Só lê. Pára no primeiro problema.
pub fn verify(pager: &Pager) -> Result<()> {
    let entries = catalog::entries(pager)?;
    let mut roots = vec![pager.catalog_root()?];
    roots.extend(entries.iter().map(|entry| entry.root));
    check::check(pager, &roots)?;

    for entry in entries {
        if entry.kind != EntryKind::Table {
            continue;
        }
        // Junta as chaves que os índices deveriam ter e compara em ordem. Buscar cada linha em cada
        // índice releria do arquivo, com a soma, várias páginas por linha.
        // ponytail: as chaves cabem em memória, como a ordenação de uma consulta.
        let table = catalog::table(pager, &entry.name)?;
        let mut expected_keys = vec![Vec::new(); table.indexes.len()];
        for row in table_rows(pager, &table)? {
            let (row_id, row) = row?;
            for (index, keys) in table.indexes.iter().zip(&mut expected_keys) {
                keys.push(index_key(index, row_id, &row));
            }
        }
        for (index, mut keys) in table.indexes.iter().zip(expected_keys) {
            keys.sort_unstable();
            let mut keys = keys.into_iter();
            for entry in btree::range(pager, index.root, b"", None)? {
                if keys.next() != Some(entry?.0) {
                    return Err(disagreement(&index.name));
                }
            }
            if keys.next().is_some() {
                return Err(disagreement(&index.name));
            }
        }
    }
    Ok(())
}

fn disagreement(index: &str) -> Error {
    Error::new(
        DATA_CORRUPTED,
        format!("o índice \"{index}\" não combina com a tabela"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::SimulatedDisk;
    use crate::sql::executor::{initialize, run};
    use crate::sql::parser::parse;
    use crate::value::Value;

    #[test]
    fn index_that_disagrees_with_the_table_is_reported() {
        let mut pager = Pager::open(Box::new(SimulatedDisk::new()), 1000).unwrap();
        initialize(&mut pager).unwrap();
        for statement in parse(
            "CREATE TABLE t (id INTEGER, nome TEXT); CREATE INDEX t_nome ON t (nome);
             INSERT INTO t VALUES (1, 'b'), (2, 'a'), (3, NULL)",
        )
        .unwrap()
        {
            run(&mut pager, statement).unwrap();
        }
        verify(&pager).unwrap();

        let index = catalog::table(&pager, "t").unwrap().indexes.remove(0);
        let key = |row_id, name: Value| index_key(&index, row_id, &[Value::Null, name]);
        let last = key(3, Value::Null);
        let middle = key(1, Value::Text("b".to_owned()));
        let surplus = key(4, Value::Null);
        for missing in [&last, &middle] {
            btree::remove(&mut pager, index.root, missing).unwrap();
            assert_eq!(verify_code(&pager), Some(DATA_CORRUPTED));
            btree::insert(&mut pager, index.root, &surplus, b"").unwrap();
            assert_eq!(verify_code(&pager), Some(DATA_CORRUPTED));
            btree::remove(&mut pager, index.root, &surplus).unwrap();
            btree::insert(&mut pager, index.root, missing, b"").unwrap();
            assert_eq!(verify_code(&pager), None);
        }
        btree::insert(&mut pager, index.root, &surplus, b"").unwrap();
        assert_eq!(verify_code(&pager), Some(DATA_CORRUPTED));
    }

    fn verify_code(pager: &Pager) -> Option<&'static str> {
        verify(pager).err().map(|error| error.code)
    }
}
