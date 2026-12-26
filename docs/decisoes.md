# pagebase: decisões

> **Nota de 26/12/2026.** Cada entrada vale para a data dela. O que elas dizem não ter rodado por falta de publicação já rodou: CI em Linux e macOS ([51821676926](https://github.com/edsuuu/pagebase/actions/runs/51821676926)) e Pages ([51821676817](https://github.com/edsuuu/pagebase/actions/runs/51821676817)). O estado atual está em [validacao.md](validacao.md).

Decisões tomadas sem o dono, com o que foi executado para apoiar cada uma. As de arquitetura estão em `docs/arquitetura.md`.

## Planejamento, 2026-12-22

### Executado nesta máquina

Protótipo descartável em pasta temporária própria, já apagada.

| O que | Comando | Resultado |
|---|---|---|
| Servidor mínimo do protocolo PostgreSQL (Python, 100 linhas, consulta simples) com o `psql` 18.3 | `/opt/homebrew/opt/libpq/bin/psql -X -h 127.0.0.1 -p 4220 -c "select 1; insert into t values (1); select 1"` e um roteiro pela entrada padrão | Conecta com protocolo 3.0, manda `SSLRequest` (respondido com `N`), não faz consulta no início, mostra tabela, `NULL`, `INSERT 0 1`, erro e várias instruções em uma mensagem. `\dt` manda uma consulta a `pg_catalog`. `pg_isready` responde "accepting connections" |
| Crate `postgres` 0.19.15 contra o mesmo servidor | `cargo run` de um cliente com `simple_query`, `batch_execute` e `query` | `simple_query` e `batch_execute` funcionam. `query` (protocolo estendido) recebe o erro e a conexão segue utilizável |
| Custo do commit durável | 200 escritas de 4 KiB, cada uma seguida de `F_FULLFSYNC`; depois o mesmo com `fsync` | `F_FULLFSYNC`: 2,98 ms por commit, 335 por segundo. `fsync`: 0,10 ms, mas não garante o disco no macOS |
| Vídeo a partir de texto | `ffmpeg -f lavfi -i color=... -vf ass=t.ass -c:v libx264 -pix_fmt yuv420p` e extração de um quadro | Gera MP4 H.264 de 1280x720 com fonte Menlo e acentos. Espaço no início da linha some: usar `\h` |

Não testado: Linux, queda de energia real, CI, e tudo o que é código do produto.

### Conferido na web

- Rust estável: 1.100.1 (2026-11-25). Instalados aqui: 1.97.1 (padrão) e 1.100.0. `File::lock` e `File::try_lock` são estáveis desde a 1.89.0. O `sync_all` da biblioteca padrão chama `fcntl(F_FULLFSYNC)` em plataformas Apple (`library/std/src/sys/fs/unix.rs`).
- crates.io: `rusqlite` 0.44.0 (SQLite 3.55.0 embutido, mínimo Rust 1.89), `postgres` 0.19.15, `pgwire` 0.44.0, `sqlparser` 0.64.0, `crc32fast` 1.5.6.
- GitHub Actions: `actions/checkout` v7.0.1, `configure-pages` v6.0.0, `upload-pages-artifact` v5.0.1, `deploy-pages` v5.0.1.

### Decisões de processo

- **Sem `rust-toolchain.toml`.** Fixar a 1.100.1 faria o rustup baixar um toolchain fora da pasta do projeto. Vale `rust-version = "1.89"`; local roda na 1.97.1 e o CI confere a mínima.
- **`psql` pelo caminho do Homebrew.** Não está no `PATH`, mas já existe em `/opt/homebrew/opt/libpq/bin/psql` (18.3). Nada a instalar.
- **Só uma tarefa Rust por vez.** As tarefas dividem a mesma árvore de trabalho; duas em paralelo quebrariam a compilação uma da outra. Só a T8, que não compila, roda junto com a T7.
- **Commits.** O programa manda commits locais na `main` sem esperar aprovação; isso vale sobre a regra pessoal de branch e de autorização a cada commit. Da regra pessoal ficam a mensagem de uma linha e a ausência de coautoria. O planejamento não criou o repositório: a T1 cria e inclui estes documentos no primeiro commit.
- **Comentário de cabeçalho em todo módulo.** A regra pessoal pede comentário só em caso extremo. Aqui o produto é o código lido, então todo arquivo abre com `//!` dizendo papel e invariantes. Dentro das funções vale a regra de sempre.
- **Código em inglês, interface em português.** Módulos, tipos e arquivos de teste em inglês; subcomandos, opções, mensagens de erro e a tabela `pagebase_catalogo` em português.
- **Vídeo renderizado da sessão real.** A gravação guarda a saída e os tempos do terminal por pseudoterminal e o `ffmpeg` desenha o vídeo. Não captura a tela do dono, não depende de permissão de gravação de tela, e a página diz como foi feito.
- **Arquivos de teste dentro de `target/`** (`CARGO_TARGET_TMPDIR`), para os testes não escreverem fora da pasta do projeto.

### Cortes da v1 que o dono pode querer rever

- Protocolo estendido fora: a maioria dos drivers não conecta de forma útil. É o primeiro item da próxima versão.
- Sem senha e só em loopback.
- Linha de até 1000 bytes.
- Sem autoincremento, `DEFAULT`, `ALTER TABLE` e chave estrangeira.

## Revisão do plano, 2026-12-22

O plano foi reprovado com dez pontos. Os dez procedem. Oito foram corrigidos como pedido; em dois a correção ficou diferente da sugerida, e um item de um deles foi rejeitado. As correções estão em `docs/objetivo.md`, `docs/arquitetura.md` e `docs/plano.md`.

### Executado para conferir

Em pasta temporária própria, já apagada. Compilação por `vez pesado 3` com `CARGO_BUILD_JOBS=2`; servidor de teste em `127.0.0.1:4227`, encerrado.

| Ponto | O que rodou | Resultado |
|---|---|---|
| 1. Tab do `psql` | Servidor de teste em Python com as duas regras do plano antigo e o `psql` 18.3 em pseudoterminal: `begin;`, `insert`, `select * from cli` + Tab, `insert`, `commit;` | Confirmado. O prompt vai de `*` para `!`, o segundo `insert` recebe `25P02` e o `commit;` responde `ROLLBACK`. O `psql` não mostra o erro do Tab |
| 4. Pânico no binário de teste | Crate mínima: uma thread entra em pânico, o teste de integração sobe o binário por `CARGO_BIN_EXE_*` | Confirmado. Sem nada: o binário segue e sai com 0. Com o gancho (`take_hook`, `set_hook`, `abort`): morre com sinal 6. Com `panic = "abort"` em `[profile.dev]`: também morre com sinal 6, mas o `cargo test -v` mostra a biblioteca compilada duas vezes, uma com `-C panic=abort` para o binário e outra sem, para os testes |
| 5. Árvore funda | Na mesma crate: `Box` encadeados à esquerda, montados em laço em uma thread, e depois liberados | Confirmado. 200 níveis: monta e libera. 1 milhão: `fatal runtime error: stack overflow, aborting`, sinal 6 |

A consulta que o `psql` 18.3 mandou no Tab, para o caso de `tests/server.rs`:

```sql
SELECT c.relname, NULL::pg_catalog.text FROM pg_catalog.pg_class c WHERE c.relkind IN ('r', 'S', 'v', 'm', 'f', 'p') AND (c.relname) LIKE 'cli%' AND pg_catalog.pg_table_is_visible(c.oid) AND c.relnamespace <> (SELECT oid FROM pg_catalog.pg_namespace WHERE nspname = 'pg_catalog')
UNION ALL
SELECT NULL::pg_catalog.text, n.nspname FROM pg_catalog.pg_namespace n WHERE n.nspname LIKE 'cli%' AND n.nspname NOT LIKE E'pg\\_%'
LIMIT 1000
```

Os pontos 2, 3, 6, 7, 8, 9 e 10 foram conferidos lendo o desenho; não há código de produto para rodar.

### O que cada ponto virou

| Ponto | Veredito | Correção |
|---|---|---|
| 1. Tab do `psql` aborta a transação | Procede | Instrução que cita `pg_catalog` devolve `0A000` e não muda o estado. Detecção pelos tokens lidos até o primeiro erro do lexer, porque a consulta traz `::` antes de `pg_catalog`. Caso em `tests/sql/` (T4), em `tests/server.rs` (T6) e Tab real no QA (T9) |
| 2. Falha de `sync` não garante que o commit sumiu | Procede | Resultado desconhecido, SQLSTATE `08007`, motor envenenado também para leitura. Critério 10 aceita o commit anterior ou o que falhou. Testes com `LoseAll` e `KeepAll`. Limite no README |
| 3. Corrupção no meio do WAL descarta commits | Procede; correção ampliada e um item rejeitado | Ver abaixo |
| 4. Teste de pânico passa com pânico | Procede; usada a alternativa | Ver abaixo |
| 5. Cadeia plana estoura a pilha | Procede | Teto de 200 níveis na árvore, contando laços de operador e de `JOIN`, erro `54001`. Critério 16 com 1 milhão de `+`, 1 milhão de `OR` e 100 mil `JOIN` |
| 6. `inspecionar` e `verificar` sem regra de trava | Procede | `inspecionar` lê arquivos crus, sem trava e sem recuperação. `verificar` pega a trava e recusa com o servidor de pé. Roteiro da T9 reordenado |
| 7. Varredura de queda cara demais | Procede | `checkpoint_frames` como parâmetro de construção (1000 e 8), carga de poucas centenas de operações, queda na recuperação por par (tipo, modo), meta de 5 minutos para as varreduras e 15 para a prova geral |
| 8. WAL com quadros e sem `pagebase.db` | Procede | Recusa abrir; `RealDisk` sincroniza o pai ao criar o diretório; caso de teste na T2 |
| 9. `-0.0`, infinito, NaN e literal `REAL` em índice `INTEGER` | Procede | `-0.0` codificado como `0.0`; resultado não finito é `22003`; índice só quando o literal tem o tipo da coluna depois da conversão. Casos em `tests/sql/` |
| 10. T4 sem `src/server/` | Procede | `src/server/{messages,connection}.rs` e `tests/end_to_end.rs` entram na T4 com o mínimo; a T6 fica com o resto |

### Onde a correção ficou diferente da sugerida

- **Ponto 3, regra de corrupção ampliada.** A regra sugerida (depois do quadro inválido, um quadro com marca de commit seguido de outro válido) não pega o caso em que o quadro estragado é o próprio quadro de commit de uma transação do meio: depois dele só há uma marca de commit, a última. A regra adotada também conta a marca de commit gravada no cabeçalho do quadro inválido.
- **Ponto 3, limite que sobra.** Dano que caiba inteiro na última escrita, ou que zere a marca de commit do penúltimo commit, é igual byte a byte a uma escrita rasgada. Nenhuma regra sobre este formato separa os dois. Fica como limite conhecido, com aviso no stderr.
- **Ponto 4, gancho em vez de `[profile.dev]`.** As duas saídas funcionam (medido). O gancho vale em qualquer perfil, inclusive um perfil que alguém crie, e não faz o `cargo test` compilar a biblioteca duas vezes, o que pesa em uma máquina dividida por 15 times. `panic = "abort"` continua no release.
- **Ponto 2, `08007` e não `58030`.** `08007` é o código do PostgreSQL para resolução de transação desconhecida, que é exatamente o caso; `58030` diz só erro de entrada e saída.
- **Ponto 5, teto de 200.** O plano antigo tinha 100 só para a recursão. Com os laços contando, 100 recusaria listas de `OR` que aparecem em SQL gerado. O teste positivo de 200 termos e 200 parênteses pelo servidor prova que o teto cabe na pilha.

### Rejeitado

- **Ponto 3, guardar `pagebase.wal.descartado` antes de truncar.** Com a recusa em caso de corrupção, o que ainda é descartado é a cauda de uma única transação, e ela é por construção uma escrita que não terminou ou algo indistinguível disso. Guardar a cópia põe criar, escrever, sincronizar e sincronizar diretório no caminho da recuperação, que é o caminho que precisa ser o menor e o mais testado; cria uma falha nova (disco cheio na religada); e deixaria um arquivo a cada `kill -9` no meio de um commit, sem ferramenta na v1 que o leia. Ficou o aviso no stderr com a contagem de quadros. Se aparecer um caso real de commit confirmado perdido assim, a cópia entra junto com uma ferramenta de reparo.

## T1: fio de ponta a ponta, 2026-12-22

- **Página só é selada no arquivo de dados.** A arquitetura diz que toda página termina com o próprio CRC-32 e que o quadro do WAL cobre a imagem inteira. As duas coisas juntas anulam a proteção: bytes seguidos do próprio CRC-32 levam a soma a um resto que não depende do conteúdo. Conferido com `zlib.crc32`: duas páginas seladas diferentes, no mesmo quadro, dão a mesma soma; com os 4 bytes finais zerados, dão somas diferentes. Por isso os 4 bytes finais valem zero em memória e no WAL. `docs/formato.md` (T2) precisa dizer isso.
- **Commit com falha já envenena o paginador.** O plano põe isso na T2. Entrou agora o mínimo (`08007` e recusa de tudo depois), porque seguir escrevendo depois de um `sync` falho perde dado. Ainda não há teste, que depende do disco simulado, e `servir` ainda não termina o processo. As duas coisas ficam na T2.
- **Criação do banco por arquivo temporário e renomeação já na T1.** Sem isso, um `kill -9` durante a criação deixaria um `pagebase.db` que nunca mais abre. O caso de WAL com quadros e sem `pagebase.db` continua na T2.
- **Cada mensagem `Query` é uma transação.** Se uma instrução falha, o cliente recebe só o erro, sem o `CommandComplete` das anteriores, que foram desfeitas. O PostgreSQL manda os dois.
- **Ficou para a T2, como no plano:** trava de diretório (hoje dois processos em portas diferentes podem abrir o mesmo diretório e estragar o banco), checkpoint com o banco de pé (hoje o WAL e as páginas confirmadas crescem até religar) e a separação entre cauda rasgada e corrupção no WAL (hoje um quadro estragado no meio descarta os commits seguintes sem aviso).
- **Fora da T1 no protocolo:** mensagem do protocolo estendido recebe `0A000` e a conexão fecha. Continuar utilizável até o `Sync` é da T6, junto com os limites de conexões e de tempo de início. O limite de 8 MiB por mensagem já vale.
- **Conferido por sabotagem, em cópia temporária já apagada:** sem o gancho de pânico, `panic_in_any_thread_aborts_the_process` falha; sem a recuperação do WAL, falham os três testes que religam o servidor.

## T2: armazenamento à prova de queda, 2026-12-22

### Onde o código difere do plano

- **CRC por quadro, com o número da transação, no lugar do CRC encadeado.** A regra do plano procurava, depois do quadro inválido, uma marca de commit seguida de quadro válido na cadeia. Ela falha quando o dano leva junto a soma gravada no quadro anterior: com um bloco perdido e o último commit de um quadro só, commits confirmados passariam por cauda rasgada. Agora cada quadro se prova sozinho, e um quadro íntegro de outra transação basta para recusar. O limite "bit que zera a marca de commit do penúltimo commit" deixou de existir. O cabeçalho do quadro foi de 20 para 24 bytes.
- **A recuperação sincroniza o WAL antes de copiar as páginas.** O desenho não previa. Um `kill -9` entre a escrita e o `sync` deixa quadros visíveis que não estão no disco; se a energia caísse durante a cópia, `pagebase.db` ficaria com meia transação e o WAL sem ela. O disco simulado ganhou o modo `KillProcess` para cobrir esse caso.
- **Checkpoint que falha depois do commit não vira `08007`.** A transação já está sincronizada no WAL, então o cliente recebe a confirmação e o servidor termina em seguida.
- **Motor parado responde `57P02`.** `08007` fica só para o commit cujo resultado é desconhecido. Uma operação recusada depois dele com certeza não aconteceu.
- **O servidor espera até um segundo antes de terminar.** A crate `postgres` olha a conexão antes da resposta: com o servidor saindo logo depois de responder, ela devolvia "conexão fechada" no lugar do `08007` em 38 de 40 rodadas. Com a espera, 0 de 60. O `psql` recebia certo nos dois casos.
- **O diretório é sincronizado uma vez na criação, não duas.** O `sync` logo depois da renomeação era redundante: a abertura sincroniza o diretório antes de aceitar o primeiro quadro, e a varredura passa igual sem ele.
- **`Disk` não tem `remove`.** Nada no código apaga arquivo. O critério 6 cita remover; não há ponto de escrita desse tipo para cobrir.
- **`opt-level = 1` no perfil de desenvolvimento.** O plano deixava isso para quando a varredura passasse de 5 minutos. Ela levava 70 s e passou a 7 s, e toda tarefa seguinte roda a suíte. As conferências de estouro e `debug_assertions` continuam ligadas. Por isso o `Cargo.toml` mudou nesta tarefa.
- **Sem cache de páginas.** A arquitetura citava um. Página que já saiu do WAL é relida do arquivo, com o CRC conferido. Entra se a carga de volume da T5 pedir; está marcado com `ponytail:` em `pager.rs`.

### Executado

| O que | Resultado |
|---|---|
| Varredura de queda (`crash_pages`) | 229 de 229 pontos de escrita, 648 pontos dentro da recuperação em 65 pares de operação e modo, 9647 imagens reabertas, nenhuma recusada, 6,5 s |
| Disco que mente no `sync` | 222 de 229 quedas acusadas com `LoseAll` e 221 de 229 com `Random` |
| Bits virados (`corruption`) | 2964 antes do último commit do WAL, todos recusados com os arquivos intactos; 1160 em `pagebase.db`, todos acusados |
| Sabotagem em cópia temporária já apagada | 16 proteções do WAL e do paginador retiradas, uma por vez; cada uma derruba ao menos um teste |
| Servidor real com limite de tamanho de arquivo (`ulimit -f`) | O cliente recebe `08007`, o processo termina com 1 e a religada traz todas as linhas confirmadas |
| 1300 commits pelo `psql` 18.3, `kill -9` e religada | O checkpoint rodou com o servidor de pé (WAL de 1,3 MB no fim, não de 5 MB) e as 1300 linhas voltaram |
| `docs/formato.md` | Um leitor em Python escrito só pelo documento conferiu mágica, CRC, sal e transações dos arquivos reais |
| `scripts/check.sh` | Passa em 13 s com tudo compilado; a primeira compilação leva cerca de 2 min |

Não testado: Linux, Rust 1.89 e queda de energia real. Também não há teste para um caso estreito: `sync` que falha, religada que lê do cache do sistema quadros que o disco não tem e queda de energia antes de a cópia terminar.

## T3: B+tree, codificação e verificador, 2026-12-22

- **`Value` e `Type` já têm `REAL` e `BOOLEAN`.** A codificação precisa dos quatro tipos. O analisador de SQL ainda só aceita `INTEGER` e `TEXT`; `src/server/messages.rs` recebeu só os ramos que o compilador exige, e o texto de um `REAL` na rede fica para a T4. `Value` deixou de ser `Eq`, porque `f64` não é.
- **Nó interno sem ponteiro à parte.** Cada célula é (limite de baixo, filho), e na borda esquerda o limite é a chave vazia. Folha e nó interno usam o mesmo código de célula.
- **A raiz fica sempre na mesma página.** Quando enche, as duas metades vão para páginas novas. O catálogo não precisa mudar quando uma árvore cresce.
- **O nó guarda o nível, não um tipo.** A descida exige um nível a menos em cada passo, então ponteiro errado dá erro e nunca laço sem fim. O verificador ganha de graça a conferência de que as folhas estão na mesma altura.
- **Célula nova no fim de um nó cheio vai sozinha para a direita.** Sem isso toda tabela, que cresce pelo fim, ficaria com as páginas pela metade, e o arquivo não encolhe.
- **O teto de 1000 bytes soma chave e valor.** Na tabela, 8 deles são o número da linha: a linha codificada tem no máximo 992 bytes. O limite em `docs/objetivo.md` agora diz isso; o README (T8) precisa dizer igual.
- **Sem decodificação de chave.** O índice leva à linha e o valor é lido de lá. Só o número da linha volta de bytes para inteiro.
- **O verificador recebe as raízes de quem chama e pára no primeiro problema.** Ler o catálogo é do SQL, que está acima do armazenamento. Quem chama passa todas as raízes, inclusive a do catálogo, ou as páginas delas aparecem como perdidas.
- **Forma do nó conferida em toda leitura.** O CRC não protege de um arquivo montado de propósito. Um nó com tamanho ou posição impossível dá `XX001` em vez de pânico. A primeira versão não conferia se o começo da área de células cabe na página: com ele em 65535 e 2044 células ou mais, a leitura do vetor passava do fim e o processo caía. A revisão achou; a conferência e os testes entraram.

### Executado

| O que | Resultado |
|---|---|
| Modelo (`btree_model`) | 100 mil operações iguais ao `BTreeMap`: 34864 inserções, 34932 remoções, 20194 buscas e 10010 faixas, até 12904 chaves, com o verificador a cada mil |
| Ordem da chave | 201153 pares de valores, com 1 e com 3 colunas, na mesma ordem dos bytes |
| Queda na carga de árvores | 267 de 267 pontos de escrita, 2937 imagens reabertas, 12,7 s com a máquina dividida. Com 40 transações eram 453 pontos em até 40 s; a carga caiu para 25, os pontos continuam todos cobertos |
| Página trocada por bytes errados | 10 mil nós estragados, nenhum pânico. O sorteio agora erra também o número de células e o começo da área juntos; sem a conferência nova, cai no pânico que a revisão achou. Em cópia temporária já apagada, mais 200 mil rodadas com 1 a 4 estragos somados, em 20 sementes, sem pânico |
| Sabotagem em cópia temporária já apagada | 31 proteções da árvore, do verificador e da codificação retiradas, uma por vez, e todas acusadas. Cinco passaram na primeira rodada; os testes que faltavam entraram. Duas são acusadas por tempo: o teste entra em laço sem fim |
| 200 mil linhas com um índice sobre inteiro sorteado, no disco real, 200 commits, perfil de desenvolvimento | Carga em 32 s, 4335 páginas, verificador em 0,14 s, varredura em 0,13 s. Medição avulsa, sem teste no repositório; o teste de volume é da T5 |

A queda dentro da recuperação não se repete aqui: quem recupera é o paginador, coberto em `crash_pages`.

## T4: SQL de uma tabela, 2026-12-23

### Onde o código difere do plano

- **`pg_catalog` é reconhecido mesmo depois de caractere desconhecido.** O plano mandava olhar os tokens até o primeiro erro do lexer. A consulta do Tab começa com `NULL::pg_catalog.text`: o `::` vem antes, e a transação abortaria. O teste com a consulta real acusou. O `\dt` tem o mesmo problema com `"Schema"`. Agora o lexer entrega o que não conhece como um pedaço, e quem recusa é o analisador.
- **Dois contadores para o teto de 200, não um.** Um segura a árvore (`1+1+...`), o outro o que está aberto em volta (parênteses, lado direito, argumento). Com um só, não dá para aceitar 200 parênteses e recusar 201 termos, como o critério 16 pede: uma das contas ficaria com um nível a mais. A pilha de 2 MiB da thread de conexão aguenta os piores casos no perfil de desenvolvimento, então não precisou de `stack_size`.
- **`sql/binder.rs` separado do planejador, `parser/` em três arquivos e `executor/{schema,verify}.rs`.** Um arquivo só passaria de 600 linhas quando a T7 entrasse.
- **`ORDER BY` por apelido e por posição entraram agora.** O plano deixava o apelido para a T7. Sem ele, `SELECT -id AS id ... ORDER BY id` ordenaria pela coluna e daria a ordem errada sem avisar. `ORDER BY 2` tem o mesmo risco.
- **`Database::verify` já existe.** Confere as árvores com o verificador da T3 e o acordo entre cada tabela e seus índices. Os roteiros de SQL rodam isso no fim, antes e depois de reabrir o banco. A T5 e o `pagebase verificar` da T6 usam o mesmo.

### Decisões

- **O filtro inteiro é aplicado de novo depois do índice.** O índice só diminui o que é lido, então uma escolha ruim do planejador nunca muda o resultado.
- **Tipo `restricao` no catálogo.** `PRIMARY KEY` e `UNIQUE` aparecem em `pagebase_catalogo` com o `CREATE UNIQUE INDEX` equivalente. `DROP INDEX` neles devolve `2BP01`.
- **Erro em transação solta o banco na hora.** Ela já foi desfeita; esperar o `ROLLBACK` de quem errou só prenderia os outros.
- **`UPDATE` confere a unicidade linha por linha, na ordem da tabela**, como o PostgreSQL. `UPDATE t SET id = id + 1` pode falhar com `23505` por causa de uma linha que ainda ia mudar.
- **`INSERT` sem lista de colunas aceita menos valores que colunas**, e o resto fica `NULL`. É o do PostgreSQL; o SQLite recusa. O gerador da T5 não pode emitir esse caso.
- **`BEGIN` dentro de transação e `COMMIT` fora dela respondem sem aviso.** O PostgreSQL manda um `WARNING` junto. O estado final é o mesmo.
- **Restrição só na coluna.** `PRIMARY KEY (id)` no fim da tabela é erro de sintaxe, e chave primária de várias colunas está nas próximas versões. Para `UNIQUE` de várias colunas existe `CREATE UNIQUE INDEX`.
- **Só A a Z viram minúsculas em um nome.** A primeira versão usava a minúscula do Unicode. A de `İ` são dois caracteres, e o segundo não cabe em nome: a restrição ia para o catálogo com um texto que o analisador não lia, e a tabela não servia nem para apagar. A revisão achou. É a regra do PostgreSQL em UTF-8, e o custo é `Ação` e `AÇÃO` serem nomes diferentes; o README (T8) precisa dizer isso.
- **`ISNULL` e `NOTNULL` são reservadas e dão `42601`.** Estão fora da lista da v1. No PostgreSQL são operadores de uma palavra só; aqui eram lidas como apelido, e a consulta devolvia o valor no lugar do teste de nulo. Das palavras que são operador no PostgreSQL, só essas duas não pedem nada depois; as outras (`ILIKE`, `SIMILAR TO`, `AT TIME ZONE`) deixam sobra e já davam `42601`.
- **A versão do formato continua 1.** O catálogo mudou de lugar, mas nenhum banco foi distribuído. Um diretório criado antes da T4 dá `XX001`.

### Executado

| O que | Resultado |
|---|---|
| `cargo test --test sql_cases --test end_to_end` | 5 e 12 testes passam. São sete roteiros em `tests/sql/`, com as respostas escritas à mão antes do código |
| `psql` 18.3 com `-f` | Tabelas, `EXPLAIN`, `23505` com `VERBOSITY verbose`, e `\dt` dentro de `BEGIN` sem perder a transação |
| `psql` 18.3 em pseudoterminal | `begin;`, `insert`, Tab depois de `select * from cli`, `insert`, `commit;`: o prompt fica em `*` e as duas linhas são gravadas |
| 200 mil linhas com `PRIMARY KEY` e um índice, 200 transações, perfil de desenvolvimento | Carga em menos de 30 s, busca por chave em 0,4 ms e varredura em 160 ms, medidas pelo `psql`. Medição avulsa; o teste de volume é da T5 |
| Sabotagem em cópia temporária já apagada | 30 regras retiradas, uma por vez. 26 acusadas na primeira rodada; três pediram casos novos e agora são acusadas. A que sobra (somar o limite de baixo de duas condições na mesma coluna) só muda quanto do índice é lido, não o resultado |

Não testado: comparação com o SQLite e queda no nível SQL (T5), entrada aleatória (T6), Linux e Rust 1.89.

## T5: provas contra o SQLite, a queda e o volume, 2026-12-23

As provas não acharam resposta errada, perda de dado nem recusa indevida. Acharam uma lentidão no verificador, corrigida.

### Decisões

- **O verificador compara as chaves em ordem.** Ele buscava cada linha em cada índice, e cada busca relia páginas do arquivo com a soma conferida: 26 s para 200 mil linhas com dois índices, no perfil de desenvolvimento. Agora junta as chaves esperadas, ordena e anda junto com o índice: no teste de volume, duas verificações, a reabertura e as consultas somam 1,6 s. O preço é ter as chaves de uma tabela na memória. O teste fica em `executor/verify.rs`, porque nenhum SQL deixa um índice errado.
- **O paginador segue sem cache de páginas lidas.** A nota em `pager.rs` esperava esta medição. O que pesava eram as buscas do verificador, e elas saíram.
- **O laço da varredura de queda é um só**, em `tests/common/sweep.rs`, para páginas e SQL. O de `crash_pages.rs` foi para lá sem mudar o que confere: os números de pontos e imagens são os mesmos da T2.
- **Commit respondido com sucesso tem de estar lá, sem alternativa.** Se a queda foi no checkpoint, a varredura SQL aceita só o estado novo. O anterior também vale apenas quando a resposta foi `08007`. O estado esperado de cada mensagem vem de uma execução sem queda.
- **O gerador escreve conta inteira que falha.** O texto do SQLite troca o `REAL` ou o `NULL` que ele daria por uma conta que ele recusa, e o acerto ou erro de cada instrução passa a ser comparado também em estouro e divisão por zero. `REAL` que estoura continua fora, como no plano.
- **O SQLSTATE também é comparado** quando o SQLite diz qual regra falhou.
- **O teste tem piso de variedade.** Falha se as consultas vierem quase todas vazias ou se os erros forem raros ou demais, porque um gerador ruim também não divergiria.
- **Duas verificações em cada `kill -9`.** O servidor recupera o banco e responde pela rede; uma cópia do que a queda deixou é recuperada e verificada à parte, porque `pagebase verificar` é da T6.
- **O volume conta as linhas lidas.** `COUNT(*)` devolve `0A000` até a T7. Ela troca a contagem em `tests/volume.rs`, marcada com `ponytail:`.

### Executado

| O que | Resultado |
|---|---|
| Diferencial, 300 sementes de 50 instruções | Zero divergência do SQLite 3.55.0; 16002 instruções com a leitura final das tabelas, 2111 recusadas nos dois, 3 a 5 s |
| Diferencial com `PAGEBASE_SEEDS=20000`, avulso | 1.068.056 instruções, zero divergência, 193 s |
| Queda no nível SQL | 146 de 146 pontos de escrita, 936 pontos dentro da recuperação em 65 pares de operação e modo, 11902 imagens reabertas, nenhuma recusada. 48 a 79 s, conforme a carga da máquina |
| Queda no nível das páginas, depois de mover o laço | 229 de 229, 648 e 9647, como antes, 8 a 22 s. As duas somadas ficam abaixo de 2 min |
| 20 `SIGKILL` com 3 clientes | 1649 transações na última rodada da prova, 12 delas gravadas sem a resposta ter chegado, nenhuma perdida nem pela metade, 14 a 20 s |
| 200 mil linhas com `PRIMARY KEY` e índice secundário | Contagem, buscas por índice e verificação certas antes e depois de reabrir; 26 a 51 s |
| Sabotagem em cópia temporária já apagada | 36 regras estragadas, uma por vez: 28 para o diferencial, 5 para a queda no SQL (duas delas também para a de processo), 1 só para a de processo e 2 para o volume. Todas acusadas |
| `scripts/check.sh` | Passa em 2 min 21 s |

O `SIGKILL` não serve para notar falta de `sync`: o que o processo escreveu continua no sistema operacional. Quem nota é o disco simulado.

Não testado: `JOIN`, agregação e `DISTINCT` contra o SQLite (T7), `SIGKILL` durante a recuperação do servidor de verdade (só no disco simulado), queda de energia real, Linux e Rust 1.89.

## T6: servidor e linha de comando, 2026-12-23

### Onde o código difere do plano

- **Mensagem recusada aborta a transação.** Protocolo estendido, `FunctionCall` e consulta que não é UTF-8 dentro de `BEGIN` levam ao estado `E`, como no PostgreSQL. Sem isso o `COMMIT` seguinte confirmaria a transação sem a instrução que não rodou.
- **`SELECT` tem teto de 1664 colunas e de 1664 chaves de `ORDER BY`** (`54000`), o número do PostgreSQL. Com 40 mil colunas o servidor fechava a conexão sem erro, porque o protocolo conta colunas em 2 bytes, e isso depois de confirmar o que viera antes na mensagem. Chave de ordenação repetida agora é descartada: cada uma copiava o valor em cada linha.
- **Número colado em letra (`1abc`) deixou de ser erro do lexer** e virou um pedaço que o analisador recusa, com o mesmo `42601`. Assim o lexer só erra quando falta texto (literal, comentário ou nome aberto), e `pagebase sql` usa isso para saber onde termina cada instrução.
- **Leitura crua em `storage`.** `inspecionar` usa `wal::dump`, `Node::from_page` e `pager::header_fields`, para o formato continuar descrito em um lugar só.

### Decisões

- **`pagebase sql -c` é uma mensagem só, como no `psql`. Pela entrada padrão, cada instrução roda quando o `;` chega.** Em um terminal o erro não encerra a conversa; vindo de arquivo ou de outro programa, o primeiro erro pára tudo, porque a instrução seguinte pode contar com a que falhou (diverge do `psql -f`, que segue). Transação aberta no fim da entrada é desfeita com aviso e saída 1.
- **`verificar` e `inspecionar` recusam diretório sem banco**, em vez de criar um vazio e dizer que está íntegro. `sql` cria, como `servir`.
- **Acima de 32 conexões a recusa vem depois da apresentação**, para o `psql` mostrar o `53300`. Com 64 abertas, a conexão é fechada sem resposta, para as threads não crescerem sem teto.
- **Os 10 segundos valem para a apresentação inteira**, e não para cada leitura: um byte a cada poucos segundos não renova o prazo.
- **Mensagem acima de 8 MiB recebe `08P01` e a conexão fecha**, depois de ler o resto por até 1 segundo para o erro não se perder.
- **`pagebase sql` mostra `NULL` por extenso** e escapa caractere de controle, para um valor gravado não mexer no terminal.
- **Sem cancelamento nem tempo máximo por instrução.** `LIKE` custa texto vezes padrão: 100 mil por 10 mil caracteres levam 2,4 s no perfil de desenvolvimento, e literais de megabytes segurariam o banco por horas. Só um cliente local chega a isso. Vai para os limites conhecidos.

### Executado

| O que | Resultado |
|---|---|
| Prova da T6 (`server`, `psql`, `cli`, `robustness`, com `PAGEBASE_REQUIRE_PSQL=1`) | 12, 2, 9 e 2 testes passam |
| 1 milhão em `+`, 1 milhão em `OR`, 100 mil `JOIN`, 10 mil parênteses, pela rede | `54001` em todos, o pior em menos de 1 s |
| 100 mil mensagens sorteadas por semente, sementes 1 a 5 | O mesmo processo no fim, sem `panicked`, `pagebase verificar` sai com 0; cerca de 10 mil executam alguma instrução; 14 a 30 s |
| `psql` 18.3 em pseudoterminal | `begin;`, `insert`, Tab depois de `select * from cli`, `insert`, `commit;`: o prompt fica em `*` e as linhas são gravadas |
| `pagebase sql` em pseudoterminal | Erro não encerra a conversa, instrução em duas linhas roda, Ctrl-D sai com 0 |
| Sabotagem em cópia temporária já apagada | 14 proteções retiradas, uma por vez. 11 acusadas de primeira; o teto de 64 conexões e o descarte de chave repetida pediram casos novos, e a escuta fora de loopback só era acusada por tempo e deixava o servidor de pé. As três agora são acusadas |
| `scripts/check.sh` com `PAGEBASE_REQUIRE_PSQL=1` | Passa em 4 min 53 s com a máquina dividida |

Não testado: Linux, Rust 1.89, escuta em `::1`, o ramo `08007` de `pagebase sql` e `inspecionar` enquanto o servidor grava sem parar.

## T7: junção e agregação, 2026-12-23

### Onde o código difere do plano

- **`sql/access.rs` separado do planejador.** A escolha de índice, agora também pelo `ON`, saiu de `planner.rs` para nenhum arquivo passar de 600 linhas. `binder.rs`, `error.rs` e `sql/mod.rs` também mudaram, fora da lista de arquivos da tarefa.
- **Fora da lista, nos testes:** `tests/volume.rs` passou a usar `COUNT(*)`, e `sql_cases.rs` e `robustness.rs` ganharam a junção de 200 tabelas na pilha de uma thread.

### Decisões

- **Laço aninhado nos dois casos.** Sem índice que sirva, a tabela de dentro é lida uma vez e fica na memória. Com índice, cada linha de fora faz uma busca. Só igualdade entre colunas, ligada por `AND`, usa o índice; o tipo tem de ser o mesmo, ou a coluna indexada `REAL` e a de fora `INTEGER`. O `ON` inteiro é conferido de novo.
- **O `ON` só enxerga as tabelas lidas até ali** (`42P01`), e o mesmo nome duas vezes no `FROM` é `42712`, como no PostgreSQL.
- **Coluna solta é erro (`42803`) mesmo com a chave primária no `GROUP BY`.** O PostgreSQL aceita; `docs/objetivo.md` pede o erro, e a regra de dependência pela chave não entrou.
- **No `GROUP BY`, o nome procura primeiro nas tabelas e depois no apelido da saída**; no `ORDER BY`, o contrário. É a ordem do PostgreSQL.
- **Com `DISTINCT`, o `ORDER BY` só usa o que está na lista** (`42P10`).
- **`SUM` de `INTEGER` acumula em 128 bits** e dá `22003` só se o total não couber em 64. Assim o resultado não depende da ordem das linhas. `AVG` devolve `REAL`, e não o `NUMERIC` do PostgreSQL.
- **`SUM` e `AVG` de `REAL` são compensados (Neumaier).** A soma em cadeia divergia do SQLite no último bit, o bastante para trocar a ordem de dois grupos no `ORDER BY`. Com a compensação o diferencial compara `REAL` bit a bit.
- **Grupos, chaves de `GROUP BY` e agregadas têm o teto de 1664** (`54000`), o mesmo das colunas.
- **Sem teto para o resultado de uma junção.** Ele é montado em memória como o de qualquer consulta, mas cresce com o produto das tabelas. Um teto seria um limite que o plano não pede; fica nos limites conhecidos até o resultado sair em fluxo.

### Executado

| O que | Resultado |
|---|---|
| Prova da T7 (`sql_cases` e `differential`) | Zero divergência do SQLite 3.55.0 em 300 sementes, 16027 instruções, 3 s. Consultas com linhas: 945 com `JOIN`, 620 com `LEFT JOIN`, 857 com `GROUP BY`, 453 com `HAVING`, 922 com agregada, 342 com `DISTINCT` |
| Diferencial com `PAGEBASE_SEEDS=20000`, avulso | 1.067.823 instruções, zero divergência |
| `scripts/check.sh` com `PAGEBASE_REQUIRE_PSQL=1` | Saída 0: formatação, clippy, leitura e 69 testes em 16 alvos |
| Sabotagem numa cópia: 22 regras de junção, agrupamento e `DISTINCT` tiradas uma a uma | As 22 acusadas pelos roteiros, 13 delas também pelo diferencial |
| `psql` 18.3 contra o servidor, 20 mil clientes e 100 mil pedidos, perfil de desenvolvimento | Junção com índice, `GROUP BY`, `HAVING` e `ORDER BY` em 8,7 s; `EXPLAIN` mostra a busca pela chave; `42803` e `42712` chegam ao cliente |
| Mesma carga sem o índice do pedido, `pagebase sql` em release | Junção de 100 mil linhas pela chave primária em 14 s, cerca de 0,1 ms por busca; `GROUP BY` das 100 mil linhas sem junção em 0,1 s; junção sem índice que gera 200 mil linhas em 0,7 s |

A busca por índice é lenta porque o paginador não guarda página lida: cada uma volta do arquivo e tem a soma conferida. Comparar as 2 bilhões de combinações na memória seria pior. A saída é o cache de páginas ou uma tabela de hash, marcada com `ponytail:` em `executor/join.rs`.

Não testado: Linux, Rust 1.89, e junção que esgote a memória.

## T8: abertura do projeto, 2026-12-23

### Onde o resultado difere do plano

- **A página não usa a direção nem os tokens da arquitetura.** O padrão de design do programa veio depois e pede madeira escura com dourado de resina, branco neutro no tema claro, fonte de título dentro do repositório e o produto na primeira dobra. `docs/arquitetura.md` foi corrigido.
- **Arquivos fora da lista:** o roteiro que refaz a figura, `site/fonts/` (Fraunces e licença), `docs/design/sistema.html` e `docs/evidencias/design/`.
- **`docs/plano.md` e `docs/objetivo.md`** tinham caminho absoluto da máquina; virou `~/projeto` e `../programa`.
- **Sem lugar vazio para a mídia da T9.** Os pontos de `site/midia/` são comentários em `site/index.html`; até lá, a página mostra as transcrições reais em texto. O critério 18 só fecha com a T9.

### Decisões

- **A figura é um índice de verdade.** O script cria a tabela, lê as páginas com `pagebase inspecionar` e desenha os anéis: espessura da folha é a ocupação da página. O controle procura uma chave entre 900 e acende as três páginas lidas. Gerar duas vezes dá o mesmo arquivo.
- **Script em linha e sem biblioteca.** Sem JavaScript, a figura fica na chave inicial e todo o texto continua lá.
- **Fraunces e o texto da Apache-2.0 foram copiados de arquivos já instalados na máquina**, sem download.
- **Código de conduta com texto próprio**, curto, com relato privado pelo GitHub e nenhum e-mail.
- **`README.md` ganhou a tabela do que foi medido**; a página mostra só os números e o link para os limites.

### Executado

| O que | Resultado |
|---|---|
| Prova da T8 (YAML, arquivos, licença e `check.sh` no CI) | `yaml ok`, `abertura ok` |
| Página em Chrome headless, 375, 768 e 1440 px, claro e escuro | Sem rolagem horizontal, console sem erro, 900 chaves chegam à folha certa, foco visível na ordem do Tab, sem transição com movimento reduzido |
| Contraste calculado dos pares de texto | Menor valor 6,13 (link no tema claro sobre superfície) |
| Exemplos de `docs/sql.md` e do README | 7 blocos sem erro no `pagebase` release |
| Início rápido do README pelo `psql`, com `kill -9` e religada | Contagem 3 antes e depois |
| `differential` e `corruption`, binários já compilados | 16027 instruções sem divergência; 1160 bits no banco e 2964 no WAL acusados |
| `crash_pages`, `crash_sql` e `crash_process`, binários anteriores à T7 | Números do README; a T7 não mudou armazenamento, disco, codificação nem esses testes |

Não testado: CI e Pages (não houve push), Linux, Rust 1.89, Safari, Firefox, leitor de tela e aparelho de verdade.

## T9: QA e mídia, 2026-12-23

- **O README foi seguido em um clone local**, porque o repositório ainda não foi publicado. O passo `git clone https://github.com/edsuuu/pagebase` não foi testado.
- **O vídeo é a saída do terminal desenhada**, como o plano previa: `session.sh` roda a sessão, `record.py` grava pelo pseudoterminal e `render.py` desenha com o filtro `ass` do ffmpeg. Os três prints saem do próprio vídeo. Nada captura a tela.
- **A sessão usa usuário e banco `demo`** (`PGUSER`, `PGDATABASE`), para o nome de quem roda não entrar no prompt.
- **O `record.py tab` passa o psql por um repasse local na porta 4221.** Sem isso, um Tab que não mandasse nada ao servidor deixaria o teste verde sem provar coisa alguma.
- **A carga usa `sed` e um `INSERT` por linha**, cada um seu commit: o número de `INSERT 0 1` recebidos é o de commits confirmados.
- **Na página, o vídeo não toca sozinho** (`preload="none"`, com controles), então `prefers-reduced-motion` não precisa de regra própria. A transcrição fica recolhida ao lado.
- **README passou a dizer que o Rust 1.89 não foi testado.** A versão está declarada no `Cargo.toml`, mas só o 1.97.1 rodou aqui.
- **Defeitos achados ficaram para o dev** e estão em `docs/validacao.md`. Nada em `src/` mudou.

## Correções da validação final, 2026-12-23

- **Saída fechada pelo leitor não interrompe o trabalho.** `pagebase sql < roteiro.sql | head` roda todas as instruções. Parar no meio com saída 0 esconderia escrita que não aconteceu.
- **`pagebase` sem argumento continua saindo com 1.** Só o pedido de ajuda sai com 0.
- **O CI segue no Rust estável do dia, sem versão fixa.** Um lint novo pode voltar a derrubar o job; em troca, ele aparece no CI antes de aparecer para quem contribui.
- **A publicação sai de um commit novo, só com a árvore atual.** O histórico daqui fica local. Um clone descartável com um commit assim não trouxe nenhum caminho desta máquina.

## Nome novo e comando próprio, 2026-12-23

O projeto passou a se chamar `pagebase`, sempre em minúsculas: crate, biblioteca, binário, arquivos do banco, catálogo, variáveis de ambiente e página. Os registros acima foram atualizados para o nome novo; o desenho com madeira que eles descrevem não existe mais.

- **As assinaturas viraram `PAGEBASE` e `PAGEBWAL`, com a mesma versão 1 do formato.** Continuam com 8 bytes. Um banco criado com o nome antigo não abre: não houve versão com usuários, então não há conversão.
- **O caminho principal é `pagebase sql`, sem servidor.** README, página, referência e gravação começam por ele. O servidor ficou em "Usar de outro programa".
- **`cargo install --path . --locked` no lugar de `./target/release/...`**, para o comando do README ser curto e igual ao da página.
- **O prompt só aparece quando a entrada e a saída são um terminal.** De arquivo ou pipe nada mudou. Com a saída em um arquivo, o prompt iria parar no meio do resultado.
- **Em um terminal, o que ficou sem `;` não roda no Ctrl+D**, e um aviso diz isso. Antes rodava; ali, Ctrl+D é desistência. De arquivo, a última instrução continua podendo vir sem `;`.
- **`sair` só vale no começo de uma instrução.** No meio dela é texto do SQL, e a saída é o Ctrl+D. Vale também com `;` e em maiúsculas, e um comentário solto não conta como começo.
- **Sem histórico nem edição com as setas.** Pediria uma dependência no binário ou `unsafe`, que o projeto recusa. Está nos limites.
- **O teste do prompt usa o `python3`** para abrir o pseudoterminal: a biblioteca padrão do Rust não abre um, e uma dependência de teste só para isso pesaria mais.
- **A mensagem de banco em uso fala em "outro processo"**, não em servidor, porque agora pode ser outro `pagebase sql`.
- **A queda da gravação mata o `pagebase sql` que está gravando.** O `INSERT 0 1` sai depois do `sync`, então contar essas linhas é contar commits confirmados.
- **Página: cada nível da árvore é um formulário contínuo e cada página, uma folha.** O controle anda na ordem das chaves, e a largura de cada miniatura é a quantidade de chaves dela: a bolinha fica embaixo da folha que está sendo lida.
- **IBM Plex Mono em títulos e listagens**, copiada de outro projeto desta máquina, com a licença OFL ao lado. Nada foi baixado.
- **Vídeo e prints existem nos dois temas**, desenhados da mesma gravação com as cores da página.

## Página em formulário contínuo, 2026-12-25

O dono pediu que cada projeto tivesse um design próprio. A direção nova está na ficha do programa: o papel, que ficava preso em caixinhas dentro de uma página branca, virou a página inteira.

- **Título de 16 px, na linha de cabeçalho da listagem.** O maior elemento da tela é a escada de folhas. Saíram o título de 84 px, o menu do alto e a fonte do sistema no texto.
- **O menu virou número de folha na margem**, com o nome ao passar o mouse ou focar. No celular não há margem para ele: o índice pontilhado da primeira folha leva às outras.
- **Dado impresso em 14 px, e não nos 15 da ficha.** Com 15, `>= rolamento-0664  p. 111` ficava justo na folha em 1344 px.
- **`>=` no lugar de `≥`.** É como o SQL escreve, e o `≥` não era desenhado pela fonte da página.
- **A busca não anda sozinha na chegada.** A página abre com a leitura pronta; mexer no controle ou apertar Repetir faz a busca descer. Assim não precisa de botão de pausar.
- **Chave nova no meio da busca recomeça da raiz.** Quem arrasta vê a chave e a barra mudarem na hora, e a leitura acontece quando para.
- **As miniaturas deixaram de ser clicáveis uma a uma.** O controle cobre a faixa inteira: clicar em uma folha leva a moldura até lá, e as setas andam de chave em chave.
- **No celular, a sessão aparece em texto no lugar do print**, que ficaria com letra de 6 px. O texto é o mesmo da transcrição do vídeo.
- **Um ponto impresso por queda**, como na saída do `cargo test -q`. As instruções comparadas com o SQLite não têm pontos: seriam 16 mil.
- **Vídeo e prints não foram regravados.** São a mesma sessão, já desenhada neste papel; só o nome dos arquivos passou para o inglês.
- **Nomes em inglês só no que foi mexido**: `site/media`, `styles.css`, `scripts/site-pages.py`, classes e marcadores. Os endereços das seções (`#queda`, `#comecar`) continuam em português, porque são rota.
- **Os três roteiros em Python ficaram.** A regra do programa pede uma linguagem por projeto, mas trocá-los por Rust exige compilar, e esta rodada não compila o produto.
- **O teste da página é em TypeScript, no Playwright**, em `qa/`, com o mesmo arranjo dos outros projetos.
