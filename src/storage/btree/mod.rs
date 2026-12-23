//! B+tree de bytes para bytes sobre o paginador. Tabela, índice e catálogo são árvores destas.
//!
//! A ordem é a dos bytes da chave; quem quer outra ordem codifica a chave (`value::encode_key`). Os
//! valores moram só nas folhas, ligadas da menor para a maior. Cada célula de um nó interno traz um
//! filho e o limite dele: tudo embaixo é maior ou igual ao limite e menor que o da célula seguinte.
//! Na borda esquerda o limite é a chave vazia, então toda chave tem um filho.
//!
//! A página da raiz nunca muda de número: quando a raiz enche, as duas metades vão para outras
//! páginas e ela passa a apontar para elas. Por isso o número guardado no catálogo vale para sempre.
//!
//! Remover não junta páginas: uma folha pode ficar vazia, e o espaço volta com `destroy`.
//!
//! Erro no meio de uma escrita deixa a árvore pela metade em memória. Quem chama desfaz a transação.

mod cursor;
pub mod node;

use self::cursor::Cursor;
use self::node::Node;
use super::pager::Pager;
use crate::error::{Error, LIMIT_EXCEEDED, Result};

/// Chave e valor somados. Com este teto cabem ao menos 4 células em qualquer nó.
pub const MAX_ENTRY_SIZE: usize = 1000;

struct Path {
    /// Os nós internos, da raiz para baixo, com o número de cada um.
    ancestors: Vec<(u32, Node)>,
    number: u32,
    leaf: Node,
}

/// Cria uma árvore vazia e devolve a página da raiz.
pub fn create(pager: &mut Pager) -> Result<u32> {
    let root = pager.allocate()?;
    Node::new(0).write(pager, root);
    Ok(root)
}

pub fn get(pager: &Pager, root: u32, key: &[u8]) -> Result<Option<Vec<u8>>> {
    let leaf = descend(pager, root, key)?.leaf;
    Ok(leaf
        .search(key)
        .ok()
        .map(|index| leaf.value(index).to_vec()))
}

/// Chaves de `start` até antes de `end`, em ordem. Sem `end`, até a última.
pub fn range<'a>(
    pager: &'a Pager,
    root: u32,
    start: &[u8],
    end: Option<&[u8]>,
) -> Result<Cursor<'a>> {
    Cursor::open(pager, root, start, end)
}

/// Uma chave que nenhuma outra da árvore passa: a última ou, se a remoção esvaziou a última folha, o
/// limite dela. Vazia em uma árvore sem chaves de uma folha só.
pub fn highest_key(pager: &Pager, root: u32) -> Result<Vec<u8>> {
    let mut highest = Vec::new();
    let mut node = Node::read(pager, root)?;
    while let Some(last) = node.count().checked_sub(1) {
        highest = node.key(last).to_vec();
        if node.is_leaf() {
            break;
        }
        node = Node::read_at_level(pager, node.child(last), node.level() - 1)?;
    }
    Ok(highest)
}

/// Grava o par. Se a chave já existe, o valor novo toma o lugar do antigo.
pub fn insert(pager: &mut Pager, root: u32, key: &[u8], value: &[u8]) -> Result<()> {
    let entry_size = key.len() + value.len();
    if entry_size > MAX_ENTRY_SIZE {
        return Err(Error::new(
            LIMIT_EXCEEDED,
            format!("o registro ocupa {entry_size} bytes e o máximo é {MAX_ENTRY_SIZE}"),
        ));
    }

    let Path {
        mut ancestors,
        mut number,
        leaf: mut node,
    } = descend(pager, root, key)?;
    let mut index = match node.search(key) {
        Ok(index) => {
            node.remove(index);
            index
        }
        Err(index) => index,
    };

    // Cada volta reparte um nó cheio e sobe com o limite da metade direita para o pai.
    let (mut key, mut value) = (key.to_vec(), value.to_vec());
    while !node.insert(index, &key, &value) {
        let right_number = pager.allocate()?;
        let (left, right) = node.split(index, &key, &value, right_number);
        key = right.key(0).to_vec();
        value = right_number.to_le_bytes().to_vec();
        right.write(pager, right_number);

        let (parent_number, parent) = match ancestors.pop() {
            Some(parent) => parent,
            None => {
                number = pager.allocate()?;
                let mut new_root = Node::new(left.level() + 1);
                new_root.insert(0, b"", &number.to_le_bytes());
                (root, new_root)
            }
        };
        left.write(pager, number);
        (number, node) = (parent_number, parent);
        index = node.child_index(&key) + 1;
    }
    node.write(pager, number);
    Ok(())
}

/// Devolve se a chave existia.
pub fn remove(pager: &mut Pager, root: u32, key: &[u8]) -> Result<bool> {
    let Path {
        number, mut leaf, ..
    } = descend(pager, root, key)?;
    let Ok(index) = leaf.search(key) else {
        return Ok(false);
    };
    leaf.remove(index);
    leaf.write(pager, number);
    Ok(true)
}

/// Devolve todas as páginas da árvore à lista livre, inclusive a raiz.
pub fn destroy(pager: &mut Pager, root: u32) -> Result<()> {
    let node = Node::read(pager, root)?;
    free_subtree(pager, root, &node)
}

fn free_subtree(pager: &mut Pager, number: u32, node: &Node) -> Result<()> {
    if !node.is_leaf() {
        for index in 0..node.count() {
            let child = Node::read_at_level(pager, node.child(index), node.level() - 1)?;
            free_subtree(pager, node.child(index), &child)?;
        }
    }
    pager.free(number)
}

/// Desce da raiz até a folha onde `key` mora ou moraria.
fn descend(pager: &Pager, root: u32, key: &[u8]) -> Result<Path> {
    let mut ancestors = Vec::new();
    let mut number = root;
    let mut node = Node::read(pager, root)?;
    while !node.is_leaf() {
        let child_number = node.child(node.child_index(key));
        let child = Node::read_at_level(pager, child_number, node.level() - 1)?;
        ancestors.push((number, node));
        (number, node) = (child_number, child);
    }
    Ok(Path {
        ancestors,
        number,
        leaf: node,
    })
}
