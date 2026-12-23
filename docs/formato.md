# Formato em disco

Descreve os bytes que o pagebase grava. O código correspondente está em `src/storage/page.rs`, `src/storage/pager.rs`, `src/storage/btree/node.rs`, `src/storage/wal.rs`, `src/value/encoding.rs` e `src/sql/catalog.rs`.

Todo inteiro é sem sinal e little-endian, salvo quando o texto diz outra coisa. CRC-32 é o do gzip (polinômio `0xEDB88320`). O formato pode mudar antes da 1.0; versão diferente é recusada na abertura.

## Diretório

Um diretório por banco, criado com modo `0700`. Arquivos com `0600`.

| Arquivo | Conteúdo |
|---|---|
| `pagebase.db` | O banco, em páginas de 4096 bytes. A página `n` começa no byte `n * 4096` |
| `pagebase.wal` | Commits que ainda não foram copiados para `pagebase.db` |
| `pagebase.lock` | Vazio. O processo que usa o banco mantém uma trava exclusiva nele. O arquivo nunca é apagado |
| `pagebase.db.novo` | Só existe durante a criação. Vira `pagebase.db` por renomeação, depois de sincronizado |

## Página

| Bytes | Campo |
|---|---|
| 0..4092 | Conteúdo, conforme o tipo da página |
| 4092..4096 | CRC-32 dos bytes 0..4092 |

O CRC existe só em `pagebase.db`. Em memória e no WAL esses 4 bytes valem zero, porque bytes seguidos do próprio CRC-32 levam qualquer CRC-32 a um resto que não depende do conteúdo. Com a página já selada, a soma do quadro do WAL não veria a troca de uma página íntegra por outra.

A soma é conferida em toda leitura do arquivo. Se não bate, a leitura devolve `XX001` com o número da página.

### Página 0: cabeçalho do banco

| Bytes | Campo |
|---|---|
| 0..8 | Mágica `PAGEBASE` |
| 8..12 | Versão do formato: 1 |
| 12..16 | Tamanho da página: 4096 |
| 16..20 | Total de páginas, contando esta e as livres |
| 20..24 | Primeira página livre; zero quando não há |
| 24..28 | Página raiz do catálogo; zero em um banco que ainda não tem catálogo |
| 28..4092 | Zeros |

### Página livre

| Bytes | Campo |
|---|---|
| 0..4 | Próxima página livre; zero na última |
| 4..4092 | Zeros |

`allocate` usa a primeira da lista antes de aumentar o arquivo e devolve sempre uma página zerada.

### Nó de árvore

Tabela, índice e catálogo são B+trees de bytes para bytes, e cada nó é uma página.

| Bytes | Campo |
|---|---|
| 0..4 | Próxima folha, na ordem das chaves; zero na última folha e nos nós internos |
| 4..6 | Nível: zero na folha, e um a mais a cada passo em direção à raiz |
| 6..8 | Número de células, `n` |
| 8..10 | Começo da área de células; 4092 em um nó vazio |
| 10..10 + 2n | Vetor de posições: em que byte da página começa cada célula, na ordem das chaves |
| começo..4092 | As células, coladas uma na outra, em qualquer ordem |

Os bytes entre o vetor e as células estão livres e não significam nada. Quando uma célula sai, as outras são encostadas, então o espaço livre é sempre um bloco só.

Célula:

| Bytes | Campo |
|---|---|
| 0..2 | Tamanho da chave |
| 2..4 | Tamanho do valor |
| 4.. | A chave e, logo depois, o valor |

Chave e valor de um registro somam no máximo 1000 bytes. Assim cabem ao menos 4 células em qualquer nó.

No nó interno o valor tem 4 bytes, o número da página filha, e a chave é o limite de baixo dela: tudo o que há naquele filho é maior ou igual ao limite e menor que o limite da célula seguinte. A primeira chave de um nó interno é igual ao limite que o pai dá a ele; na borda esquerda da árvore esse limite é a chave vazia.

A raiz nunca muda de página. Quando ela enche, as duas metades vão para páginas novas e a raiz sobe um nível. Remoção não junta páginas, então pode haver folha com zero célula.

### Chave

A árvore compara chaves byte a byte. A codificação faz essa ordem ser a dos valores. Cada coluna é uma marca de 1 byte e o conteúdo:

| Valor | Marca | Conteúdo |
|---|---|---|
| `BOOLEAN` | 1 | 0 ou 1, em 1 byte |
| `INTEGER` | 1 | 8 bytes big-endian com o bit de sinal invertido |
| `REAL` | 1 | Os 64 bits IEEE 754 em big-endian: com o bit de sinal invertido se o número é positivo ou zero, com todos os bits invertidos se é negativo. `-0.0` é gravado como `0.0` |
| `TEXT` | 1 | O UTF-8, com cada byte zero trocado por `00 FF`, e o fim marcado por `00 00` |
| `NULL` | 2 | Nada |

A marca põe `NULL` depois de todo valor. Ela não diz o tipo: só se comparam chaves que têm os mesmos tipos nas mesmas posições.

O número da linha (`rowid`) é codificado como o conteúdo de `INTEGER`, sem a marca: 8 bytes.

### Linha

Os valores em sequência, na ordem das colunas. Cada um é uma marca de 1 byte e o conteúdo:

| Marca | Valor | Conteúdo |
|---|---|---|
| 0 | `NULL` | Nada |
| 1 | `INTEGER` | 8 bytes, complemento de dois |
| 2 | `TEXT` | Tamanho em 4 bytes e o UTF-8 |
| 3 | `REAL` | 8 bytes, IEEE 754; sempre finito |
| 4 | `BOOLEAN` | 0 ou 1, em 1 byte |

## Árvores do banco

| Árvore | Chave | Valor |
|---|---|---|
| Catálogo | O nome, codificado como chave de `TEXT` | Linha (tipo, nome, tabela, página raiz, SQL de criação) |
| Tabela | Número da linha, 8 bytes | Linha com as colunas na ordem do `CREATE TABLE` |
| Índice | As colunas do índice codificadas como chave e, no fim, os 8 bytes do número da linha | Nada |

O cabeçalho do banco aponta para a raiz do catálogo, e o catálogo para as outras. Tabela e índice dividem os mesmos nomes. O tipo é um destes textos:

| Tipo | O que é | SQL guardado |
|---|---|---|
| `tabela` | Tabela | O `CREATE TABLE` como foi escrito |
| `indice` | Índice criado com `CREATE INDEX` | O `CREATE INDEX` como foi escrito |
| `restricao` | Índice único de `PRIMARY KEY` ou `UNIQUE` | Um `CREATE UNIQUE INDEX` equivalente |

As colunas não têm formato próprio: quem lê o banco analisa o SQL guardado. O teto de 1000 bytes por registro vale também aqui.

O número da linha começa em 1 e cada linha nova recebe o maior da tabela mais um. Se a remoção esvaziou a última folha, conta o limite de baixo dela, que é maior que toda chave restante.

## WAL

### Cabeçalho

| Bytes | Campo |
|---|---|
| 0..8 | Mágica `PAGEBWAL` |
| 8..12 | Versão do formato: 1 |
| 12..20 | Sal, sorteado a cada reinício do WAL |
| 20..24 | CRC-32 dos bytes 0..20 |

Depois do cabeçalho vêm os quadros, colados um no outro. O quadro `i`, contado de zero, começa no byte `24 + i * 4120`.

### Quadro

| Bytes | Campo |
|---|---|
| 0..4 | Número da página |
| 4..8 | Marca de commit: total de páginas do banco no último quadro da transação; zero nos outros |
| 8..12 | Número da transação, contado de 1 desde o último reinício do WAL |
| 12..20 | O sal do cabeçalho |
| 20..24 | CRC-32 dos bytes 0..20 e da página |
| 24..4120 | A página inteira, com os 4 bytes finais em zero |

Um quadro é íntegro quando o sal é o do cabeçalho e o CRC confere. Cada um se prova sozinho, sem depender do vizinho.

### Regras de escrita

1. Uma transação é uma escrita só, no fim do WAL. O último quadro leva a marca de commit.
2. O WAL é sincronizado antes de o cliente receber a confirmação e antes de a transação seguinte ser escrita.
3. No checkpoint, as páginas vão para `pagebase.db`, ele é sincronizado e só então o WAL é truncado, sincronizado, recebe um cabeçalho com sal novo e é sincronizado de novo.

### Leitura na abertura

A recuperação lê todos os quadros completos, na ordem, e aplica as transações que chegaram inteiras. O primeiro quadro que não é íntegro encerra a parte aproveitada.

Pelas regras 1 e 2, uma queda só estraga a última transação escrita, a de número seguinte ao do último commit íntegro. Isso decide o que fazer com o resto do arquivo:

| O que há depois do último commit íntegro | Significado | O que acontece |
|---|---|---|
| Nada | WAL inteiro | Abre |
| Bytes sem nenhum quadro íntegro de outra transação | Commit que não terminou de ser gravado | Abre no último commit íntegro e avisa quantos quadros saíram |
| Um quadro íntegro de outra transação | O dano está em commit confirmado | Recusa abrir (`XX001`) e não altera nenhum arquivo |

Também recusam abrir: cabeçalho do WAL inválido com qualquer byte depois dele, e WAL com mais de 24 bytes sem `pagebase.db`. WAL ausente, vazio ou com até 24 bytes conta como vazio.

Antes de copiar as páginas, a recuperação sincroniza o WAL. O processo anterior pode ter morrido entre escrever e sincronizar, e então os quadros lidos estariam só na memória do sistema.

### O que o formato não detecta

- Dano só nos quadros do último commit é igual a uma escrita interrompida. O commit sai, com aviso.
- WAL apagado por fora, ou cortado no fim de um commit, parece um WAL mais curto.
- `pagebase.db` trocado por uma cópia antiga com o WAL novo ao lado. Para copiar um banco, pare o servidor e copie o diretório inteiro.
