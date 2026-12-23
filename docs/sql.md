# SQL aceito

A lista é fechada. O que não está aqui devolve erro com SQLSTATE `0A000` (não aceito), `42601` (sintaxe) ou `42883` (função que não existe aqui, como `now()`), nunca um resultado diferente do pedido. Onde PostgreSQL e SQLite divergem, vale o PostgreSQL.

Os blocos abaixo rodam em sequência, em um banco vazio, no prompt de:

```sh
pagebase sql --dados ./meubanco
```

## Tipos

| Tipo | Outros nomes | Guarda |
|---|---|---|
| `INTEGER` | `INT`, `BIGINT` | Inteiro de 64 bits |
| `REAL` | `DOUBLE PRECISION`, `FLOAT` | Número de 64 bits, sempre finito |
| `TEXT` | `VARCHAR`, sem tamanho | UTF-8 |
| `BOOLEAN` | `BOOL` | `TRUE` ou `FALSE` |

Todos aceitam `NULL`. A tipagem é estrita: a única conversão implícita é de `INTEGER` para `REAL`. `WHERE id = '5'` é erro, mesmo com `id` inteiro.

## Criar e remover

```sql
CREATE TABLE IF NOT EXISTS cliente (
    id INTEGER PRIMARY KEY,
    nome TEXT NOT NULL,
    email TEXT UNIQUE,
    cidade TEXT
);
CREATE TABLE pedido (id INTEGER PRIMARY KEY, cliente INTEGER, valor REAL, pago BOOLEAN);
CREATE INDEX IF NOT EXISTS pedido_cliente ON pedido (cliente);
CREATE UNIQUE INDEX cliente_nome_cidade ON cliente (nome, cidade);
```

- As restrições são `PRIMARY KEY` (uma coluna), `NOT NULL` e `UNIQUE`, escritas na coluna. Para unicidade em várias colunas, `CREATE UNIQUE INDEX`.
- `DROP TABLE [IF EXISTS] nome` e `DROP INDEX [IF EXISTS] nome`. O índice de `PRIMARY KEY` ou `UNIQUE` só sai junto com a tabela.
- Nomes sem aspas têm as letras de A a Z passadas para minúsculas. Letra acentuada fica como foi escrita: `Cidade` e `CIDADE` são o mesmo nome, `Ação` e `AÇÃO` não. Nome entre aspas duplas não é aceito.

## Escrever

```sql
INSERT INTO cliente (id, nome, cidade) VALUES (1, 'Ana', 'Recife'), (2, 'Bia', NULL), (3, 'Caio', 'Belém');
INSERT INTO pedido VALUES (10, 1, 50, TRUE), (11, 2, 7.5, FALSE), (12, 1, 2.5, TRUE), (13, NULL, 1, FALSE);
UPDATE cliente SET cidade = 'Natal' WHERE id = 2;
DELETE FROM pedido WHERE cliente IS NULL;
```

Sem lista de colunas, `INSERT` aceita menos valores que colunas e completa com `NULL`. `UPDATE` confere a unicidade linha por linha, como o PostgreSQL.

## Consultar

```sql
SELECT nome, cidade FROM cliente WHERE id >= 1 ORDER BY nome LIMIT 2 OFFSET 1;
SELECT c.nome, p.valor FROM cliente c JOIN pedido p ON p.cliente = c.id ORDER BY p.valor DESC;
SELECT c.nome, p.id FROM cliente c LEFT JOIN pedido p ON p.cliente = c.id ORDER BY 1, 2;
SELECT cliente, COUNT(*), SUM(valor), AVG(valor) AS media FROM pedido GROUP BY cliente HAVING COUNT(*) > 1;
SELECT DISTINCT cidade FROM cliente;
SELECT 1 + 1 AS soma, 'sem FROM';
```

| Cláusula | Aceito |
|---|---|
| Lista | `*`, `tabela.*`, expressão, `AS apelido` (o `AS` é opcional), `DISTINCT` |
| `FROM` | Uma tabela, com apelido; `[INNER] JOIN ... ON` e `LEFT [OUTER] JOIN ... ON` |
| `WHERE`, `HAVING` | Expressão booleana |
| `GROUP BY` | Expressão, apelido ou posição |
| `ORDER BY` | Expressão, apelido ou posição, com `ASC` ou `DESC`. `NULL` vem por último em `ASC` e primeiro em `DESC` |
| `LIMIT`, `OFFSET` | Número não negativo ou `NULL` |

Coluna fora do `GROUP BY` e fora de uma agregada é erro (`42803`). A junção é por laço aninhado, com busca por índice na tabela de dentro quando o `ON` compara uma coluna indexada.

## Expressões e funções

| Grupo | Aceito |
|---|---|
| Literais | Inteiro, decimal (`1.5`, `.5`, `1e3`), `'texto'` (aspas simples dobradas dentro), `TRUE`, `FALSE`, `NULL` |
| Aritmética | `+ - * / %`; `%` só entre inteiros |
| Comparação | `= <> != < <= > >=` |
| Lógica | `AND`, `OR`, `NOT`, com três valores |
| Testes | `IS [NOT] NULL`, `[NOT] IN (lista)`, `[NOT] BETWEEN`, `[NOT] LIKE` (`%` e `_`, `\` escapa) |
| Texto | `\|\|` |
| Funções | `COALESCE`, `LENGTH`, `ABS` |
| Agregadas | `COUNT(*)`, `COUNT(expr)`, `SUM`, `AVG`, `MIN`, `MAX` |

```sql
SELECT nome || '!' AS grito, LENGTH(nome), ABS(-3), COALESCE(cidade, 'sem cidade') FROM cliente WHERE nome LIKE 'A%';
SELECT 7 / 2 AS inteira, 7 % 2 AS resto, 7.0 / 2 AS quebrada;
```

Texto ordena e compara por bytes (colação `C`): maiúsculas vêm antes das minúsculas e `LIKE` diferencia as duas. Divisão por zero é `22012`; resultado que não cabe é `22003`.

## Transações

```sql
BEGIN;
DELETE FROM pedido;
ROLLBACK;
```

`BEGIN` ou `START TRANSACTION`, `COMMIT` ou `END`, `ROLLBACK`. `CREATE` e `DROP` também são desfeitos. Uma mensagem com várias instruções e sem `BEGIN` vale inteira ou não vale.

Há uma transação por vez: no servidor, as outras conexões esperam. Um erro desfaz a transação na hora, e a sessão responde `25P02` até o `ROLLBACK`. A exceção é a consulta a `pg_catalog`, que clientes do PostgreSQL mandam sozinhos: ela devolve `0A000` e não mexe na transação.

## Ver o que existe

```sql
SELECT tipo, nome, tabela FROM pagebase_catalogo;
EXPLAIN SELECT nome FROM cliente WHERE id = 2;
```

`pagebase_catalogo (tipo, nome, tabela, sql)` é somente leitura e lista tabelas e índices. `EXPLAIN` mostra se a consulta usa índice: isso acontece em igualdade e faixa na primeira coluna do índice, com um valor do mesmo tipo.

Comentários `--` e `/* */` são aceitos.

## Erros mais comuns

| SQLSTATE | Quando |
|---|---|
| `0A000` | Recurso fora da lista |
| `42601` | Erro de sintaxe |
| `42P01`, `42703` | Tabela ou coluna que não existe |
| `42804`, `42883` | Tipo errado |
| `23502`, `23505` | `NOT NULL` ou unicidade violada |
| `25P02` | Transação abortada |
| `54000`, `54001` | Linha grande demais; expressão com mais de 200 níveis |
| `08007` | Resultado do commit desconhecido: abra de novo e confira |
