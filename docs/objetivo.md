# pagebase: objetivo

## O fim

Um banco relacional em Rust que **não perde dados** e que **dá para entender lendo**.

Quando a v1 estiver pronta, uma pessoa que nunca viu o projeto:

1. Instala com `cargo install --path .` e abre um banco com `pagebase sql --dados ./meubanco`, sem servidor e sem outro cliente.
2. Cria tabelas e índices, insere, consulta com filtro, junção e agregação, e usa transações.
3. Mata o processo com `kill -9` no meio de uma carga, liga de novo e encontra todo commit confirmado.
4. Abre `docs/leitura.md`, segue o roteiro do disco até o SQL e entende por que o item 3 funciona. O código cabe em um fim de semana de leitura.

## Para quem é

- Quem programa e quer aprender como um banco relacional funciona por dentro lendo um banco pequeno e de verdade, em português.
- Quem precisa de um banco local para projeto pequeno ou estudo, aberto por um comando só.

Não é para produção com muitos clientes, nem substituto do PostgreSQL ou do SQLite.

## Subconjunto de SQL da v1

Lista fechada. O que não está aqui devolve erro com SQLSTATE `0A000`, `42601` ou `42883`, nunca resultado errado.

| Grupo | Aceito |
|---|---|
| Tipos | `INTEGER` (64 bits; `INT`, `BIGINT`), `REAL` (64 bits; `DOUBLE PRECISION`, `FLOAT`), `TEXT` (`VARCHAR` sem tamanho), `BOOLEAN` (`BOOL`), `NULL` |
| DDL | `CREATE TABLE [IF NOT EXISTS]` com `PRIMARY KEY` (uma coluna), `NOT NULL`, `UNIQUE`; `DROP TABLE [IF EXISTS]`; `CREATE [UNIQUE] INDEX [IF NOT EXISTS] ... ON t (c1[, c2...])`; `DROP INDEX [IF EXISTS]` |
| Escrita | `INSERT INTO t [(colunas)] VALUES (...)[, (...)]`; `UPDATE t SET c = expr[, ...] [WHERE]`; `DELETE FROM t [WHERE]` |
| Consulta | `SELECT [DISTINCT] * \| t.* \| expr [AS apelido]`; `FROM t [apelido]`; `[INNER] JOIN` e `LEFT [OUTER] JOIN ... ON`; `WHERE`; `GROUP BY`; `HAVING`; `ORDER BY expr\|apelido [ASC\|DESC]`; `LIMIT`; `OFFSET`; `SELECT` sem `FROM` |
| Expressões | literais inteiro, decimal, `'texto'`, `TRUE`, `FALSE`, `NULL`; `+ - * / %`; `= <> != < <= > >=`; `AND OR NOT`; `IS [NOT] NULL`; `[NOT] IN (lista)`; `[NOT] BETWEEN`; `[NOT] LIKE` (`%` e `_`); `\|\|`; parênteses |
| Funções | `COUNT(*)`, `COUNT(expr)`, `SUM`, `AVG`, `MIN`, `MAX`; `COALESCE`, `LENGTH`, `ABS` |
| Transações | `BEGIN`, `START TRANSACTION`, `COMMIT`, `END`, `ROLLBACK`. DDL também é transacional |
| Outros | `EXPLAIN <select>`; tabela somente leitura `pagebase_catalogo (tipo, nome, tabela, sql)`; comentários `--` e `/* */` |

Regras de semântica:

- Onde PostgreSQL e SQLite divergem, vale o PostgreSQL: tipagem estrita, `NULL` por último em `ORDER BY ASC`, `LIKE` sensível a maiúsculas, divisão por zero é erro (`22012`), estouro de inteiro é erro (`22003`), coluna fora do `GROUP BY` é erro.
- `REAL` só guarda número finito: resultado infinito ou não numérico é erro (`22003`). `-0.0` e `0.0` são o mesmo valor em comparação, índice, `UNIQUE`, `GROUP BY` e `DISTINCT`.
- Texto ordena e compara por bytes (colação `C`).
- Conversão implícita só de `INTEGER` para `REAL`. `WHERE id = '5'` é erro de tipo (diverge do PostgreSQL, que converte o literal).
- Erro dentro de transação leva ao estado abortado (`25P02`) até o `ROLLBACK`, como no PostgreSQL. Uma exceção: instrução que cita `pg_catalog` devolve `0A000` com a dica para `pagebase_catalogo` e não muda o estado da transação. O `psql` manda essas consultas sozinho (Tab, `\d`) e esconde o erro do Tab; sem a exceção, autocompletar abortaria a transação de quem está digitando.
- Expressão ou cadeia de `JOIN` que gere árvore com mais de 200 níveis é recusada (`54001`). Parênteses e operadores em cadeia (`1+1+1+...`, `a OR b OR ...`) contam no mesmo teto.
- `%` só existe para `INTEGER`, como no PostgreSQL com `DOUBLE PRECISION`.
- Identificador sem aspas tem as letras de A a Z passadas para minúsculas; letra acentuada fica como foi escrita, como no PostgreSQL em UTF-8: `Cidade` e `CIDADE` são o mesmo nome, `Ação` e `AÇÃO` não. Identificador entre aspas não entra.

## Critérios de aceite

Cada um é sim ou não. O comando de prova roda na pasta do projeto; os que compilam ou rodam suíte passam por `python3 ../programa/bin/vez pesado 3`. O resultado vai para `docs/validacao.md`.

### Usar

1. **Primeiro uso pelo README.** Em pasta limpa, seguindo só o `README.md`, a pessoa instala, abre o prompt do `pagebase sql`, cria tabela, insere e consulta, sem servidor e sem `psql` instalado. Prova: QA executa o README do zero; `cargo test --test cli --test end_to_end`.
2. **Subconjunto de SQL.** Cada linha da tabela acima tem ao menos um caso em `tests/sql/` que passa. Comando fora da lista devolve erro com SQLSTATE e o servidor segue de pé. Prova: `cargo test --test sql_cases`.
3. **psql 18.** `psql -c` com várias instruções e `psql -f` funcionam: tabelas alinhadas, `NULL`, contagem de linhas, erro com mensagem e SQLSTATE (`VERBOSITY=verbose`), saída diferente de 0 em erro. No modo interativo o prompt mostra transação aberta (`*`) e abortada (`!`), e apertar Tab dentro de uma transação não muda o prompt nem perde o trabalho: `begin;`, `insert`, `select * from cli<TAB>`, outro `insert` e `commit;` gravam as duas linhas. Prova: `cargo test --test psql` (usa o `psql` real; nesta máquina, `/opt/homebrew/opt/libpq/bin/psql`); o modo interativo, com o Tab, é conferido pelo QA por pseudoterminal, com a saída em `docs/validacao.md`.
4. **Driver.** A crate `postgres` 0.19.15 conecta e roda `simple_query` e `batch_execute`. Mensagem do protocolo estendido recebe erro `0A000` e a conexão continua utilizável. Prova: `cargo test --test server`.
5. **Transações.** `ROLLBACK` desfaz escrita e DDL; o `ReadyForQuery` informa o estado certo (`I`, `T`, `E`), conferido por cliente de soquete cru; conexão que cai no meio da transação equivale a `ROLLBACK`; uma segunda conexão espera a transação da primeira e enxerga os dados depois do `COMMIT`; `BEGIN`, `INSERT`, consulta a `pg_catalog` (recebe `0A000`), o estado continua `T` e o `COMMIT` grava. Prova: `cargo test --test server`.

### Não perder dados

6. **Queda simulada em todos os pontos de escrita.** Para uma carga fixa por semente (DDL, inserção com divisão de página, `UPDATE`, `DELETE`, índice, `ROLLBACK`, checkpoint), o teste derruba o disco simulado em cada operação que altera o disco (escrever, sincronizar, truncar, criar, renomear, remover, sincronizar diretório), nas variantes "nada do que não foi sincronizado sobrevive", "tudo sobrevive", "subconjunto aleatório" e "escrita rasgada". Em todos os casos o banco reabre, passa na verificação de integridade e o conteúdo é igual ao estado depois do último commit confirmado ou depois do commit que estava em andamento. Inclui queda durante a própria recuperação. O teste imprime `pontos de escrita cobertos: N de N` e o tempo gasto; as duas varreduras somadas terminam em até 5 minutos nesta máquina. Prova: `cargo test --test crash_pages --test crash_sql -- --nocapture`.
7. **O teste de queda pega defeito.** Com o disco simulado mentindo no `sync` (responde OK sem sincronizar), a mesma varredura acusa perda de dados (commit confirmado ausente, ou abertura recusada por corrupção). Prova: caso `lying_disk_is_detected` em `tests/crash_pages.rs`.
8. **Queda de processo real.** Com clientes inserindo sem parar, o servidor leva `kill -9` 20 vezes em momentos sorteados por semente. Depois de cada religada: todo commit confirmado ao cliente está presente, toda transação de várias linhas aparece inteira ou não aparece, e a verificação de integridade passa. Prova: `cargo test --test crash_process`.
9. **Corrupção detectada.** Virar um bit em qualquer posição sorteada do arquivo de dados faz a leitura da página devolver erro de soma de verificação e a verificação de integridade acusar (`pagebase verificar` sai com 1); nunca dado errado em silêncio. Bit virado no WAL, em três casos: no primeiro commit e em um commit do meio, a abertura é recusada com `XX001`, o WAL fica intacto e `pagebase verificar` sai com 1, porque depois do dano há commits que foram confirmados; nos quadros do último commit, o dano não se distingue de escrita rasgada, então a recuperação descarta só essa transação, informa quantos quadros saíram (stderr) e abre no commit anterior. Nenhum commit é descartado sem aviso. Prova: `cargo test --test corruption --test cli`.
10. **Proteções de abertura e de sync.** Segunda instância no mesmo diretório recusa abrir com mensagem clara. Falha de `sync` ou de escrita no commit devolve o erro `08007` (resultado do commit desconhecido: conferir depois de religar), o motor recusa qualquer operação nova e, ao reabrir, o estado é o do último commit confirmado ou o do commit que falhou, inteiro, como no critério 6; testado com `LoseAll` e com `KeepAll`. Diretório com quadros em `pagebase.wal` e sem `pagebase.db` recusa abrir, em vez de criar um banco vazio por cima. Prova: `cargo test --test crash_pages`.

### Responder certo

11. **Diferencial contra o SQLite.** 300 sementes de 50 instruções (15 mil instruções) geradas dentro do subconjunto rodam no pagebase e no SQLite 3.55.0 (`rusqlite` 0.44.0, `bundled`): mesmo acerto ou erro por instrução, mesmas linhas, mesma ordem quando o `ORDER BY` é total, mesma contagem de linhas afetadas. Zero divergência fora da lista fechada em `tests/differential/DIVERGENCIAS.md`. Falha imprime a semente e o roteiro para reproduzir. Prova: `cargo test --test differential -- --nocapture`.
12. **B+tree contra modelo e volume.** 100 mil operações sorteadas (inserir, remover, buscar, varrer faixa) dão o mesmo resultado que um `BTreeMap`, com as invariantes da árvore conferidas. Carga de 200 mil linhas com índice secundário: `COUNT(*)` confere e a verificação de integridade passa. Prova: `cargo test --test btree_model --test volume`.
13. **Índice usado.** `EXPLAIN` mostra busca por índice para igualdade e faixa na primeira coluna de um índice, e varredura completa nos outros casos. Prova: `cargo test --test sql_cases`.

### Entender lendo

14. **Código legível por regra.** Todo arquivo de `src/` começa com comentário `//!` dizendo o papel e as invariantes do módulo; nenhum arquivo de `src/` passa de 600 linhas; `src/` inteiro tem no máximo 10 mil linhas; nenhuma dependência em tempo de execução; `#![forbid(unsafe_code)]`. Prova: `scripts/check-readability.sh`.
15. **Roteiro e raio-x.** `docs/leitura.md` percorre todos os módulos na ordem disco → SQL com link para cada arquivo; `docs/formato.md` descreve o arquivo de dados e o WAL campo a campo; `pagebase inspecionar` lê os arquivos crus (só leitura, sem trava e sem recuperação, então funciona com o servidor de pé ou morto), mostra cabeçalho, páginas e quadros do WAL, e a saída bate com `docs/formato.md`: depois de um `INSERT`, e também depois de um `kill -9`, há quadros no WAL; depois de religar há zero. `pagebase verificar` com o servidor de pé recusa com mensagem que manda fechar o outro processo. Prova: QA; `cargo test --test cli`.

### Aguentar entrada hostil

16. **Sem pânico.** 100 mil mensagens de protocolo e textos SQL aleatórios ou mutados por semente não derrubam o processo; 10 mil parênteses aninhados, 1 milhão de termos em `+`, 1 milhão em `OR` e 100 mil `JOIN` em cadeia devolvem `54001`, não estouro de pilha; uma cadeia de 200 termos e 200 parênteses aninhados avaliam certo pelo servidor; mensagem acima do limite é recusada; `--escuta` fora de loopback é recusado. Pânico em qualquer thread mata o processo em qualquer perfil de compilação, então o teste termina conferindo que o servidor é o mesmo processo do início e que o stderr dele não tem `panicked`. Prova: `cargo test --test robustness`.

### Projeto aberto

17. **Repositório pronto para publicar.** `LICENSE` (Apache-2.0), `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, modelos de issue e PR, CI para Linux e macOS rodando `scripts/check.sh`, `docs/primeiras-tarefas.md` com 8 tarefas ou mais, `README.md` em português e `README.en.md` curto, ambos com "Limites conhecidos". Prova: arquivos existem e o YAML carrega.
18. **Página.** `site/index.html` sem build, com 3 prints ou mais e 1 vídeo do produto real (sessão no prompt do `pagebase sql`, queda com `kill -9` e recuperação), contraste AA, navegação por teclado e `prefers-reduced-motion`. Prova: QA abre a página servida de `site/`.

## Limites conhecidos da v1 (vão para o README)

- Uma transação por vez: as outras conexões esperam. Transação aberta e parada bloqueia todo mundo.
- Só o protocolo de consulta simples. Drivers que exigem o protocolo estendido (comandos preparados e parâmetros: JDBC, psycopg 3, `tokio-postgres` com `query`) não funcionam. Testados: `psql` 18 e a crate `postgres` do Rust com `simple_query`. Outro cliente que só use consulta simples pode funcionar, mas não foi testado.
- `\d`, `\dt` e demais comandos do `psql` que consultam `pg_catalog` não funcionam; use `SELECT * FROM pagebase_catalogo`. Pelo mesmo motivo o Tab do `psql` não completa nomes de tabela e coluna; ele não atrapalha a transação aberta.
- Erro `08007` no `COMMIT` (falha de `sync` ou de escrita, disco cheio) quer dizer resultado desconhecido: o servidor pára, e depois de religar o commit pode estar lá ou não, sempre inteiro. Confira antes de repetir a escrita.
- Corrupção no WAL antes de um commit confirmado faz o banco recusar abrir; não há reparo na v1, só restaurar uma cópia. Corrupção só nos quadros do último commit é tratada como escrita rasgada: esse commit é descartado com aviso no stderr.
- Linha ou chave de índice codificada com mais de 1000 bytes é recusada (`54000`); a conta inclui os 8 bytes do número interno da linha. Expressão com mais de 200 níveis, contando operadores em cadeia, é recusada (`54001`); para lista longa use `IN (...)`.
- O texto do `CREATE TABLE` ou do `CREATE INDEX`, somado aos nomes, também tem de caber em 1000 bytes (`54000`). Dá umas 35 colunas com nomes comuns.
- `REAL` não guarda infinito nem NaN (`22003`).
- Até 32 conexões (`53300` acima disso), mensagem de até 8 MiB e `SELECT` com até 1664 colunas ou chaves de ordenação (`54000`).
- Não há cancelamento nem tempo máximo por instrução: uma consulta cara, como `LIKE` com texto e padrão enormes, segura o banco até terminar. O resultado é montado inteiro em memória antes de ir ao cliente.
- Junção é por laço aninhado. Sem índice na coluna do `ON`, a tabela de dentro fica na memória e o custo é o produto das tabelas; com índice, cada linha de fora custa cerca de 0,1 ms. O resultado de uma junção também é montado inteiro em memória: um `JOIN ... ON TRUE` entre tabelas grandes pode derrubar o processo por falta de memória (não testado).
- Soma de `REAL` é compensada, como no SQLite, e o último dígito pode diferir do PostgreSQL. Só o `GROUP BY` libera uma coluna: a chave primária no grupo não libera as outras, como faria no PostgreSQL.
- O arquivo não encolhe depois de `DELETE`; o espaço só volta com `DROP`.
- Sem senha e sem TLS: o servidor só escuta em loopback e qualquer processo local conecta.
- Transação e ordenação cabem em memória.
- Teto de cerca de 300 commits por segundo neste Mac: cada commit custa um `F_FULLFSYNC`, medido em 2,98 ms no protótipo. Carga grande vai dentro de transação.
- Queda de energia real não foi testada; é simulada pelo disco de teste. A garantia depende de o disco obedecer ao `sync`. A sincronização do diretório pai quando o diretório de dados é criado existe no código, mas o disco de teste não a enxerga.
- macOS ARM64 testado localmente. Linux só é conferido no CI depois da publicação. Windows não é suportado.
- O formato do arquivo pode mudar antes da 1.0; versão diferente é recusada na abertura. Cópia de segurança: parar o servidor e copiar o diretório.

## Próximas versões

1. Protocolo estendido (comandos preparados, parâmetros texto e binário) e `pg_catalog` mínimo para `\d`.
2. Leitores concorrentes com visão do WAL; depois MVCC.
3. Páginas de transbordo para linha grande, junção de páginas no `DELETE` e `VACUUM`.
4. Senha SCRAM-SHA-256, TLS e socket Unix.
5. `ALTER TABLE`, `DEFAULT`, chave estrangeira, `CHECK`, chave primária composta, autoincremento.
6. Subconsulta, `UNION`, `CASE`, `CAST`, `RETURNING`, `INSERT ... SELECT`, datas e `NUMERIC`.

## Fora de escopo

Replicação, particionamento, gatilhos, procedimentos, visões, janelas, JSON, busca textual, extensões e compatibilidade completa com o PostgreSQL.

## Depende de terceiros ou do dono

- Publicar em `edsuuu/pagebase` e ligar o GitHub Pages: os times não fazem push.
- Queda de energia real e Linux fora do CI não cabem nesta máquina (Docker parado).
