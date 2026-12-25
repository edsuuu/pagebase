# pagebase: arquitetura

Uma crate Rust (`pagebase`, com biblioteca e binário do mesmo nome), edição 2024, `rust-version = "1.89"`, sem dependência em tempo de execução. Código em inglês, comentários e mensagens ao usuário em português.

## Módulos

A seta de dependência só aponta para baixo nesta tabela.

| Módulo | Papel | Depende de |
|---|---|---|
| `main.rs`, `cli/` | Linha de comando: `servir`, `sql`, `verificar`, `inspecionar`. Argumentos lidos à mão. `main` instala o gancho de pânico que aborta o processo | `server`, `database`, `storage` |
| `server/` | Protocolo PostgreSQL v3 sobre `std::net`, uma thread por conexão | `database` |
| `database.rs` | Fachada: `Database::open`, `Session::execute(sql)`, trava de transação | `sql`, `storage` |
| `sql/lexer.rs`, `ast.rs`, `parser/` | Texto → AST. Descida recursiva escrita à mão, árvore de no máximo 200 níveis | `value` |
| `sql/catalog.rs` | Tabelas e índices, guardados em uma B+tree | `storage::btree`, `value` |
| `sql/binder.rs` | Troca nomes por posições e confere tipos | `catalog`, `ast`, `expression` |
| `sql/planner.rs` | Monta o plano (junção, agrupamento) e o texto do `EXPLAIN` | `binder`, `catalog`, `access` |
| `sql/access.rs` | Escolhe entre varrer e usar índice, no `WHERE` e no `ON` | `catalog`, `expression` |
| `sql/expression.rs` | Avalia expressão sobre uma linha, lógica de três valores | `value` e os operadores de `ast` |
| `sql/executor/` | Operadores em iterador: varredura, busca por índice, filtro, projeção, junção, agregação, ordenação, limite; escrita; criar e remover; acordo entre tabela e índice | `planner`, `storage::btree` |
| `value/` | `Value`, `Type`, codificação de linha e de chave ordenável por bytes | nada |
| `storage/btree/` | B+tree de bytes para bytes: nó, busca, inserção com divisão, remoção, cursor de faixa | `storage::pager` |
| `storage/check.rs` | Verificação de integridade | `btree`, `pager` |
| `storage/pager.rs` | Transação de páginas: leitura, escrita em memória, commit, checkpoint, recuperação, lista livre | `page`, `wal`, `disk` |
| `storage/wal.rs` | Quadros do WAL, soma por quadro, leitura na recuperação | `page`, `disk` |
| `storage/page.rs` | Página de 4096 bytes, cabeçalho, CRC-32 escrito à mão | nada |
| `disk/` | Fronteira com o sistema de arquivos: traits `Disk` e `DiskFile`; `RealDisk` (`std::fs`) e `SimulatedDisk` (memória, com queda injetada) | nada |
| `error.rs` | `Error` com SQLSTATE | nada |

A única interface é `Disk`: é fronteira externa e tem duas implementações reais. O resto é tipo concreto.

Assinatura indicativa:

```rust
pub trait Disk: Send + Sync {
    fn open(&self, name: &str, create: bool) -> Result<Box<dyn DiskFile>>;
    fn exists(&self, name: &str) -> Result<bool>;
    fn rename(&self, from: &str, to: &str) -> Result<()>;
    fn sync_directory(&self) -> Result<()>;
}
pub trait DiskFile: Send {
    fn read_at(&self, buffer: &mut [u8], offset: u64) -> Result<usize>;
    fn write_at(&mut self, data: &[u8], offset: u64) -> Result<()>;
    fn sync(&mut self) -> Result<()>;
    fn truncate(&mut self, length: u64) -> Result<()>;
    fn length(&self) -> Result<u64>;
}
```

## Formato em disco

Um diretório por banco, criado com modo `0700`; arquivos com `0600`.

| Arquivo | Conteúdo |
|---|---|
| `pagebase.db` | Páginas de 4096 bytes. Página 0 é o cabeçalho: mágica, versão do formato, tamanho da página, total de páginas, cabeça da lista livre, raiz do catálogo. Toda página termina com o CRC-32 do próprio conteúdo; em memória e no WAL esses bytes valem zero |
| `pagebase.wal` | Cabeçalho (mágica, versão, sal sorteado a cada reinício, CRC) e quadros. Quadro = número da página, total de páginas do banco se for o último quadro do commit (zero nos outros), número da transação, sal, CRC do próprio quadro, imagem inteira da página |
| `pagebase.lock` | Trava exclusiva (`File::try_lock`) enquanto o processo está de pé |

Dentro de `pagebase.db`:

- **Catálogo**: B+tree na raiz indicada pelo cabeçalho. Linha = (tipo, nome, tabela, página raiz, SQL de criação).
- **Tabela**: B+tree de `rowid` (inteiro de 64 bits gerado, oculto) → linha codificada.
- **Índice**: B+tree de (colunas codificadas, `rowid`) → vazio. `PRIMARY KEY` e `UNIQUE` são índice único criado junto com a tabela.
- **Nó**: página com vetor de posições e células de tamanho variável. Folhas ligadas para a varredura de faixa. Chave e valor somam no máximo 1000 bytes, o que garante pelo menos 4 células por página. A raiz nunca muda de página, então o número guardado no catálogo vale para sempre.
- **Chave**: codificação que preserva a ordem na comparação byte a byte (`NULL` por último, inteiro com sinal invertido em big-endian, real por bits ajustados, texto com terminador escapado). A mesma codificação serve a índice, `GROUP BY`, `DISTINCT` e `ORDER BY`. Dois valores iguais em SQL têm de dar os mesmos bytes: `-0.0` é codificado como `0.0`, e infinito e NaN nunca chegam aqui, porque toda conta `REAL` com resultado não finito já devolveu `22003`. Cada tipo tem a sua codificação e elas não se comparam entre si; por isso o planejador só busca no índice quando o literal, depois da conversão implícita, tem o tipo da coluna. Coluna `REAL` com literal inteiro usa o índice (o literal vira `REAL`). Coluna `INTEGER` com literal `REAL` (`id < 5.5`) não usa: a coluna é que seria convertida, e a consulta faz varredura com filtro.
- **Lista livre**: páginas liberadas por `DROP`, encadeadas.

`docs/formato.md` traz o campo a campo e é escrito junto com o código.

## Fluxo de dados

**Consulta.** `cli` lê a instrução do prompt, ou `server` lê a mensagem `Query` de um cliente → `Session::execute` → `lexer` → `parser` → `planner` (nomes, tipos, índice) → `executor` puxa linhas dos operadores → `btree` → `pager` entrega a página (páginas sujas da transação, depois páginas confirmadas ainda no WAL, depois `pagebase.db` com conferência do CRC) → linhas voltam como `RowDescription`, `DataRow`, `CommandComplete`, `ReadyForQuery`.

**Escrita e commit.** A instrução altera páginas só em memória (mapa de páginas sujas da transação). No commit:

1. Todos os quadros da transação vão para o fim do WAL em uma única escrita; o último leva a marca de commit.
2. `sync` do WAL. No macOS, `File::sync_all` da biblioteca padrão usa `F_FULLFSYNC`.
3. Só então o cliente recebe a confirmação.
4. As páginas passam para o mapa "confirmadas e ainda não copiadas".

`ROLLBACK` descarta o mapa de páginas sujas. Nada de transação aberta chega ao arquivo de dados, então não existe desfazer em disco.

**Commit com resultado desconhecido.** Se a escrita ou o `sync` do passo 1 ou 2 falhar, os quadros podem já estar no arquivo com marca de commit e CRC válidos, e a próxima recuperação pode aplicá-los. O motor não tenta desfazer: depois de um `sync` falho o disco não é confiável nem para truncar. O commit devolve `08007` ("resultado do commit desconhecido; confira depois de religar"), o motor fica envenenado e recusa leitura e escrita, e `servir` manda o erro ao cliente e termina com código diferente de 0. Na reabertura vale o commit anterior ou o commit que falhou, inteiro. Erro antes do passo 1 é erro comum e não envenena. Operação recusada pelo motor parado recebe `57P02`, não `08007`: dela se sabe que não aconteceu nada. Se o commit deu certo e o checkpoint seguinte falhou, o cliente recebe a confirmação, porque a transação está sincronizada no WAL, e o servidor termina do mesmo jeito. Antes de terminar, o servidor espera até um segundo o cliente falar ou sair, porque há cliente que descarta a resposta quando vê a conexão fechar.

**Checkpoint.** Com `checkpoint_frames` quadros ou mais no WAL depois de um commit, e sempre na abertura. `checkpoint_frames` é parâmetro de construção do paginador, sem opção na linha de comando: 1000 no produto, 8 nas varreduras de queda, para a carga de teste passar por checkpoint com poucas operações.

1. Copia as páginas confirmadas para `pagebase.db`.
2. `sync` de `pagebase.db`.
3. Trunca o WAL para zero e sincroniza.
4. Grava cabeçalho novo com sal novo e sincroniza.

**Recuperação, em toda abertura.** Lê todos os quadros do WAL conferindo sal e CRC de cada um. Aplica as transações inteiras até o primeiro quadro inválido e segue até o fim do arquivo só para decidir se o que sobrou é cauda rasgada ou corrupção:

- Cada commit é sincronizado antes de o próximo ser escrito, e cada transação vai ao WAL em uma escrita só. Então uma queda só estraga a última transação escrita, e o número dela é o do último commit íntegro mais um.
- **Corrupção:** existe um quadro íntegro de qualquer outra transação. Isso prova que houve escrita depois do commit estragado, logo ele foi confirmado. A abertura é recusada com `XX001`, sem aplicar, truncar nem tocar em nenhum arquivo.
- **Cauda rasgada:** todos os outros casos. Descarta o que vem depois do último commit íntegro, aplica o restante e faz o checkpoint. Se algum byte foi descartado, a recuperação devolve a contagem de quadros e a linha de comando avisa no stderr.

Antes de aplicar, a recuperação sincroniza o WAL. O processo anterior pode ter morrido entre escrever e sincronizar; sem isso, uma queda de energia durante a cópia deixaria meia transação em `pagebase.db` e nenhuma no WAL.

Limite: dano que caiba inteiro nos quadros do último commit é igual, byte a byte, a uma escrita rasgada. Esse commit sai com o aviso. Está nos limites do README.

Reaplicar é inofensivo: os quadros são imagens inteiras.

**Abertura do diretório.** Antes da recuperação:

| Situação | O que acontece |
|---|---|
| Diretório não existe | Cria só o último nível (`create_dir`, modo `0700`) e sincroniza o diretório pai, para a entrada sobreviver à queda. Pai inexistente é erro |
| Sem `pagebase.db` e sem quadros no WAL | Banco novo: `pagebase.db` nasce em arquivo temporário, é sincronizado e renomeado; só depois o WAL é criado, e o diretório é sincronizado antes do primeiro quadro |
| Sem `pagebase.db` e com quadros no WAL | Recusa abrir (`XX001`): alguém apagou, moveu ou restaurou só parte do diretório. Criar um banco vazio apagaria commits. A ordem de criação acima garante que queda nenhuma produz este estado |
| Com `pagebase.db` e sem WAL | Cria o WAL vazio |

**Não existe desligamento limpo.** O processo não trata sinal: parar é matar, e ligar sempre passa pela recuperação. O caminho de queda é o caminho normal, por isso é o mais testado.

## Concorrência

Uma transação por vez. `Database` guarda o motor atrás de um `Mutex` com `Condvar` e a marca de que há uma transação aberta; a sessão sabe se é a dela. Instrução solta espera a marca sair, executa e confirma. `BEGIN` reserva o banco até `COMMIT`, `ROLLBACK`, erro ou queda da conexão. O erro já desfaz a transação e solta o banco; a sessão fica abortada sem prender as outras. Isolamento é serial por construção.

Mensagem `Query` com várias instruções e sem comando de transação roda como uma transação implícita, como no PostgreSQL: erro em uma desfaz todas. `BEGIN` no meio da mensagem leva junto o que veio antes dele, e o que um `COMMIT` da mesma mensagem já confirmou fica, com a resposta enviada antes do erro.

## Protocolo

- Início: `SSLRequest` e `GSSENCRequest` recebem `N`; `CancelRequest` é ignorado; `StartupMessage` 3.0 recebe `AuthenticationOk`, `ParameterStatus` (`server_version = 18.0 (pagebase <versão>)`, `client_encoding = UTF8`, `server_encoding`, `DateStyle`, `standard_conforming_strings`, `integer_datetimes`), `BackendKeyData`, `ReadyForQuery`. Usuário e banco são aceitos e ignorados.
- Consulta simples completa: várias instruções por mensagem, consulta vazia, estado `I`, `T` ou `E` no `ReadyForQuery`, `ErrorResponse` com severidade, SQLSTATE e mensagem.
- Tipos anunciados: `int8` (20), `float8` (701), `text` (25), `bool` (16), sempre em texto.
- `Parse`, `Bind`, `Describe`, `Execute` e `Close` recebem `0A000`, e o servidor descarta até o `Sync`.
- Consulta a `pg_catalog` recebe `0A000` com a dica para `pagebase_catalogo` e **não muda o estado da transação**: em `T` o `ReadyForQuery` continua `T`; em `E` vale o `25P02` de sempre. O motivo é o `psql`: Tab manda sozinho `SELECT c.relname, NULL::pg_catalog.text FROM pg_catalog.pg_class ...` e esconde o erro, e sem a exceção o trabalho da transação se perde. A decisão vem antes de analisar: a instrução cita `pg_catalog` se esse identificador aparece nos tokens dela. Fora de literal e de comentário, portanto, e sem depender de o resto ser SQL que o analisador aceita (`::`, `"Schema"`, `E'...'`, `OPERATOR(...)`): o lexer entrega o que não conhece como um pedaço, e quem recusa é o analisador. O resto da mensagem é descartado como em qualquer erro.

## Linha de comando

```
pagebase servir      --dados DIR [--porta 4220] [--escuta 127.0.0.1]
pagebase sql         --dados DIR [-c "SQL"]      # sem servidor; prompt, argumento ou entrada padrão
pagebase verificar   --dados DIR                 # integridade; sai com 0 ou 1
pagebase inspecionar --dados DIR [--pagina N] [--wal]
```

| Comando | Trava | Recuperação | Com o servidor de pé |
|---|---|---|---|
| `servir`, `sql` | Pega | Roda | O segundo processo falha na trava |
| `verificar` | Pega | Roda, como a próxima religada rodaria | Recusa: "feche-o antes de verificar". Sai com 1 em qualquer erro de integridade, inclusive abertura recusada por corrupção |
| `inspecionar` | Não pega | Não roda | Funciona. Abre `pagebase.db` e `pagebase.wal` só para leitura e mostra os bytes como estão, inclusive quadros ainda não copiados e quadros inválidos. Com o servidor escrevendo, pode pegar um commit pela metade, e a saída avisa |

## Decisões

| Decisão | Alternativa | Motivo |
|---|---|---|
| WAL só de refazer, com imagem inteira da página, e páginas sujas presas em memória até o commit | ARIES com desfazer e registro lógico | Recuperação de uma passada, reaplicável, cabe em uma tela. Teto: a transação cabe em memória e cada commit grava 4 KiB por página tocada. Saída: registro por diferença |
| Sem desligamento limpo | Tratar sinal e fechar com checkpoint | A biblioteca padrão não trata sinal, e um caminho só para parar seria um caminho pouco testado |
| Uma transação por vez | Leitores com visão do WAL; MVCC | Correção antes de vazão. Teto: transação parada bloqueia todos. Saída: item 2 das próximas versões |
| Uma B+tree de bytes para tabela, índice e catálogo | Árvore tipada por uso; heap com índice à parte | Um algoritmo para ler e testar. A ordem fica na codificação da chave |
| `DELETE` não junta páginas | Rebalancear e liberar folha vazia | A junção é a parte mais sujeita a erro da árvore. Teto: o arquivo não encolhe. Saída: junção e `VACUUM` |
| Célula de no máximo 1000 bytes | Páginas de transbordo | Mais um formato para testar em queda. O erro é claro e o limite está no README |
| Página de 4096 bytes | 8192 | É o bloco do APFS e do ext4; metade do volume de WAL |
| Analisador de SQL escrito à mão | Crate `sqlparser` 0.64 | O subconjunto é fechado: o que o analisador aceita, o banco executa. A AST da crate cobre dialetos inteiros e exigiria recusar centenas de variantes. Ler o analisador faz parte do objetivo |
| Protocolo escrito à mão sobre `std::net` | Crate `pgwire` 0.44 | Traria `tokio` e dezenas de crates para um protocolo que o protótipo resolveu em 100 linhas |
| Só consulta simples na v1 | Protocolo estendido já | Exige inferir tipo de parâmetro e formato binário. O `psql` não usa. É a primeira coisa da próxima versão |
| CRC-32 escrito à mão | `crc32fast` 1.5.6 | Vinte linhas com vetor de teste conhecido, e mantém o binário sem dependência |
| Semântica do PostgreSQL com tipagem estrita | Semântica do SQLite | O servidor atende clientes do PostgreSQL. O SQLite continua oráculo dentro do subconjunto em que os dois concordam |
| Oráculo é `rusqlite` 0.44.0 com SQLite 3.55.0 embutido, só em teste | `sqlite3` do sistema por subprocesso | Erro por instrução e valores tipados, e a versão do oráculo é a mesma em qualquer máquina |
| Gerador de casos com semente, escrito à mão | `proptest` 1.12 | Reproduzir é passar a semente. Dez linhas de gerador |
| Erro de `sync` ou de escrita no commit envenena o motor para leitura e escrita | Tentar de novo; seguir atendendo leitura | Depois de um `fsync` falho o sistema pode ter descartado as páginas; tentar de novo confirmaria dado que não está no disco. Leitura mostraria um estado que a religada pode não confirmar |
| Gancho de pânico em `main` (`std::panic::set_hook`: imprime e chama `std::process::abort()`), mais `panic = "abort"` e `overflow-checks = true` no perfil de release | Capturar pânico por conexão; `panic = "abort"` também em `[profile.dev]` | Estado em memória depois de pânico não é confiável; religar passa pela recuperação. O gancho vale em qualquer perfil, então o binário que os testes sobem morre igual ao de release. Com `panic = "abort"` no perfil dev o `cargo test` compila a biblioteca duas vezes (medido) |
| Falha no commit é resultado desconhecido (`08007`) | Prometer que o commit não aconteceu | Os quadros já foram escritos e a recuperação pode aplicá-los; desfazer exigiria confiar no disco que acabou de falhar |
| CRC por quadro, com o número da transação dentro | CRC encadeado com o quadro anterior | Com a cadeia, perder o bloco que tem o fim de um quadro também tira a prova do seguinte, e um último commit de um quadro só passaria por cauda rasgada. Sozinho, qualquer quadro íntegro de transação posterior prova a corrupção |
| Corrupção no meio do WAL recusa abrir | Parar no primeiro quadro inválido e seguir | Seguir descartaria commits confirmados e truncaria a prova. Recusar deixa os arquivos intactos |
| Teto de 200 níveis na árvore, contando laços do analisador | Limitar só a recursão; avaliador sem recursão | Cadeia plana gera árvore funda à esquerda, e avaliar ou liberar 1 milhão de nós encadeados estoura a pilha (medido). Um contador no analisador protege planejador, avaliador e `Drop` de uma vez |
| Só loopback, sem senha | Senha em texto ou MD5 | Ambas são fracas. SCRAM pede SHA-256, HMAC e PBKDF2, que não se escrevem à mão. Fica para a próxima versão, com crate auditada |
| Uma crate só | Workspace com várias | Menos arquivos. A regra de dependência entre módulos é conferida na revisão |
| Porta padrão 4220 | 5432 | Não disputa a porta com um PostgreSQL instalado |

## Segurança

- **Rede.** Escuta só em endereço de loopback; `--escuta` com outro endereço é recusado. Não há senha nem TLS, e isso está no README: qualquer processo local lê e escreve.
- **Arquivos.** Diretório `0700`, arquivos `0600`.
- **Entrada do cliente.** Mensagem de no máximo 8 MiB; 32 conexões (a 33ª recebe `53300`); 10 segundos para concluir o início; árvore de no máximo 200 níveis, contados na recursão e em cada volta dos laços que aprofundam a árvore (operadores binários em cadeia, `JOIN` em cadeia), com erro `54001`; se a pilha de 2 MiB da thread de conexão não der para 200 níveis no perfil de desenvolvimento, a thread é criada com `stack_size` de 8 MiB e o teto não baixa; aritmética inteira conferida; nenhum caminho de entrada pode entrar em pânico (critério 16).
- **Arquivo como entrada.** Todo comprimento e deslocamento lido do disco é validado antes de usar. Página com CRC errado vira erro `XX001`, nunca leitura fora dos limites.
- **Código.** `#![forbid(unsafe_code)]`. Nenhuma dependência no binário. Dependências de teste com versão exata (`=`) e `Cargo.lock` no repositório.
- **Relato de falha.** `SECURITY.md` aponta para o relato privado do GitHub; nenhum e-mail no repositório.

## Falhas

| Falha | O que acontece |
|---|---|
| Queda antes do `sync` do WAL | A transação não existe: quadros sem marca de commit válida são ignorados |
| Queda depois do `sync`, antes da resposta | A transação existe; o cliente não soube. Permitido |
| Escrita rasgada no fim do WAL | O CRC do quadro falha, a aplicação pára no último commit íntegro e a linha de comando avisa quantos quadros saíram |
| Quadro inválido e, depois, quadro íntegro de outra transação | Corrupção: recusa abrir (`XX001`) e não toca nos arquivos |
| Bit virado só nos quadros do último commit | Igual a escrita rasgada: o commit sai, com aviso. Limite conhecido |
| Queda no meio do checkpoint | `pagebase.db` pode ter página rasgada; o WAL ainda tem todas as imagens e a recuperação reaplica |
| Queda entre o `sync` do banco e o reinício do WAL | Reaplica tudo de novo, sem efeito |
| Queda no reinício do WAL | WAL vazio ou com cabeçalho incompleto e sem quadros conta como vazio; o banco já está sincronizado |
| Cabeçalho do WAL inválido com quadros depois | Corrupção: recusa abrir (`XX001`) em vez de descartar commits |
| Queda durante a recuperação | A recuperação recomeça do zero na próxima abertura |
| Queda na criação do banco | Criado em arquivo temporário, sincronizado e renomeado, com o diretório sincronizado antes do primeiro quadro: existe inteiro ou não existe. O diretório de dados recém-criado tem o pai sincronizado |
| `pagebase.wal` com quadros e sem `pagebase.db` | Recusa abrir (`XX001`), com mensagem que diz o que falta |
| Bit virado em `pagebase.db` | Erro na leitura da página. Sem reparo na v1 |
| Erro de `sync`, de escrita ou disco cheio no commit | O commit devolve `08007`, resultado desconhecido. O motor recusa tudo e o processo termina com código diferente de 0. Ao religar vale o commit anterior ou este, inteiro |
| Dois processos no mesmo diretório | O segundo falha na trava e sai |
| Conexão cai com transação aberta | `ROLLBACK` e a trava é liberada |
| Erro de SQL dentro de transação | Estado abortado; `COMMIT` vira `ROLLBACK` |
| Consulta a `pg_catalog` dentro de transação (Tab do `psql`) | Erro `0A000` e a transação segue aberta |
| Pânico em qualquer thread | O gancho imprime e aborta o processo, em qualquer perfil; religar passa pela recuperação |
| Disco que mente no `sync` | Fora do alcance do software. O disco simulado prova que os testes notariam (critério 7) |

## Como os testes provam

**Disco simulado.** `SimulatedDisk` guarda, por arquivo, o conteúdo sincronizado e a fila de operações ainda não sincronizadas; o mesmo vale para criação e renomeação até o `sync_directory`. Conta cada operação que altera o disco. Com `crash_at(n)`, a operação `n` e todas as seguintes falham. `crash_image(mode, seed)` devolve o disco como ficaria depois da queda:

| Modo | O que sobrevive do que não foi sincronizado |
|---|---|
| `LoseAll` | Nada |
| `KeepAll` | Tudo, inclusive a operação em andamento |
| `Random` | Cada operação pendente, sorteada; a escrita que sobrevive pode ficar inteira ou em pedaços |
| `Torn` | Tudo, mas da última escrita pendente de cada arquivo só pedaços sorteados, que podem ser o fim sem o começo |
| `KillProcess` | Tudo continua visível e continua sem estar sincronizado: o processo morreu, a máquina não. Só faz diferença quando há outra queda durante a recuperação |

É mais cruel que um disco real de propósito. `lying_sync` faz o `sync` responder OK sem sincronizar, para provar que a varredura detecta perda.

**Varredura de queda.** Roda a carga sem falha e conta `N` operações. Para cada ponto de 0 a `N` e cada modo: roda até cair, gera a imagem, reabre, verifica a integridade e compara o conteúdo com o estado depois do último commit confirmado ou do commit em andamento. Há duas varreduras: páginas (`tests/crash_pages.rs`) e SQL (`tests/crash_sql.rs`). O laço das duas é o mesmo, em `tests/common/sweep.rs`.

O custo é mantido baixo sem tirar ponto de escrita:

- O paginador dos testes usa `checkpoint_frames = 8`, então a carga passa por vários checkpoints com poucas centenas de operações, e cada WAL recuperado é curto.
- Queda dentro da recuperação não é o produto completo. Para cada par (tipo da operação em que caiu, modo), uma imagem é escolhida e todas as operações da recuperação dela são derrubadas, uma por vez. Tipos: escrita e `sync` do WAL, escrita e `sync` de `pagebase.db` no checkpoint, truncar e regravar o cabeçalho do WAL, criar, renomear e sincronizar diretório.
- Meta: as duas varreduras somadas em até 5 minutos e a prova geral em até 15, nesta máquina, no perfil de desenvolvimento (`opt-level = 1`), com `RUST_TEST_THREADS=2`. Cada varredura imprime o tempo. Se passar da meta, diminui-se a carga, nunca os pontos.

Falha de `sync` no commit tem caso próprio: com `LoseAll` a reabertura mostra o commit anterior, com `KeepAll` mostra o commit que falhou, e nos dois o erro foi `08007`. O disco simulado começa dentro do diretório de dados; a sincronização do diretório pai na criação é conferida por leitura do `RealDisk`, não por teste.

**Diferencial.** O gerador monta, por semente, esquema, escrita e consultas bem tipadas dentro do subconjunto e emite o texto nos dois dialetos (por exemplo `NULLS LAST` explícito e tabela `STRICT` no SQLite, `BOOLEAN` como inteiro). O SQLite roda com `PRAGMA case_sensitive_like = ON`. Estouro de `INTEGER` e divisão por zero viram, no texto do SQLite, uma conta que ele recusa. A comparação usa valores tipados, não texto. O que não dá para alinhar fica fora do gerador e listado em `tests/differential/DIVERGENCIAS.md`.

**Processo real.** `tests/crash_process.rs` sobe o binário, grava pela rede e mata com `SIGKILL`. Cobre queda de processo, não de energia.

**Portas.** Teste que sobe servidor tenta de 4221 a 4229 até uma abrir. A 4220 fica para a demonstração.

## Página do projeto (`site/`)

HTML, CSS e um script pequeno (`page.js`), sem build e sem nada de terceiros. Sem JavaScript, a leitura de `parafuso-0423` já vem impressa e o conteúdo continua inteiro.

**Direção**: a página inteira é uma listagem em papel de formulário contínuo. Furos nas duas margens (no celular, só na esquerda), faixas verdes e claras alternadas, picote entre as cinco folhas e o número de cada uma na margem. O título é a linha de cabeçalho da listagem. A primeira folha é o próprio produto: um índice de verdade, com a consulta, a raiz, a página interna e a folha em escada, e um fio que sai da linha lida e chega à página que ela aponta.

- **Pauta**: tudo anda em linhas de 24 px (`--row`): uma linha de texto por linha, duas por faixa, um furo em cada. O cabeçalho da folha da árvore tem três linhas e a linha lida é a quarta da janela; por isso cada folha desce cinco linhas e o fio sai reto.
- **Folhas**: `scripts/site-pages.py` cria o banco, lê as páginas com `pagebase inspecionar` e escreve as listagens em `site/index.html`. Refazer depois de mudar o formato ou o `inspecionar`.
- **Tokens e componentes**: em `site/styles.css`, mostrados funcionando em `docs/design-system.html`, que usa o mesmo arquivo.
- **Tipos**: IBM Plex Mono 400 e 500 em tudo (SIL OFL, `site/fonts/` com a licença): 28 px no título de folha, 16 no cabeçalho, 15 no texto e 14 no dado impresso.
- **Tema**: claro e escuro por `prefers-color-scheme`, com vídeo e prints em cada um.
- **Movimento**: a busca lê uma folha a cada 400 ms e o fio até a próxima se traça em 200. Com `prefers-reduced-motion`, aparece lido de uma vez.
- **Teste**: `qa/page.spec.ts`, no Playwright, no Chromium, no Firefox e no WebKit. É a única parte do repositório que usa Node.
