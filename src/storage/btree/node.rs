//! Nó da árvore: uma página com células de tamanho variável, em ordem de chave.
//!
//! Cabeçalho: próxima folha (0..4, zero na última e nos nós internos), nível (4..6, zero na folha),
//! número de células (6..8) e começo da área de células (8..10). Do byte 10 em diante vem o vetor de
//! posições, 2 bytes por célula, na ordem das chaves. As células crescem do fim da página para trás,
//! coladas uma na outra: o espaço livre é sempre um bloco só, no meio.
//!
//! Célula: tamanho da chave (2 bytes), tamanho do valor (2 bytes), chave e valor. No nó interno o
//! valor é o número da página filha, e a chave é o menor limite do que há embaixo dela.
//!
//! `read` confere todo tamanho e toda posição. Depois dela, nenhum acesso sai da página.

use std::cmp::Ordering;

use super::MAX_ENTRY_SIZE;
use crate::error::{DATA_CORRUPTED, Error, Result};
use crate::storage::page::{PAGE_CONTENT, Page, read_u32};
use crate::storage::pager::Pager;

const NEXT_LEAF_OFFSET: usize = 0;
const LEVEL_OFFSET: usize = 4;
const COUNT_OFFSET: usize = 6;
const CELLS_START_OFFSET: usize = 8;
const SLOTS_OFFSET: usize = 10;
const SLOT_SIZE: usize = 2;
const CELL_HEADER_SIZE: usize = 4;
const CHILD_SIZE: usize = 4;
/// Com dois filhos por nó, 32 níveis já passam do máximo de páginas do banco.
const MAX_LEVEL: usize = 32;

#[derive(Debug, Clone)]
pub struct Node(Page);

impl Node {
    pub fn new(level: usize) -> Node {
        let mut node = Node(Page::zeroed());
        node.write_u16(LEVEL_OFFSET, level);
        node.write_u16(CELLS_START_OFFSET, PAGE_CONTENT);
        node
    }

    /// Lê a página como nó do nível esperado. Como o nível diminui a cada passo da descida, um
    /// ponteiro errado nunca vira laço sem fim.
    pub fn read_at_level(pager: &Pager, number: u32, level: usize) -> Result<Node> {
        let node = Node::read(pager, number)?;
        if node.level() != level {
            return Err(damaged(number));
        }
        Ok(node)
    }

    pub fn read(pager: &Pager, number: u32) -> Result<Node> {
        Node::from_page(pager.read(number)?).ok_or_else(|| damaged(number))
    }

    /// `None` quando a página não tem a forma de um nó.
    pub fn from_page(page: Page) -> Option<Node> {
        let node = Node(page);
        node.is_well_formed().then_some(node)
    }

    pub fn write(self, pager: &mut Pager, number: u32) {
        pager.write(number, self.0);
    }

    pub fn level(&self) -> usize {
        self.read_u16(LEVEL_OFFSET)
    }

    pub fn is_leaf(&self) -> bool {
        self.level() == 0
    }

    pub fn count(&self) -> usize {
        self.read_u16(COUNT_OFFSET)
    }

    /// Zero quando esta é a última folha.
    pub fn next_leaf(&self) -> u32 {
        self.0.read_u32(NEXT_LEAF_OFFSET)
    }

    pub fn key(&self, index: usize) -> &[u8] {
        let start = self.slot(index) + CELL_HEADER_SIZE;
        &self.0.bytes()[start..start + self.key_size(index)]
    }

    pub fn value(&self, index: usize) -> &[u8] {
        let start = self.slot(index) + CELL_HEADER_SIZE + self.key_size(index);
        &self.0.bytes()[start..start + self.value_size(index)]
    }

    pub fn child(&self, index: usize) -> u32 {
        read_u32(self.value(index), 0)
    }

    /// `Ok` com a posição da chave ou `Err` com a posição onde ela entraria.
    pub fn search(&self, key: &[u8]) -> std::result::Result<usize, usize> {
        let (mut low, mut high) = (0, self.count());
        while low < high {
            let middle = (low + high) / 2;
            match self.key(middle).cmp(key) {
                Ordering::Less => low = middle + 1,
                Ordering::Greater => high = middle,
                Ordering::Equal => return Ok(middle),
            }
        }
        Err(low)
    }

    /// Posição do filho onde `key` mora: o último cujo limite não passa dela.
    pub fn child_index(&self, key: &[u8]) -> usize {
        self.search(key)
            .unwrap_or_else(|index| index.saturating_sub(1))
    }

    /// Devolve `false`, sem mudar nada, quando a célula não cabe.
    pub fn insert(&mut self, index: usize, key: &[u8], value: &[u8]) -> bool {
        let count = self.count();
        let cells_start = self.read_u16(CELLS_START_OFFSET);
        let cell_size = CELL_HEADER_SIZE + key.len() + value.len();
        if SLOTS_OFFSET + (count + 1) * SLOT_SIZE + cell_size > cells_start {
            return false;
        }

        let offset = cells_start - cell_size;
        self.write_u16(offset, key.len());
        self.write_u16(offset + 2, value.len());
        let content = &mut self.0.bytes_mut()[offset + CELL_HEADER_SIZE..cells_start];
        content[..key.len()].copy_from_slice(key);
        content[key.len()..].copy_from_slice(value);

        let slot = SLOTS_OFFSET + index * SLOT_SIZE;
        let slots_end = SLOTS_OFFSET + count * SLOT_SIZE;
        self.0
            .bytes_mut()
            .copy_within(slot..slots_end, slot + SLOT_SIZE);
        self.write_u16(slot, offset);
        self.write_u16(COUNT_OFFSET, count + 1);
        self.write_u16(CELLS_START_OFFSET, offset);
        true
    }

    /// Tira a célula e encosta as outras, para o espaço livre continuar sendo um bloco só.
    pub fn remove(&mut self, index: usize) {
        let count = self.count();
        let cells_start = self.read_u16(CELLS_START_OFFSET);
        let removed_offset = self.slot(index);
        let removed_size = CELL_HEADER_SIZE + self.key_size(index) + self.value_size(index);
        self.0
            .bytes_mut()
            .copy_within(cells_start..removed_offset, cells_start + removed_size);
        for other in 0..count {
            let offset = self.slot(other);
            if offset < removed_offset {
                self.write_u16(SLOTS_OFFSET + other * SLOT_SIZE, offset + removed_size);
            }
        }

        let slot = SLOTS_OFFSET + index * SLOT_SIZE;
        let slots_end = SLOTS_OFFSET + count * SLOT_SIZE;
        self.0
            .bytes_mut()
            .copy_within(slot + SLOT_SIZE..slots_end, slot);
        self.write_u16(COUNT_OFFSET, count - 1);
        self.write_u16(CELLS_START_OFFSET, cells_start + removed_size);
    }

    /// Reparte as células, já com a nova na posição `index`, em dois nós que ficam nas páginas atual
    /// e `right_number`. Cada célula ocupa no máximo um quarto da página, então as metades cabem.
    ///
    /// Célula nova no fim vai sozinha para a direita: em carga com chave crescente, que é a de toda
    /// tabela, as páginas ficam cheias em vez de pela metade.
    pub fn split(&self, index: usize, key: &[u8], value: &[u8], right_number: u32) -> (Node, Node) {
        let mut cells: Vec<(&[u8], &[u8])> = (0..self.count())
            .map(|index| (self.key(index), self.value(index)))
            .collect();
        cells.insert(index, (key, value));

        let mut middle = index;
        if index < self.count() {
            let size = |cell: &(&[u8], &[u8])| cell.0.len() + cell.1.len() + CELL_HEADER_SIZE;
            let half = cells.iter().map(size).sum::<usize>() / 2;
            let mut left_size = 0;
            middle = 0;
            while left_size < half {
                left_size += size(&cells[middle]);
                middle += 1;
            }
        }

        let (left_cells, right_cells) = cells.split_at(middle);
        let mut left = Node::with_cells(self.level(), left_cells);
        let mut right = Node::with_cells(self.level(), right_cells);
        if self.is_leaf() {
            left.0.write_u32(NEXT_LEAF_OFFSET, right_number);
            right.0.write_u32(NEXT_LEAF_OFFSET, self.next_leaf());
        }
        (left, right)
    }

    fn with_cells(level: usize, cells: &[(&[u8], &[u8])]) -> Node {
        let mut node = Node::new(level);
        for (index, (key, value)) in cells.iter().enumerate() {
            let fits = node.insert(index, key, value);
            assert!(fits, "metade de um nó não coube em uma página");
        }
        node
    }

    /// Em ordem de posição, as células cobrem a área delas sem buraco nem sobreposição.
    fn is_well_formed(&self) -> bool {
        let cells_start = self.read_u16(CELLS_START_OFFSET);
        if self.level() > MAX_LEVEL
            || cells_start > PAGE_CONTENT
            || SLOTS_OFFSET + self.count() * SLOT_SIZE > cells_start
            || (!self.is_leaf() && self.count() == 0)
        {
            return false;
        }
        let mut offsets: Vec<usize> = (0..self.count()).map(|index| self.slot(index)).collect();
        offsets.sort_unstable();
        let mut cell_start = cells_start;
        for offset in offsets {
            if offset != cell_start || offset + CELL_HEADER_SIZE > PAGE_CONTENT {
                return false;
            }
            let key_size = self.read_u16(offset);
            let value_size = self.read_u16(offset + 2);
            if key_size + value_size > MAX_ENTRY_SIZE + CHILD_SIZE
                || (!self.is_leaf() && value_size != CHILD_SIZE)
            {
                return false;
            }
            cell_start += CELL_HEADER_SIZE + key_size + value_size;
        }
        cell_start == PAGE_CONTENT
    }

    fn slot(&self, index: usize) -> usize {
        self.read_u16(SLOTS_OFFSET + index * SLOT_SIZE)
    }

    fn key_size(&self, index: usize) -> usize {
        self.read_u16(self.slot(index))
    }

    fn value_size(&self, index: usize) -> usize {
        self.read_u16(self.slot(index) + 2)
    }

    fn read_u16(&self, offset: usize) -> usize {
        let bytes = self.0.bytes();
        usize::from(u16::from_le_bytes([bytes[offset], bytes[offset + 1]]))
    }

    /// Só recebe tamanho e posição dentro da página, que cabem em 2 bytes.
    fn write_u16(&mut self, offset: usize, value: usize) {
        self.0.bytes_mut()[offset..offset + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }
}

pub(super) fn damaged(number: u32) -> Error {
    Error::new(
        DATA_CORRUPTED,
        format!("a página {number} não é o nó de árvore que deveria ser"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_node_is_refused() {
        let mut node = Node::new(1);
        node.insert(0, b"a", &[1, 0, 0, 0]);
        node.insert(1, b"k", &[2, 0, 0, 0]);
        assert!(node.is_well_formed());
        assert!(!Node(Page::zeroed()).is_well_formed(), "página zerada");
        assert!(!Node::new(1).is_well_formed(), "nó interno sem filho");

        let refuses = |name: &str, damage: fn(&mut Node)| {
            let mut damaged = node.clone();
            damage(&mut damaged);
            assert!(!damaged.is_well_formed(), "{name}");
        };
        refuses("duas posições na mesma célula", |node| {
            let first = node.slot(0);
            node.write_u16(SLOTS_OFFSET + SLOT_SIZE, first);
        });
        refuses("filho que não é um número de página", |node| {
            let first = node.slot(0);
            node.write_u16(first, 1);
            node.write_u16(first + 2, CHILD_SIZE - 1);
        });
        refuses("nível impossível", |node| {
            node.write_u16(LEVEL_OFFSET, MAX_LEVEL + 1);
        });
        refuses("vetor de posições em cima das células", |node| {
            node.write_u16(COUNT_OFFSET, PAGE_CONTENT / SLOT_SIZE);
        });
        // Os dois campos errados concordam entre si, e o vetor de posições passaria do fim da página.
        refuses("área de células fora da página", |node| {
            node.write_u16(LEVEL_OFFSET, 0);
            node.write_u16(COUNT_OFFSET, PAGE_CONTENT / SLOT_SIZE);
            node.write_u16(CELLS_START_OFFSET, usize::from(u16::MAX));
        });

        // Célula maior que o máximo não daria duas metades na divisão.
        let mut leaf = Node::new(0);
        leaf.insert(0, &[0; MAX_ENTRY_SIZE + CHILD_SIZE + 1], b"");
        assert!(!leaf.is_well_formed(), "célula grande demais");
    }
}
