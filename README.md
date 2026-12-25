# pagebase

```sh
pagebase sql --dados ./meubanco
```

Banco relacional em Rust, com B+tree, WAL e transações, em um comando só. Não precisa de servidor nem de cliente instalado. Duas promessas: não perder commit confirmado e dar para entender lendo. O código cabe em um fim de semana e segue um [roteiro](docs/leitura.md) do disco até o SQL.

Serve para estudar como um banco funciona por dentro e para projeto pequeno em uma máquina só. **Não é para produção** com muitos clientes, nem substitui o PostgreSQL ou o SQLite.

<picture>
  <source srcset="docs/evidencias/design/fold-1440-dark.jpg" media="(prefers-color-scheme: dark)">
  <img src="docs/evidencias/design/fold-1440-light.jpg" alt="Página do pagebase: listagem em papel de formulário contínuo, com a busca de uma chave descendo da raiz à folha do índice">
</picture>

[Página do projeto](https://edsuuu.github.io/pagebase/) · [English version](README.en.md)

## Começar

Precisa de macOS ou Linux e de Rust 1.89 ou mais novo.

```sh
git clone https://github.com/edsuuu/pagebase
cd pagebase
cargo install --path . --locked
pagebase sql --dados ./meubanco
```

Se o terminal não achar o `pagebase`, falta `~/.cargo/bin` no `PATH`; o mesmo programa está em `./target/release/pagebase`.

O diretório é criado na primeira vez. Escreva o SQL no prompt e termine cada instrução com `;`:

```text
pagebase 0.1.0 em ./meubanco. Cada instrução termina com ;. Para fechar: sair ou Ctrl+D.
pagebase> CREATE TABLE cliente (id INTEGER PRIMARY KEY, nome TEXT NOT NULL, cidade TEXT);
CREATE TABLE
pagebase> INSERT INTO cliente VALUES (1, 'Ana', 'Recife'), (2, 'Bia', NULL),
     ...>   (3, 'Caio', 'Belém');
INSERT 0 3
pagebase> SELECT nome, cidade FROM cliente WHERE id >= 2 ORDER BY nome;
 nome | cidade
------+--------
 Bia  | NULL
 Caio | Belém
(2 linhas)
pagebase> BEGIN;
BEGIN
pagebase> DELETE FROM cliente;
DELETE 3
pagebase> ROLLBACK;
ROLLBACK
pagebase> SELECT COUNT(*) FROM cliente;
 count
-------
     3
(1 linha)
pagebase> sair
```

Abra de novo e os dados continuam lá, mesmo depois de um `kill -9`: toda abertura passa pela recuperação.

O mesmo comando roda uma instrução ou um arquivo, sem prompt:

```sh
pagebase sql --dados ./meubanco -c "SELECT COUNT(*) FROM cliente"
pagebase sql --dados ./meubanco < roteiro.sql
```

De um arquivo, o primeiro erro para o roteiro e a saída é 1.

## Usar de outro programa

```sh
pagebase servir --dados ./meubanco
```

O servidor fala o protocolo de consulta simples do PostgreSQL em `127.0.0.1:4220`, sem senha. Conecte com um cliente que use só esse modo, como a crate `postgres` do Rust com `simple_query` ou o `psql`. Um diretório só abre em um processo por vez: feche o `pagebase sql` antes.

## O que aceita

`INTEGER`, `REAL`, `TEXT`, `BOOLEAN` e `NULL`; `CREATE` e `DROP` de tabela e índice; `INSERT`, `UPDATE`, `DELETE`; `SELECT` com `JOIN` e `LEFT JOIN`, `GROUP BY`, `HAVING`, agregadas, `DISTINCT`, `ORDER BY`, `LIMIT` e `OFFSET`; `EXPLAIN`; transações. A lista completa, com exemplos, está em [`docs/sql.md`](docs/sql.md). O que fica fora responde com erro e SQLSTATE, nunca com resultado diferente do pedido.

## Linha de comando

| Comando | O que faz |
|---|---|
| `pagebase sql --dados DIR [-c "SQL"]` | SQL sem servidor: prompt no terminal, argumento ou entrada padrão |
| `pagebase servir --dados DIR [--porta 4220] [--escuta 127.0.0.1]` | Servidor do protocolo de consulta simples do PostgreSQL |
| `pagebase verificar --dados DIR` | Confere o banco inteiro; sai com 0 ou 1. Pede o banco fechado |
| `pagebase inspecionar --dados DIR [--pagina N] [--wal]` | Mostra páginas e quadros do WAL como estão no disco, mesmo com o banco em uso |

O banco é um diretório com `pagebase.db`, `pagebase.wal` e `pagebase.lock`. Para copiar, feche o `pagebase` e copie o diretório inteiro. O formato está em [`docs/formato.md`](docs/formato.md).

## Como a durabilidade é provada

O commit grava as páginas alteradas no WAL, em uma escrita, chama `sync` (no macOS, `F_FULLFSYNC`) e só então responde. A abertura aplica as transações que chegaram inteiras. Os testes atacam essa regra:

| Teste | O que faz | Medido em 23/12/2026, macOS ARM64 |
|---|---|---|
| `crash_pages` | Derruba um disco simulado em cada operação de escrita, sincronização, truncamento e renomeação, inclusive durante a recuperação | 229 de 229 pontos, 9647 reaberturas |
| `crash_sql` | O mesmo com uma carga de SQL | 146 de 146 pontos, 11902 reaberturas |
| `crash_pages`, disco que mente | O `sync` responde sem sincronizar; a varredura tem de acusar perda | 222 de 229 quedas acusadas |
| `crash_process` | 20 `kill -9` no servidor com três clientes gravando | Nenhuma transação perdida nem pela metade |
| `corruption` | Vira bits no banco e no WAL | 1160 no banco e 2964 no WAL, todos acusados |
| `differential` | Instruções sorteadas por semente, comparadas com o SQLite 3.55.0 | 16 mil instruções sem divergência |

Para repetir: `cargo test --test crash_pages --test crash_sql --test crash_process --test differential -- --nocapture`. O disco simulado é mais cruel que um disco real, mas continua sendo uma simulação.

## Limites conhecidos

- Um processo por vez em cada diretório. No servidor, uma transação por vez: as outras conexões esperam. Transação aberta e parada bloqueia todo mundo.
- O prompt do `pagebase sql` não tem histórico, edição com as setas nem Tab. No macOS, o terminal não aceita linha com mais de 1023 bytes: quebre a linha ou use `pagebase sql --dados DIR < arquivo.sql`.
- O servidor só tem o protocolo de consulta simples. Drivers que exigem o protocolo estendido (comandos preparados e parâmetros: JDBC, psycopg 3, `tokio-postgres` com `query`) não funcionam. Testados: `psql` 18 e a crate `postgres` do Rust com `simple_query`.
- `\d`, `\dt` e os demais comandos do `psql` que consultam `pg_catalog` não funcionam; use `SELECT * FROM pagebase_catalogo`. O Tab não completa nomes, mas não atrapalha a transação aberta.
- Erro `08007` no `COMMIT` (falha de `sync` ou de escrita, disco cheio) quer dizer resultado desconhecido: o banco para, e depois de abrir de novo o commit pode estar lá ou não, sempre inteiro. Confira antes de repetir a escrita.
- Corrupção no WAL antes de um commit confirmado faz o banco recusar abrir; não há reparo, só restaurar uma cópia. Corrupção só nos quadros do último commit é igual a uma escrita interrompida: esse commit é descartado, com aviso.
- Linha ou chave de índice com mais de 1000 bytes codificados é recusada (`54000`), contando 8 bytes do número interno da linha. O texto do `CREATE TABLE` ou `CREATE INDEX`, somado aos nomes, também (umas 35 colunas com nomes comuns).
- Expressão com mais de 200 níveis, contando operadores em cadeia, é recusada (`54001`); para lista longa use `IN (...)`.
- `REAL` não guarda infinito nem NaN (`22003`). Texto ordena por bytes, sem regras do português.
- Até 32 conexões, mensagem de até 8 MiB e `SELECT` com até 1664 colunas ou chaves de ordenação.
- Não há cancelamento nem tempo máximo por instrução. O resultado é montado inteiro em memória antes de ir ao cliente, então um resultado enorme pode derrubar o processo.
- Transação e ordenação cabem em memória.
- Junção é por laço aninhado. Sem índice na coluna do `ON`, o custo é o produto das tabelas. Um `JOIN ... ON TRUE` entre tabelas grandes pode derrubar o processo por falta de memória (não testado).
- Só o `GROUP BY` libera uma coluna: a chave primária no grupo não libera as outras, como faria no PostgreSQL. A soma de `REAL` é compensada e o último dígito pode diferir dele.
- O arquivo não encolhe depois de `DELETE`; o espaço só volta com `DROP`.
- Sem senha e sem TLS: o servidor só escuta em loopback e **qualquer processo local lê e escreve**.
- Cada commit custa uma sincronização do disco: cerca de 3 ms no Mac medido, ou uns 300 commits por segundo. Carga grande vai dentro de uma transação.
- Queda de energia real não foi testada.
- Testado em macOS ARM64 e, pelo CI, em Linux (Ubuntu). Escuta em `::1` não tem teste. Windows não é suportado.
- Na versão mínima, Rust 1.89, o CI só confere que o código compila; os testes rodam no Rust estável.
- O formato do arquivo pode mudar antes da 1.0; versão diferente é recusada na abertura.

## Contribuir

[`CONTRIBUTING.md`](CONTRIBUTING.md), [primeiras tarefas](docs/primeiras-tarefas.md), [código de conduta](CODE_OF_CONDUCT.md) e [política de segurança](SECURITY.md).

## Licença

[Apache-2.0](LICENSE). A fonte IBM Plex Mono, usada na página em `site/`, segue a [SIL OFL](site/fonts/IBMPlexMono-OFL.txt).
