//! B+tree contra o `BTreeMap` da biblioteca padrão, chave codificada contra a ordem dos valores e
//! queda simulada em cada operação de disco de uma carga de árvores.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::time::Instant;

use pagebase::disk::{CrashMode, Operation, Random, SimulatedDisk};
use pagebase::error::{DATA_CORRUPTED, LIMIT_EXCEEDED, Result};
use pagebase::storage::btree::{self, MAX_ENTRY_SIZE};
use pagebase::storage::check::check;
use pagebase::storage::pager::Pager;
use pagebase::value::{Value, decode_row, decode_row_id, encode_key, encode_row, encode_row_id};

const OPERATIONS: usize = 100_000;
/// Operações entre uma verificação de integridade e outra, junto com o commit.
const CHECK_INTERVAL: usize = 1000;
const DAMAGED_NODES: usize = 10_000;
const CHECKPOINT_FRAMES: usize = 8;

type Model = BTreeMap<Vec<u8>, Vec<u8>>;

fn open(disk: &SimulatedDisk) -> Result<Pager> {
    Pager::open(Box::new(disk.clone()), CHECKPOINT_FRAMES)
}

fn random_bytes(random: &mut Random, length: usize) -> Vec<u8> {
    (0..length).map(|_| random.next_u64() as u8).collect()
}

/// Um terço das chaves tem até 2 bytes, para repetir muito; de vez em quando uma ocupa o registro
/// inteiro.
fn random_key(random: &mut Random) -> Vec<u8> {
    let length = match random.below(30) {
        0 => MAX_ENTRY_SIZE - random.below(3),
        1..=2 => random.below(MAX_ENTRY_SIZE),
        3..=12 => random.below(3),
        _ => 3 + random.below(20),
    };
    let mut key = random_bytes(random, length);
    // Só 8 valores no terceiro byte em diante: assim as chaves longas também se repetem.
    let mut tail = Random::new(random.below(8) as u64);
    for byte in key.iter_mut().skip(2) {
        *byte = tail.next_u64() as u8;
    }
    key
}

fn random_value(random: &mut Random, key: &[u8]) -> Vec<u8> {
    let room = MAX_ENTRY_SIZE - key.len();
    let length = match random.below(20) {
        0 => room,
        1..=2 => random.below(room + 1),
        _ => random.below(60).min(room),
    };
    random_bytes(random, length)
}

fn read_range(pager: &Pager, root: u32, start: &[u8], end: Option<&[u8]>) -> Result<Model> {
    btree::range(pager, root, start, end)?.collect()
}

/// Compara na ordem do cursor: juntar em um mapa antes esconderia chave fora de ordem.
fn assert_same_entries(pager: &Pager, root: u32, model: &Model) {
    let entries: Vec<_> = btree::range(pager, root, b"", None)
        .unwrap()
        .collect::<Result<_>>()
        .unwrap();
    assert!(
        entries.iter().map(|(key, value)| (key, value)).eq(model),
        "a árvore e o modelo têm conteúdos diferentes"
    );
}

#[test]
fn random_operations_match_the_model() {
    let started = Instant::now();
    let disk = SimulatedDisk::new();
    let mut pager = open(&disk).unwrap();
    let root = btree::create(&mut pager).unwrap();
    let mut random = Random::new(2026);
    let mut model = Model::new();
    let mut counts = [0; 4];
    let mut largest = 0;

    for operation in 0..OPERATIONS {
        let key = random_key(&mut random);
        // A árvore cresce em metade do tempo e encolhe na outra, até ter folhas vazias.
        let is_growing = operation / 12_500 % 2 == 0;
        let action = match random.below(10) {
            0 => 3,
            1..=2 => 2,
            3..=4 => usize::from(is_growing),
            _ => usize::from(!is_growing),
        };
        counts[action] += 1;
        match action {
            0 => {
                let value = random_value(&mut random, &key);
                btree::insert(&mut pager, root, &key, &value).unwrap();
                model.insert(key, value);
            }
            1 => {
                // Metade das remoções mira a chave que existe a partir da sorteada.
                let target = match model.range(key.clone()..).next() {
                    Some((existing, _)) if random.below(2) == 0 => existing.clone(),
                    _ => key,
                };
                let removed = btree::remove(&mut pager, root, &target).unwrap();
                assert_eq!(removed, model.remove(&target).is_some());
            }
            2 => {
                let found = btree::get(&pager, root, &key).unwrap();
                assert_eq!(found.as_ref(), model.get(&key));
            }
            _ => {
                let mut end = key.clone();
                if let Some(first) = end.first_mut() {
                    *first = first.saturating_add(random.below(4) as u8);
                }
                let expected: Model = model
                    .iter()
                    .filter(|(other, _)| **other >= key && **other < end)
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                assert_eq!(
                    read_range(&pager, root, &key, Some(&end)).unwrap(),
                    expected
                );
            }
        }

        if (operation + 1) % CHECK_INTERVAL == 0 {
            check(&pager, &[root]).unwrap();
            assert_same_entries(&pager, root, &model);
            largest = largest.max(model.len());
            pager.commit().unwrap();
        }
        if (operation + 1) % (10 * CHECK_INTERVAL) == 0 {
            drop(pager);
            pager = open(&disk).unwrap();
        }
    }

    let [inserts, removals, searches, ranges] = counts;
    println!(
        "{OPERATIONS} operações iguais ao BTreeMap: {inserts} inserções, {removals} remoções, {searches} buscas, {ranges} faixas"
    );
    println!(
        "até {largest} chaves em {} páginas, {} verificações de integridade, em {:.1} s",
        pager.page_count().unwrap(),
        OPERATIONS / CHECK_INTERVAL,
        started.elapsed().as_secs_f64()
    );

    for key in model.keys() {
        assert_eq!(btree::remove(&mut pager, root, key), Ok(true));
    }
    check(&pager, &[root]).unwrap();
    assert_same_entries(&pager, root, &Model::new());
    btree::destroy(&mut pager, root).unwrap();
    check(&pager, &[]).unwrap();
    assert_eq!(
        pager.free_pages().unwrap().len() as u32,
        pager.page_count().unwrap() - 1
    );
}

#[test]
fn largest_entries_split_in_any_order() {
    for order in ["crescente", "decrescente", "sorteada"] {
        for key_size in [2, MAX_ENTRY_SIZE / 2, MAX_ENTRY_SIZE] {
            let mut pager = open(&SimulatedDisk::new()).unwrap();
            let root = btree::create(&mut pager).unwrap();
            let mut random = Random::new(7);
            let mut model = Model::new();
            for step in 0..600_u16 {
                let number = match order {
                    "crescente" => step,
                    "decrescente" => 600 - step,
                    _ => random.next_u64() as u16,
                };
                let mut key = vec![0; key_size];
                key[key_size - 2..].copy_from_slice(&number.to_be_bytes());
                let value = vec![7; MAX_ENTRY_SIZE - key_size];
                btree::insert(&mut pager, root, &key, &value).unwrap();
                model.insert(key, value);
            }
            check(&pager, &[root]).unwrap();
            assert_same_entries(&pager, root, &model);
        }
    }
}

#[test]
fn increasing_row_ids_fill_the_pages() {
    let mut pager = open(&SimulatedDisk::new()).unwrap();
    let root = btree::create(&mut pager).unwrap();
    let entry_size = 100;
    let entries = 5000;
    for row_id in -100..entries - 100 {
        let row = vec![1; entry_size - 8];
        btree::insert(&mut pager, root, &encode_row_id(row_id), &row).unwrap();
    }
    check(&pager, &[root]).unwrap();
    let content = entries as usize * entry_size;
    let file = pager.page_count().unwrap() as usize * 4096;
    assert!(content * 100 / file > 85, "{content} bytes em {file}");
}

#[test]
fn entry_above_the_limit_is_refused_and_changes_nothing() {
    let mut pager = open(&SimulatedDisk::new()).unwrap();
    let root = btree::create(&mut pager).unwrap();
    let error = btree::insert(&mut pager, root, b"k", &[0; MAX_ENTRY_SIZE]).unwrap_err();
    assert_eq!(error.code, LIMIT_EXCEEDED);
    assert_same_entries(&pager, root, &Model::new());
}

/// Uma mentira por vez na árvore de três níveis: o verificador tem de notar cada uma.
#[test]
fn check_notices_each_kind_of_damage() {
    const NEXT_LEAF: usize = 0;
    let mut pager = open(&SimulatedDisk::new()).unwrap();
    let root = btree::create(&mut pager).unwrap();
    for number in 0..200_u8 {
        let mut key = vec![number; 500];
        key[0] = number.wrapping_mul(77);
        btree::insert(&mut pager, root, &key, b"").unwrap();
    }
    // Posição da célula `index` da página, como descrita em docs/formato.md.
    let slot = |index: usize| 10 + 2 * index;
    let cell = |pager: &Pager, number: u32, index: usize| {
        pager.read(number).unwrap().read_u32(slot(index)) as usize & 0xFFFF
    };
    let child = |pager: &Pager, number: u32, index: usize| {
        let page = pager.read(number).unwrap();
        let start = cell(pager, number, index);
        let key_size = page.read_u32(start) as usize & 0xFFFF;
        page.read_u32(start + 4 + key_size)
    };
    // Sem esta chave na folha, o limite dela pode subir um pouco sem que outra regra perceba.
    let second_inner = child(&pager, root, 1);
    let inner_limit = cell(&pager, second_inner, 0) + 4;
    let inner_key = pager.read(second_inner).unwrap().bytes()[inner_limit..][..500].to_vec();
    assert_eq!(btree::remove(&mut pager, root, &inner_key), Ok(true));
    pager.allocate().unwrap();
    let spare = pager.page_count().unwrap() - 1;
    pager.free(spare).unwrap();
    pager.commit().unwrap();
    check(&pager, &[root]).unwrap();

    let inner = child(&pager, root, 0);
    let leaf = child(&pager, inner, 0);
    let second_leaf = child(&pager, inner, 1);
    assert_eq!(pager.read(leaf).unwrap().read_u32(4) & 0xFFFF, 0);

    let first_key = cell(&pager, leaf, 0) + 4;
    let second_key = cell(&pager, second_leaf, 0) + 4;
    let limit = cell(&pager, inner, 1) + 4;
    let child_pointer = limit + 500;
    let count = |number: u32| pager.read(number).unwrap().read_u32(6) as usize & 0xFFFF;
    let last_inner = child(&pager, root, count(root) - 1);
    let last_leaf = child(&pager, last_inner, count(last_inner) - 1);
    let level = 4;
    let cells_start = 8;
    type Damage = (&'static str, u32, usize, u32, &'static str);
    let damages: [Damage; 12] = [
        (
            "limite que deixa chave sem filho",
            second_inner,
            inner_limit + 496,
            u32::MAX,
            "limites",
        ),
        (
            "última folha com seguinte",
            last_leaf,
            NEXT_LEAF,
            leaf,
            "aponta para outra",
        ),
        (
            "chaves fora de ordem",
            leaf,
            first_key,
            u32::MAX,
            "fora de ordem",
        ),
        (
            "chave abaixo do limite",
            second_leaf,
            second_key,
            0,
            "limites",
        ),
        ("limite que esconde chaves", inner, limit, 0, "limites"),
        ("folha pulada", leaf, NEXT_LEAF, 0, "aponta para outra"),
        (
            "filho repetido",
            inner,
            child_pointer,
            leaf,
            "mais de um lugar",
        ),
        (
            "filho na lista livre",
            inner,
            child_pointer,
            spare,
            "mais de um lugar",
        ),
        (
            "filho que não existe",
            inner,
            child_pointer,
            1 << 30,
            "não existe",
        ),
        ("nível errado", leaf, level, 1, "não é o nó"),
        ("área de células errada", leaf, cells_start, 0, "não é o nó"),
        ("página perdida", 0, 20, 0, "não está livre"),
    ];
    for (name, number, offset, value, message) in damages {
        let mut page = pager.read(number).unwrap();
        page.write_u32(offset, value);
        pager.write(number, page);
        let error = check(&pager, &[root]).expect_err(name);
        assert_eq!(error.code, DATA_CORRUPTED);
        assert!(error.message.contains(message), "{name}: {error}");
        pager.rollback();
    }
    check(&pager, &[root]).unwrap();
}

/// O CRC não protege de um arquivo montado de propósito. Página trocada por bytes errados pode dar
/// erro ou resposta errada, nunca pânico nem laço sem fim.
#[test]
fn damaged_nodes_never_panic() {
    let mut pager = open(&SimulatedDisk::new()).unwrap();
    let root = btree::create(&mut pager).unwrap();
    let mut random = Random::new(11);
    for _ in 0..300 {
        let key = random_key(&mut random);
        let value = random_value(&mut random, &key);
        btree::insert(&mut pager, root, &key, &value).unwrap();
    }
    pager.commit().unwrap();
    let page_count = pager.page_count().unwrap();
    let mut accepted = 0;
    for _ in 0..DAMAGED_NODES {
        let number = 1 + random.below(page_count as usize - 1) as u32;
        let mut page = pager.read(number).unwrap();
        let other = 1 + random.below(page_count as usize - 1) as u32;
        let count = (page.read_u32(6) as usize & 0xFFFF).max(1);
        let slot = 10 + 2 * random.below(count);
        let cell = page.read_u32(slot) as usize & 0xFFFF;
        let key_size = page.bytes()[cell];
        match random.below(7) {
            0 => page.bytes_mut()[random.below(10)] = random.next_u64() as u8,
            1 => page.bytes_mut()[cell + random.below(4)] ^= 1 << random.below(8),
            2 => page.write_u32(0, other),
            // Valor de nó interno é o número do filho.
            3 => page.write_u32(cell + 4 + (page.read_u32(cell) as usize & 0xFFFF), other),
            // Troca duas células de lugar no vetor de posições.
            4 => {
                let (left, right) = (slot, 10 + 2 * random.below(count));
                for byte in 0..2 {
                    page.bytes_mut().swap(left + byte, right + byte);
                }
            }
            // Número de células e começo da área juntos: um pode esconder o erro do outro. O nível fica
            // certo, senão ele sozinho já faria a leitura recusar a página.
            5 => page.write_u32(6, random.next_u64() as u32),
            // Passa um byte da chave para o valor: a célula continua do mesmo tamanho.
            _ if key_size > 0 && page.bytes()[cell + 2] < u8::MAX => {
                page.bytes_mut()[cell] -= 1;
                page.bytes_mut()[cell + 2] += 1;
            }
            _ => page.bytes_mut()[cell + 4] ^= 0xFF,
        }
        pager.write(number, page);

        let key = random_key(&mut random);
        let value = random_value(&mut random, &key);
        accepted += usize::from(read_range(&pager, root, b"", None).is_ok());
        let _ = btree::get(&pager, root, &key);
        let _ = btree::remove(&mut pager, root, &key);
        let _ = btree::insert(&mut pager, root, &key, &value);
        let _ = check(&pager, &[root]);
        let _ = btree::destroy(&mut pager, root);
        pager.rollback();
    }
    println!("{DAMAGED_NODES} nós estragados sem pânico; em {accepted} a varredura chegou ao fim");
    check(&pager, &[root]).unwrap();
}

/// A ordem do SQL dentro de um tipo, com `NULL` por último.
fn compare(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Greater,
        (_, Value::Null) => Ordering::Less,
        (Value::Boolean(left), Value::Boolean(right)) => left.cmp(right),
        (Value::Integer(left), Value::Integer(right)) => left.cmp(right),
        (Value::Real(left), Value::Real(right)) => left.partial_cmp(right).unwrap(),
        (Value::Text(left), Value::Text(right)) => left.as_bytes().cmp(right.as_bytes()),
        _ => panic!("tipos diferentes não se comparam: {left:?} e {right:?}"),
    }
}

fn random_values(random: &mut Random) -> [Vec<Value>; 4] {
    let mut integers = vec![i64::MIN, i64::MIN + 1, -256, -1, 0, 1, 255, 256, i64::MAX];
    let mut reals = vec![
        f64::MIN,
        -1.0,
        -f64::MIN_POSITIVE,
        -f64::from_bits(1),
        -0.0,
        0.0,
        f64::from_bits(1),
        f64::MIN_POSITIVE,
        1.0,
        1.0_f64.next_up(),
        f64::MAX,
    ];
    let mut texts: Vec<String> = [
        "", "\0", "\0\0", "\0\u{1}", "a", "a\0", "a\0b", "a\u{1}", "ab",
    ]
    .map(str::to_owned)
    .into();
    for _ in 0..100 {
        integers.push(random.next_u64() as i64);
        integers.push(random.below(100) as i64 - 50);
        let real = f64::from_bits(random.next_u64());
        if real.is_finite() {
            reals.push(real);
        }
        reals.push(random.below(100) as f64 / 4.0 - 12.0);
        let length = random.below(5);
        texts.push(
            (0..length)
                .map(|_| ['\0', '\u{1}', 'a', 'b', 'é', '\u{10FFFF}'][random.below(6)])
                .collect(),
        );
    }
    let mut columns = [
        vec![Value::Boolean(false), Value::Boolean(true)],
        integers.into_iter().map(Value::Integer).collect(),
        reals.into_iter().map(Value::Real).collect(),
        texts.into_iter().map(Value::Text).collect(),
    ];
    for column in &mut columns {
        column.push(Value::Null);
    }
    columns
}

#[test]
fn key_order_is_value_order() {
    let mut random = Random::new(42);
    let columns = random_values(&mut random);
    let mut pairs = 0;
    for column in &columns {
        for left in column {
            for right in column {
                let bytes = encode_key(std::slice::from_ref(left))
                    .cmp(&encode_key(std::slice::from_ref(right)));
                assert_eq!(bytes, compare(left, right), "{left:?} e {right:?}");
                pairs += 1;
            }
        }
    }
    for _ in 0..100_000 {
        let types: Vec<usize> = (0..3).map(|_| random.below(4)).collect();
        let mut draw = || -> Vec<Value> {
            types
                .iter()
                .map(|index| columns[*index][random.below(columns[*index].len())].clone())
                .collect()
        };
        let (left, mut right) = (draw(), draw());
        // Sem isto a primeira coluna quase sempre decide sozinha.
        let equal_columns = pairs % 3;
        right[..equal_columns].clone_from_slice(&left[..equal_columns]);
        let expected = left
            .iter()
            .zip(&right)
            .map(|(left, right)| compare(left, right))
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal);
        let bytes = encode_key(&left).cmp(&encode_key(&right));
        assert_eq!(bytes, expected, "{left:?} e {right:?}");
        pairs += 1;
    }
    println!("ordem da chave igual à dos valores em {pairs} pares");

    let key = |number| encode_key(&[Value::Real(number)]);
    assert_eq!(key(-0.0), key(0.0));
    for value in columns.iter().flatten() {
        let row = [value.clone()];
        assert_eq!(decode_row(&encode_row(&row)), Ok(row.to_vec()));
    }
    for value in &columns[1] {
        if let Value::Integer(number) = value {
            assert_eq!(decode_row_id(encode_row_id(*number)), *number);
        }
    }
}

/// As árvores do banco pelo número da raiz. A raiz de cada uma está na árvore do catálogo.
type Trees = BTreeMap<u32, Model>;

const CRASH_TRANSACTIONS: usize = 25;
/// Quantas imagens sorteadas por ponto nos modos `Random` e `Torn`.
const DRAWS: u64 = 4;

struct Run {
    /// `states[0]` é o banco sem catálogo; `states[n]`, o banco depois do commit `n`.
    states: Vec<Trees>,
    confirmed: usize,
}

fn change_trees(pager: &mut Pager, random: &mut Random, trees: &mut Trees) -> Result<()> {
    if pager.catalog_root()? == 0 {
        let catalog = btree::create(pager)?;
        pager.set_catalog_root(catalog)?;
    }
    let catalog = pager.catalog_root()?;
    if trees.len() < 2 || random.below(8) == 0 {
        let root = btree::create(pager)?;
        btree::insert(pager, catalog, &root.to_be_bytes(), b"")?;
        trees.insert(root, Model::new());
    }
    let roots: Vec<u32> = trees.keys().copied().collect();
    let root = roots[random.below(roots.len())];
    if trees.len() > 3 {
        btree::destroy(pager, root)?;
        btree::remove(pager, catalog, &root.to_be_bytes())?;
        trees.remove(&root);
        return Ok(());
    }
    let Some(model) = trees.get_mut(&root) else {
        return Ok(());
    };
    for _ in 0..12 {
        let key = random_bytes(random, 1);
        if random.below(3) == 0 {
            btree::remove(pager, root, &key)?;
            model.remove(&key);
            continue;
        }
        let length = 200 + random.below(700);
        let value = random_bytes(random, length);
        btree::insert(pager, root, &key, &value)?;
        model.insert(key, value);
    }
    Ok(())
}

fn run_workload(disk: &SimulatedDisk) -> Run {
    let mut run = Run {
        states: vec![Trees::new()],
        confirmed: 0,
    };
    let Ok(mut pager) = open(disk) else {
        return run;
    };
    let mut random = Random::new(3);
    for _ in 0..CRASH_TRANSACTIONS {
        let mut trees = run.states[run.confirmed].clone();
        if let Err(error) = change_trees(&mut pager, &mut random, &mut trees) {
            assert!(
                pager.failure().is_some(),
                "erro sem falha de disco: {error}"
            );
            return run;
        }
        if random.below(6) == 0 {
            pager.rollback();
            continue;
        }
        run.states.push(trees);
        if pager.commit().is_err() {
            return run;
        }
        run.confirmed += 1;
    }
    run
}

/// Passa o verificador em todas as árvores e devolve o conteúdo delas.
fn read_trees(pager: &Pager) -> Result<Trees> {
    let catalog = pager.catalog_root()?;
    if catalog == 0 {
        check(pager, &[])?;
        return Ok(Trees::new());
    }
    let mut trees = Trees::new();
    for key in read_range(pager, catalog, b"", None)?.into_keys() {
        let root = u32::from_be_bytes(key.try_into().unwrap());
        trees.insert(root, read_range(pager, root, b"", None)?);
    }
    let roots: Vec<u32> = trees.keys().copied().chain([catalog]).collect();
    check(pager, &roots)?;
    Ok(trees)
}

#[test]
fn trees_survive_a_crash_at_every_write_point() {
    let started = Instant::now();
    let clean = SimulatedDisk::new();
    let run = run_workload(&clean);
    assert_eq!(run.states.len(), run.confirmed + 1);
    let operations = clean.operations();
    let restarts = operations
        .iter()
        .filter(|operation| **operation == Operation::Truncate("pagebase.wal".to_owned()))
        .count();
    assert!(restarts > 5, "a carga só reiniciou o WAL {restarts} vezes");

    let has_split = |trees: &Trees| trees.values().any(|model| model.len() > 40);
    assert!(
        run.states.iter().any(has_split),
        "nenhuma árvore passou de uma folha"
    );
    let has_drop = |pair: &[Trees]| pair[0].keys().any(|root| !pair[1].contains_key(root));
    assert!(
        run.states.windows(2).any(has_drop),
        "nenhuma árvore foi destruída"
    );

    let mut images = 0;
    for (index, operation) in operations.iter().enumerate() {
        let disk = SimulatedDisk::new();
        disk.crash_at(index);
        let run = run_workload(&disk);
        assert_eq!(disk.operations(), operations[..=index]);
        for mode in CrashMode::ALL {
            let draws = match mode {
                CrashMode::Random | CrashMode::Torn => DRAWS,
                CrashMode::LoseAll | CrashMode::KeepAll | CrashMode::KillProcess => 1,
            };
            for draw in 0..draws {
                let seed = index as u64 * DRAWS + draw;
                let context = format!("queda em {operation:?} ({index}), {mode:?}, semente {seed}");
                let mut pager = open(&disk.crash_image(mode, seed)).expect(&context);
                let mut trees = read_trees(&pager).expect(&context);
                assert!(run.states[run.confirmed..].contains(&trees), "{context}");

                change_trees(&mut pager, &mut Random::new(seed), &mut trees).expect(&context);
                assert!(read_trees(&pager).expect(&context) == trees, "{context}");
                images += 1;
            }
        }
    }
    println!(
        "pontos de escrita da carga de árvore cobertos: {0} de {0}, {images} imagens, em {1:.1} s",
        operations.len(),
        started.elapsed().as_secs_f64()
    );
}
