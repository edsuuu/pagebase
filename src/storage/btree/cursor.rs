//! Percorre uma faixa de chaves em ordem, passando de folha em folha pela ligação entre elas.
//!
//! O cursor segura o paginador só para leitura. Quem vai alterar a árvore junta os alvos antes.

use super::descend;
use super::node::{Node, damaged};
use crate::error::Result;
use crate::storage::pager::Pager;

/// Entrega pares de chave e valor. Depois de um erro, só devolve `None`.
pub struct Cursor<'a> {
    pager: &'a Pager,
    leaf: Node,
    index: usize,
    end: Option<Vec<u8>>,
    /// Ligação errada entre folhas acaba em erro, não em laço sem fim.
    leaves_left: u32,
}

impl<'a> Cursor<'a> {
    pub(super) fn open(
        pager: &'a Pager,
        root: u32,
        start: &[u8],
        end: Option<&[u8]>,
    ) -> Result<Cursor<'a>> {
        let leaf = descend(pager, root, start)?.leaf;
        Ok(Cursor {
            pager,
            index: leaf.search(start).unwrap_or_else(|index| index),
            leaf,
            end: end.map(<[u8]>::to_vec),
            leaves_left: pager.page_count()?,
        })
    }

    fn move_to(&mut self, leaf: Node) {
        self.leaf = leaf;
        self.index = 0;
    }
}

impl Iterator for Cursor<'_> {
    type Item = Result<(Vec<u8>, Vec<u8>)>;

    fn next(&mut self) -> Option<Self::Item> {
        // Laço, e não `if`: a remoção deixa folhas vazias no caminho.
        while self.index == self.leaf.count() {
            let number = self.leaf.next_leaf();
            if number == 0 {
                return None;
            }
            let leaf = match self.leaves_left {
                0 => Err(damaged(number)),
                _ => Node::read_at_level(self.pager, number, 0),
            };
            self.leaves_left = self.leaves_left.saturating_sub(1);
            match leaf {
                Ok(leaf) => self.move_to(leaf),
                Err(error) => {
                    self.move_to(Node::new(0));
                    return Some(Err(error));
                }
            }
        }
        let key = self.leaf.key(self.index);
        if self.end.as_deref().is_some_and(|end| key >= end) {
            self.move_to(Node::new(0));
            return None;
        }
        let entry = (key.to_vec(), self.leaf.value(self.index).to_vec());
        self.index += 1;
        Some(Ok(entry))
    }
}
