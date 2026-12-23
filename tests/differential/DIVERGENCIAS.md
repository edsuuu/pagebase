# Onde o jatoba-db e o SQLite não combinam

Lista fechada. O teste `differential` roda o mesmo roteiro nos dois bancos, e qualquer diferença fora daqui é defeito.

## Escrito de outro jeito no SQLite

O gerador emite estes casos e o texto do SQLite é ajustado para pedir a mesma coisa.

| Assunto | jatoba-db, como o PostgreSQL | No roteiro do SQLite |
|---|---|---|
| Tipagem | Estrita | Tabela `STRICT` |
| `BOOLEAN` | Tipo próprio | `INT` com 0 e 1 |
| `PRIMARY KEY` | Recusa `NULL` | `NOT NULL` explícito. O tipo é `INT`, porque `INTEGER PRIMARY KEY` dá um número à linha no lugar do `NULL` |
| `NULL` em `ORDER BY` | Por último em `ASC`, primeiro em `DESC` | `NULLS LAST` e `NULLS FIRST` |
| `LIKE` | Diferencia maiúsculas, `\` é o escape | `PRAGMA case_sensitive_like = ON` e `ESCAPE '\'` |
| Divisão e resto por zero | Erro `22012` | `CASE` com uma conta que o SQLite recusa; sozinho ele devolve `NULL` |
| Estouro de `INTEGER` | Erro `22003` | O mesmo `CASE`; sozinho ele devolve `REAL` |
| `COALESCE` com `INTEGER` e `REAL` | Sempre `REAL` | Soma `0.0`; sozinho ele devolve o inteiro |
| `OFFSET` sem `LIMIT` | Aceito | `LIMIT -1 OFFSET n` |
| `START TRANSACTION` | Aceito | `BEGIN` |
| Nome no `ON` | Só as tabelas lidas até ali | Todo o `FROM`: o mesmo nome pode ser ambíguo lá. O gerador sempre qualifica no `ON` |
| Ordem das linhas em `UPDATE` | A da tabela, e ela decide se um valor único está ocupado | `NOT INDEXED` |
| Erro dentro de transação | Desfaz tudo e recusa até o `ROLLBACK` (`25P02`) | O teste desfaz a transação e recusa o resto por ele |

## Fora do gerador

Aqui não há resposta comum para comparar. O que tem regra escrita é provado nos roteiros de `tests/sql/`.

| Assunto | jatoba-db | SQLite |
|---|---|---|
| Conta `REAL` que estoura | Erro `22003` | Infinito |
| `-0.0` | Mesmo valor que `0.0`; o gerador não escreve `-0.0`, e quando uma conta dá `-0.0` a comparação trata os dois como iguais | O mesmo valor, mas a coluna guarda `0.0` |
| `INTEGER` contra `REAL` acima de 2^53 | O inteiro é convertido e pode arredondar | Comparação exata |
| Valor de outro tipo na escrita | Erro `42804` | Converte quando não perde nada: `'5'` em `INTEGER`, `1.0` em `INTEGER`, `5` em `TEXT` |
| Expressão mal tipada em consulta | Erro `42883` ou `42804` | Compara e converte entre tipos |
| `NULL` escrito dentro de conta ou em toda a lista do `COALESCE` | O resultado segue o tipo do outro lado, ou `TEXT` sem nenhum | Sem tipo |
| Menos valores que colunas no `INSERT` sem lista | O resto fica `NULL` | Erro |
| Coluna repetida na lista do `INSERT` ou no `SET` | Erro | Aceita |
| `LIMIT` ou `OFFSET` negativo | Erro `2201W` ou `2201X` | Sem limite |
| `LIMIT NULL` | Sem limite | Erro |
| `ORDER BY` por valor fixo que não é posição | Erro | Aceita |
| Coluna solta fora do `GROUP BY` e de agregada | Erro `42803`, mesmo com a chave primária no `GROUP BY` | Aceita e escolhe o valor de uma linha do grupo |
| `ORDER BY` com `DISTINCT` por algo fora da lista | Erro `42P10` | Aceita |
| Mesmo nome de tabela ou apelido duas vezes no `FROM` | Erro `42712` | Só erra se um nome ficar ambíguo |
| `ON` que cita tabela ainda não lida | Erro `42P01` | Aceita |
| Apelido da lista no `HAVING` | Erro `42703` | Aceita |
| `GROUP BY` por valor fixo que não é posição | Erro `42601` | Aceita |
| `SUM` de `INTEGER` | Erro `22003` só se o total não couber em 64 bits | Erro também na soma parcial; o gerador não soma os inteiros grandes |
| `SUM` e `AVG` de `TEXT` ou `BOOLEAN`, `MIN` e `MAX` de `BOOLEAN` | Erro `42883` | Calcula |
| Padrão de `LIKE` terminado em `\` | Erro `22025` | Aceita |
| `DROP TABLE IF EXISTS` com o nome de um índice | Erro `42809` | Aceita |
| `BEGIN` dentro de transação, `COMMIT` fora dela | Aceita | Erro |
| Várias instruções em uma mensagem | Uma transação só | Uma transação por instrução |
| Conta que pode falhar em `WHERE`, `ORDER BY`, com `LIMIT` ou antes de um `HAVING` | Depende de quais linhas são avaliadas | Idem, em outra ordem |
| Linha ou chave acima de 1000 bytes | Erro `54000` | Aceita |
| `EXPLAIN` e `jatoba_catalogo` | Próprios | Outros formatos |

## Conferido de outra forma

- Sem `ORDER BY`, as linhas são comparadas sem ordem. Com `LIMIT` e sem `ORDER BY`, só a quantidade.
- O SQLSTATE é comparado com a regra que o SQLite diz ter falhado. Em `UPDATE` que viola uma restrição basta os dois recusarem, porque cada um pode parar em uma linha ou regra diferente. No `INSERT`, uma linha com dois erros pode dar aqui o de tipo e lá o outro.
- `JOIN` e `LEFT JOIN` entre até três tabelas, `GROUP BY`, `HAVING`, `DISTINCT` e as cinco agregadas entram no roteiro, e `REAL` é comparado bit a bit, inclusive em `SUM` e `AVG`: os dois somam com compensação.
