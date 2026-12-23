# Primeiras tarefas

Trabalhos pequenos e independentes, para conhecer o código mudando-o. Antes de começar, abra uma issue dizendo qual vai fazer. Regras em [`CONTRIBUTING.md`](../CONTRIBUTING.md).

| # | Tarefa | Onde começar | Pronto quando |
|---|---|---|---|
| 1 | **Aviso em `BEGIN` repetido.** `BEGIN` dentro de transação e `COMMIT` fora dela respondem sem aviso; o PostgreSQL manda um `WARNING` junto | `src/database.rs`, `src/server/messages.rs` | Caso em `tests/server.rs` lê a `NoticeResponse` e o estado da transação não muda |
| 2 | **`PRIMARY KEY (coluna)` no fim da tabela.** Hoje a restrição só vale escrita na coluna. Uma coluna só | `src/sql/parser/mod.rs` | Roteiro em `tests/sql/definicao.test`; duas colunas continuam recusadas |
| 3 | **`NULLS FIRST` e `NULLS LAST`** em `ORDER BY` | `src/sql/parser/select.rs`, `src/sql/executor/query.rs` | Roteiro em `tests/sql/consulta.test` e o gerador comparando com o SQLite |
| 4 | **Teste de `--escuta ::1`.** O código aceita, nenhum teste sobe o servidor assim | `tests/server.rs`, `src/cli/mod.rs` | Um cliente conecta por `::1`, ou o teste diz por que pulou em máquina sem IPv6 |
| 5 | **Chave de texto legível no `inspecionar`.** As chaves de um índice saem em hexadecimal | `src/cli/inspect.rs`, `src/value/encoding.rs` | `pagebase inspecionar --pagina N` mostra o texto ao lado dos bytes, com caractere de controle escapado |
| 6 | **Largura de ideograma e emoji** na tabela do `pagebase sql`, que hoje desalinha | `src/cli/table_output.rs` | Teste com texto em chinês e emoji alinhado, sem dependência nova |
| 7 | **Exemplos do `docs/sql.md` conferidos por teste**, para a referência não envelhecer | `tests/sql_cases.rs`, `docs/sql.md` | O teste falha quando um exemplo do documento deixa de dar a saída escrita |
| 8 | **`pagebase sql` com disco cheio.** O ramo que responde `08007` pela linha de comando não tem teste | `tests/cli.rs`, `src/cli/mod.rs` | Um teste limita o tamanho do arquivo (`ulimit -f`), recebe `08007` e, ao reabrir, acha os commits anteriores |
| 9 | **Lista de páginas livres no `inspecionar`**, seguindo a corrente a partir do cabeçalho | `src/cli/inspect.rs` | Depois de um `DROP TABLE`, a saída mostra as páginas livres na ordem em que serão usadas |
| 10 | **Testar em uma distribuição Linux sua** e contar o resultado | `scripts/check.sh` | Uma issue com distribuição, sistema de arquivos, versão do Rust e a saída |

Itens maiores, como protocolo estendido, leitores concorrentes e páginas de transbordo, estão em "Próximas versões" no [objetivo](objetivo.md#próximas-versões) e pedem conversa antes.
