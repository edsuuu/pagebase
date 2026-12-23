//! Dano nos arquivos: o banco acusa, nunca devolve dado errado e nunca perde commit em silêncio.

use std::collections::BTreeMap;

use pagebase::disk::{Random, SimulatedDisk};
use pagebase::error::{DATA_CORRUPTED, Result};
use pagebase::storage::page::{PAGE_SIZE, Page};
use pagebase::storage::pager::Pager;

const DATABASE: &str = "pagebase.db";
const WAL: &str = "pagebase.wal";
const WAL_HEADER_SIZE: usize = 24;
const FRAME_HEADER_SIZE: usize = 24;
const FRAME_SIZE: usize = FRAME_HEADER_SIZE + PAGE_SIZE;
/// Quadros de cada commit da amostra. Commit de um quadro só é o mais difícil de defender.
const FRAMES_PER_COMMIT: [usize; 6] = [5, 1, 3, 1, 1, 2];

type Files = BTreeMap<String, Vec<u8>>;

/// Nunca faz checkpoint sozinho, para os commits ficarem no WAL.
fn open(disk: &SimulatedDisk) -> Result<Pager> {
    Pager::open(Box::new(disk.clone()), usize::MAX)
}

fn all_pages(pager: &Pager) -> Vec<Page> {
    (0..pager.page_count().unwrap())
        .map(|number| pager.read(number).unwrap())
        .collect()
}

/// Um banco com os commits da amostra ainda no WAL, e as páginas depois de cada um deles.
fn sample() -> (Files, Vec<Vec<Page>>) {
    let disk = SimulatedDisk::new();
    let mut pager = open(&disk).unwrap();
    let mut states = Vec::new();
    for _ in 1..FRAMES_PER_COMMIT[0] {
        pager.allocate().unwrap();
    }
    for (commit, frames) in FRAMES_PER_COMMIT.into_iter().enumerate() {
        for number in 1..=frames as u32 {
            // O primeiro commit também leva o cabeçalho do banco.
            if commit == 0 && number as usize == frames {
                break;
            }
            let mut page = pager.read(number).unwrap();
            page.write_u32(commit * 4, commit as u32 + 1);
            pager.write(number, page);
        }
        pager.commit().unwrap();
        states.push(all_pages(&pager));
    }
    let files = disk.files();
    let frames: usize = FRAMES_PER_COMMIT.iter().sum();
    assert_eq!(files[WAL].len(), WAL_HEADER_SIZE + frames * FRAME_SIZE);
    (files, states)
}

/// Todos os bits do cabeçalho do quadro e uma amostra dos bits da página.
fn bits_to_flip(random: &mut Random) -> Vec<usize> {
    let header = 0..FRAME_HEADER_SIZE * 8;
    let page = (0..60).map(|_| FRAME_HEADER_SIZE * 8 + random.below(PAGE_SIZE * 8));
    header.chain(page).collect()
}

fn flip(files: &Files, name: &str, bit: usize) -> Files {
    let mut damaged = files.clone();
    damaged.get_mut(name).unwrap()[bit / 8] ^= 1 << (bit % 8);
    damaged
}

fn assert_refused(damaged: &Files, what: &str) {
    let disk = SimulatedDisk::from_files(damaged.clone());
    match open(&disk) {
        Ok(_) => panic!("{what}: o banco abriu"),
        Err(error) => assert_eq!(error.code, DATA_CORRUPTED, "{what}: {error}"),
    }
    assert!(
        disk.files() == *damaged,
        "{what}: a recusa mexeu nos arquivos"
    );
}

#[test]
fn flipped_bit_before_the_last_commit_of_the_wal_is_refused() {
    let (files, _) = sample();
    let mut random = Random::new(1);
    let last_commit = FRAMES_PER_COMMIT.len() - 1;
    let mut frame = 0;
    let mut flips = 0;
    for (commit, frames) in FRAMES_PER_COMMIT[..last_commit].iter().enumerate() {
        for _ in 0..*frames {
            for bit in bits_to_flip(&mut random) {
                let offset = WAL_HEADER_SIZE + frame * FRAME_SIZE;
                assert_refused(
                    &flip(&files, WAL, offset * 8 + bit),
                    &format!("bit {bit} do quadro {frame}, commit {commit}"),
                );
                flips += 1;
            }
            frame += 1;
        }
    }
    for bit in 0..WAL_HEADER_SIZE * 8 {
        assert_refused(
            &flip(&files, WAL, bit),
            &format!("bit {bit} do cabeçalho do WAL"),
        );
        flips += 1;
    }
    println!("bits virados antes do último commit do WAL: {flips}, todos recusados");
}

#[test]
fn erased_block_before_the_last_commit_of_the_wal_is_refused() {
    let (files, _) = sample();
    let last_commit_frames = FRAMES_PER_COMMIT[FRAMES_PER_COMMIT.len() - 1];
    let last_commit_start = files[WAL].len() - last_commit_frames * FRAME_SIZE;
    for start in (0..last_commit_start).step_by(PAGE_SIZE) {
        let mut damaged = files.clone();
        let end = (start + PAGE_SIZE).min(last_commit_start);
        damaged.get_mut(WAL).unwrap()[start..end].fill(0xFF);
        assert_refused(&damaged, &format!("bloco apagado em {start}"));
    }
}

#[test]
fn damage_in_the_last_commit_of_the_wal_discards_only_that_commit() {
    let (files, states) = sample();
    let mut random = Random::new(2);
    let last_commit_frames = FRAMES_PER_COMMIT[FRAMES_PER_COMMIT.len() - 1];
    let last_commit_start = files[WAL].len() - last_commit_frames * FRAME_SIZE;
    let expected = &states[states.len() - 2];

    for frame in 0..last_commit_frames {
        for bit in bits_to_flip(&mut random) {
            let offset = last_commit_start + frame * FRAME_SIZE;
            let damaged = flip(&files, WAL, offset * 8 + bit);
            let pager = open(&SimulatedDisk::from_files(damaged)).unwrap();
            assert_eq!(pager.discarded_frames(), last_commit_frames as u64);
            assert!(
                all_pages(&pager) == *expected,
                "bit {bit} do quadro {frame}"
            );
        }
    }

    for (length, discarded_frames) in [
        (last_commit_start, 0),
        (last_commit_start + 1, 1),
        (last_commit_start + FRAME_SIZE, 1),
        (last_commit_start + FRAME_SIZE + 1, 2),
    ] {
        let mut damaged = files.clone();
        damaged.get_mut(WAL).unwrap().truncate(length);
        let pager = open(&SimulatedDisk::from_files(damaged)).unwrap();
        assert_eq!(pager.discarded_frames(), discarded_frames);
        assert!(all_pages(&pager) == *expected, "WAL cortado em {length}");
    }

    let pager = open(&SimulatedDisk::from_files(files)).unwrap();
    assert_eq!(pager.discarded_frames(), 0);
    assert!(all_pages(&pager) == states[states.len() - 1]);
}

#[test]
fn flipped_bit_in_the_database_is_never_read_as_data() {
    let (files, states) = sample();
    let disk = SimulatedDisk::from_files(files);
    open(&disk).unwrap();
    let files = disk.files();
    let expected = &states[states.len() - 1];
    assert_eq!(files[WAL].len(), WAL_HEADER_SIZE);
    assert_eq!(files[DATABASE].len(), expected.len() * PAGE_SIZE);

    let mut random = Random::new(3);
    let checksum_bits = (PAGE_SIZE - 4) * 8..PAGE_SIZE * 8;
    let mut flips = 0;
    for damaged_number in 0..expected.len() {
        let sampled = (0..200).map(|_| random.below(PAGE_SIZE * 8));
        for bit in sampled.chain(checksum_bits.clone()) {
            let damaged = flip(&files, DATABASE, damaged_number * PAGE_SIZE * 8 + bit);
            flips += 1;
            if damaged_number == 0 {
                assert_refused(&damaged, &format!("bit {bit} do cabeçalho do banco"));
                continue;
            }
            let pager = open(&SimulatedDisk::from_files(damaged)).unwrap();
            for (number, page) in expected.iter().enumerate() {
                let read = pager.read(number as u32);
                if number == damaged_number {
                    assert_eq!(read.unwrap_err().code, DATA_CORRUPTED);
                } else {
                    assert!(read.as_ref() == Ok(page), "a página {number} mudou");
                }
            }
        }
    }
    println!("bits virados em pagebase.db: {flips}, todos acusados");
}
