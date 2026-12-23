//! Verificação de integridade: o que tem de ser verdade no banco inteiro, e não só em uma página.
//!
//! Confere que cada página é alcançada exatamente uma vez, como cabeçalho, página livre ou nó de uma
//! das árvores; que as chaves de cada nó sobem e respeitam os limites dados pelo pai; que todas as
//! folhas estão no mesmo nível; e que a ligação entre as folhas segue a ordem da árvore. O CRC de
//! cada página é conferido pelo paginador na leitura, e a forma de cada nó por `Node::read`.
//!
//! Só lê. Pára no primeiro problema.

use super::btree::node::Node;
use super::pager::Pager;
use crate::error::{DATA_CORRUPTED, Error, Result};

struct Checker<'a> {
    pager: &'a Pager,
    is_reached: Vec<bool>,
    /// Para onde aponta a folha anterior da mesma árvore.
    expected_leaf: Option<u32>,
}

/// `roots` são as raízes de todas as árvores do banco, inclusive a do catálogo: página que não sai
/// de nenhuma delas nem está livre é página perdida.
pub fn check(pager: &Pager, roots: &[u32]) -> Result<()> {
    let mut checker = Checker {
        pager,
        is_reached: vec![false; pager.page_count()? as usize],
        expected_leaf: None,
    };
    checker.reach(0)?;
    for number in pager.free_pages()? {
        checker.reach(number)?;
    }
    for root in roots {
        checker.check_tree(*root)?;
    }
    if let Some(number) = checker.is_reached.iter().position(|reached| !reached) {
        return Err(problem(format!(
            "a página {number} não está livre nem pertence a uma árvore"
        )));
    }
    Ok(())
}

impl Checker<'_> {
    fn reach(&mut self, number: u32) -> Result<()> {
        let Some(is_reached) = self.is_reached.get_mut(number as usize) else {
            return Err(problem(format!("a página {number} não existe")));
        };
        if *is_reached {
            return Err(problem(format!(
                "a página {number} é usada em mais de um lugar"
            )));
        }
        *is_reached = true;
        Ok(())
    }

    fn check_tree(&mut self, root: u32) -> Result<()> {
        self.expected_leaf = None;
        self.reach(root)?;
        let node = Node::read(self.pager, root)?;
        self.check_node(root, &node, b"", None)?;
        if self.expected_leaf != Some(0) {
            return Err(problem(format!(
                "a última folha da árvore {root} aponta para outra"
            )));
        }
        Ok(())
    }

    /// `lower` faz parte da faixa do nó e `upper` já é do vizinho.
    fn check_node(
        &mut self,
        number: u32,
        node: &Node,
        lower: &[u8],
        upper: Option<&[u8]>,
    ) -> Result<()> {
        let count = node.count();
        if (1..count).any(|index| node.key(index - 1) >= node.key(index)) {
            return Err(problem(format!(
                "as chaves da página {number} estão fora de ordem"
            )));
        }
        // Um nó interno começa exatamente no limite dele; se começasse depois, haveria chave sem filho.
        if count > 0
            && (node.key(0) < lower
                || (!node.is_leaf() && node.key(0) != lower)
                || upper.is_some_and(|upper| node.key(count - 1) >= upper))
        {
            return Err(problem(format!(
                "a página {number} tem chave fora dos limites dados pelo pai"
            )));
        }

        if node.is_leaf() {
            if self
                .expected_leaf
                .is_some_and(|expected| expected != number)
            {
                return Err(problem(format!(
                    "a folha anterior à página {number} aponta para outra"
                )));
            }
            self.expected_leaf = Some(node.next_leaf());
            return Ok(());
        }
        for index in 0..count {
            let child_number = node.child(index);
            self.reach(child_number)?;
            let child = Node::read_at_level(self.pager, child_number, node.level() - 1)?;
            let child_upper = (index + 1 < count).then(|| node.key(index + 1));
            self.check_node(child_number, &child, node.key(index), child_upper.or(upper))?;
        }
        Ok(())
    }
}

fn problem(message: String) -> Error {
    Error::new(DATA_CORRUPTED, message)
}
