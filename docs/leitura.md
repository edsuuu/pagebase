# Roteiro de leitura

Do disco até o SQL, na ordem em que as partes se apoiam umas nas outras. Todo arquivo começa com um comentário `//!` dizendo o papel e as invariantes: leia-o primeiro.

A pergunta que guia o caminho: **por que um `kill -9` no meio de uma carga não apaga nenhum commit confirmado?** A resposta está nos passos 2 e 3.

O formato dos bytes está em [`formato.md`](formato.md). Para ver esses bytes em um banco seu, use `pagebase inspecionar`.

## 0. A porta de entrada

- [`src/lib.rs`](../src/lib.rs): a lista dos módulos, de baixo para cima.
- [`src/error.rs`](../src/error.rs): o único tipo de erro, um SQLSTATE e uma mensagem.

## 1. O disco

O banco nunca chama o sistema de arquivos diretamente. Essa fronteira é o que permite testar uma queda em cada escrita.

- [`src/disk/mod.rs`](../src/disk/mod.rs): os traits `Disk` e `DiskFile`. Escrever não basta: só dura o que passou por `sync`.
- [`src/disk/real.rs`](../src/disk/real.rs): a versão de verdade, sobre `std::fs`, com a trava do diretório.
- [`src/disk/simulated.rs`](../src/disk/simulated.rs): o disco dos testes, que cai na operação que se escolher e decide o que sobrevive.

## 2. Páginas e commit

- [`src/storage/mod.rs`](../src/storage/mod.rs): o que é o armazenamento.
- [`src/storage/page.rs`](../src/storage/page.rs): a página de 4096 bytes e o CRC-32.
- [`src/storage/wal.rs`](../src/storage/wal.rs): o registro de escrita antecipada. Leia `append` (o commit) e `recover` (a abertura). A regra que separa escrita pela metade de arquivo corrompido está no comentário do topo.
- [`src/storage/pager.rs`](../src/storage/pager.rs): a transação de páginas. Siga `commit`, `checkpoint` e `open`, nessa ordem.

Aqui já está a resposta. O `commit` grava todas as páginas alteradas no WAL em uma escrita, com a marca de commit no último quadro, e chama `sync` antes de voltar. O arquivo de dados só recebe página que já está sincronizada no WAL. Na abertura, `recover` aplica as transações que chegaram inteiras e descarta a que não chegou. Como não existe desligamento limpo, esse é o caminho de toda abertura, e não um caminho raro.

## 3. A prova

Antes de subir, vale ler como isso é testado.

- [`tests/common/sweep.rs`](../tests/common/sweep.rs): o laço que derruba o disco simulado em cada operação e reabre.
- [`tests/crash_pages.rs`](../tests/crash_pages.rs): a varredura sobre páginas, e o disco que mente no `sync`, para provar que o teste acusa perda.
- [`tests/corruption.rs`](../tests/corruption.rs): bits virados no banco e no WAL.

## 4. A árvore

- [`src/storage/btree/mod.rs`](../src/storage/btree/mod.rs): a B+tree de bytes para bytes. Tabela, índice e catálogo são árvores destas.
- [`src/storage/btree/node.rs`](../src/storage/btree/node.rs): o nó, célula por célula.
- [`src/storage/btree/cursor.rs`](../src/storage/btree/cursor.rs): a leitura de uma faixa pelas folhas ligadas.
- [`src/storage/check.rs`](../src/storage/check.rs): o que tem de ser verdade no banco inteiro.

A árvore não sabe o que são tipos: ela só compara bytes.

## 5. Valores

- [`src/value/mod.rs`](../src/value/mod.rs): os valores SQL e os tipos.
- [`src/value/encoding.rs`](../src/value/encoding.rs): a linha em bytes e a chave cuja ordem de bytes é a ordem dos valores. É isso que liga o SQL à árvore.

## 6. SQL, do texto ao resultado

- [`src/sql/mod.rs`](../src/sql/mod.rs): o mapa do módulo.
- [`src/sql/lexer.rs`](../src/sql/lexer.rs): o texto vira pedaços.
- [`src/sql/ast.rs`](../src/sql/ast.rs): o formato de uma instrução analisada.
- [`src/sql/parser/mod.rs`](../src/sql/parser/mod.rs): descida recursiva, uma função por construção.
- [`src/sql/parser/expression.rs`](../src/sql/parser/expression.rs): precedência de operadores e o teto de 200 níveis.
- [`src/sql/parser/select.rs`](../src/sql/parser/select.rs): as cláusulas do `SELECT`.
- [`src/sql/catalog.rs`](../src/sql/catalog.rs): quais tabelas e índices existem, guardado em uma B+tree.
- [`src/sql/expression.rs`](../src/sql/expression.rs): conta e comparação com a lógica de três valores.
- [`src/sql/binder.rs`](../src/sql/binder.rs): nomes viram posições e os tipos são conferidos antes de ler qualquer linha.
- [`src/sql/access.rs`](../src/sql/access.rs): escolhe entre varrer a tabela e procurar em um índice.
- [`src/sql/planner.rs`](../src/sql/planner.rs): monta o plano e o texto do `EXPLAIN`.
- [`src/sql/executor/mod.rs`](../src/sql/executor/mod.rs): executa uma instrução dentro da transação.
- [`src/sql/executor/query.rs`](../src/sql/executor/query.rs): varredura, filtro, ordenação e limite.
- [`src/sql/executor/join.rs`](../src/sql/executor/join.rs): junção por laço aninhado.
- [`src/sql/executor/aggregate.rs`](../src/sql/executor/aggregate.rs): grupos e agregadas.
- [`src/sql/executor/write.rs`](../src/sql/executor/write.rs): a linha na tabela e a entrada em cada índice, sempre juntas.
- [`src/sql/executor/schema.rs`](../src/sql/executor/schema.rs): `CREATE` e `DROP`, que são escritas comuns e por isso podem ser desfeitas.
- [`src/sql/executor/verify.rs`](../src/sql/executor/verify.rs): o acordo entre tabela e índice.

## 7. A fachada e o mundo de fora

- [`src/database.rs`](../src/database.rs): sessões, a transação única e o que um erro desfaz. É o melhor resumo do comportamento do banco.
- [`src/server/mod.rs`](../src/server/mod.rs): aceita conexões, uma thread para cada.
- [`src/server/connection.rs`](../src/server/connection.rs): uma conversa inteira. O `CommandComplete` só sai depois do commit no disco.
- [`src/server/messages.rs`](../src/server/messages.rs): as mensagens do protocolo do PostgreSQL em bytes.
- [`src/main.rs`](../src/main.rs): pânico em qualquer thread mata o processo, porque religar é o caminho testado.
- [`src/cli/mod.rs`](../src/cli/mod.rs): `servir`, `sql`, `verificar` e `inspecionar`.
- [`src/cli/inspect.rs`](../src/cli/inspect.rs): a leitura crua dos arquivos.
- [`src/cli/table_output.rs`](../src/cli/table_output.rs): a tabela em texto.

## Depois de ler

- [`tests/crash_sql.rs`](../tests/crash_sql.rs) e [`tests/crash_process.rs`](../tests/crash_process.rs): a queda com SQL e com o servidor de verdade.
- [`tests/differential/`](../tests/differential/): instruções sorteadas contra o SQLite, e [o que diverge de propósito](../tests/differential/DIVERGENCIAS.md).
- [`arquitetura.md`](arquitetura.md) e [`decisoes.md`](decisoes.md): por que é assim, e o que ficou de fora.
