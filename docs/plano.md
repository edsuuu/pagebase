# pagebase: plano

Nove tarefas. Objetivo e critérios em `docs/objetivo.md`; desenho em `docs/arquitetura.md`.

## Fluxo

T1 fio de ponta a ponta → T2 armazenamento que não perde dados → T3 B+tree → T4 SQL de uma tabela → T5 provas (SQLite, queda no SQL, queda de processo) → T6 servidor e linha de comando → T7 junção e agregação, em paralelo com T8 abertura do projeto → T9 QA com mídia.

Armazenamento e recuperação vêm antes de qualquer SQL além do mínimo. O SQL mais elaborado (T7) é a última tarefa de código: se a rodada acabar antes, o que existe continua sendo um banco durável, testado e com servidor.

Resultado esperado: os 18 critérios de `docs/objetivo.md` com evidência em `docs/validacao.md`.

## Regras para todas as tarefas

- Prova geral: `cd ~/projeto && python3 ../programa/bin/vez pesado 3 scripts/check.sh`. O script roda `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `scripts/check-readability.sh` e `cargo test --locked`, com `CARGO_BUILD_JOBS=2` e `RUST_TEST_THREADS=2` por padrão. Meta: até 15 minutos nesta máquina, com as duas varreduras de queda somando até 5. Quem estourar a meta diminui a carga do próprio teste, nunca os pontos cobertos, e anota o tempo medido em `docs/decisoes.md`.
- Só uma tarefa de código Rust por vez: duas dividiriam a mesma árvore de trabalho e uma quebraria a compilação da outra. A única paralela é a T8, que não compila.
- Teste primeiro. Código em inglês, nomes por extenso, retorno antecipado; comentário e mensagem ao usuário em português. Todo arquivo de `src/` abre com `//!` e tem no máximo 600 linhas.
- Nenhuma dependência nova. `Cargo.toml` e `Cargo.lock` só mudam na T1.
- Portas: testes tentam de 4221 a 4229; a demonstração usa a 4220. Arquivos de teste em `env!("CARGO_TARGET_TMPDIR")`, dentro de `target/`; outros temporários em `mktemp -d /private/tmp/pagebase-XXXXXX`.
- Commits locais na `main`, pequenos, só com os arquivos da tarefa (`git commit -- <arquivos>`), mensagem de uma linha (`feat: ...`, `test: ...`, `docs: ...`), sem linha de coautoria. Sem push.
- Decisão tomada sem o dono vai para `docs/decisoes.md`. Só se afirma o que foi executado.

## Tarefas

### T1. Fio de ponta a ponta: do psql ao disco, sobrevivendo a kill -9

- **Arquivos:** `Cargo.toml`, `Cargo.lock`, `.gitignore`, `scripts/check.sh`, `scripts/check-readability.sh`, `src/lib.rs`, `src/main.rs`, `src/error.rs`, `src/disk/{mod,real}.rs`, `src/storage/{mod,page,wal,pager,heap}.rs`, `src/value/mod.rs`, `src/sql/{mod,lexer,ast,parser}.rs`, `src/database.rs`, `src/server/{mod,messages,connection}.rs`, `tests/common/mod.rs`, `tests/end_to_end.rs`.
- **Resultado:** repositório Git com branch `main`; o primeiro commit inclui os `docs/` do planejamento. `pagebase servir --dados DIR --porta N` atende o `psql` em consulta simples com `CREATE TABLE`, `INSERT ... VALUES` e `SELECT * FROM t`, tipos `INTEGER` e `TEXT`. Páginas com CRC, commit pelo WAL com `sync`, recuperação na abertura. Tabela em páginas encadeadas (`heap.rs`), provisório e marcado com `ponytail:`; sai na T4. Dependências de teste já declaradas com versão exata: `postgres = "=0.19.15"` e `rusqlite = { version = "=0.44.0", features = ["bundled"] }`. Perfil de release com `panic = "abort"` e `overflow-checks = true`. `main` instala o gancho de pânico (`std::panic::take_hook` e `set_hook`: chama o gancho padrão e depois `std::process::abort()`), para pânico em qualquer thread matar o processo também no binário de desenvolvimento que os testes sobem.
- **Prova:** a prova geral. `tests/end_to_end.rs` sobe o binário, cria, insere e lê pela crate `postgres`, mata com `SIGKILL`, religa e lê as mesmas linhas; um caso sobe o binário com `PAGEBASE_TESTE_PANICO=1` e confere que o processo morre por `SIGABRT`. A variável só existe na compilação de desenvolvimento (`cfg(debug_assertions)`): faz uma thread entrar em pânico no início, e é o que impede o gancho de sumir com a suíte verde. À mão: `/opt/homebrew/opt/libpq/bin/psql -X -h 127.0.0.1 -p 4220 -c "select * from t"`.
- **Depende de:** nada. **Papel:** dev-back. **Modelo:** opus. **Effort:** high.

### T2. Armazenamento à prova de queda: paginador, disco simulado e varredura em todos os pontos de escrita

- **Arquivos:** `src/disk/{simulated,real}.rs`, `src/storage/{page,wal,pager}.rs`, `src/database.rs`, `src/main.rs`, `src/error.rs`, `tests/crash_pages.rs`, `tests/corruption.rs`, `docs/formato.md`.
- **Resultado:** paginador completo: lista livre, checkpoint com `checkpoint_frames` quadros (parâmetro de construção: 1000 no produto, 8 nos testes) e na abertura, CRC conferido em toda leitura do disco, trava de diretório, modos `0700` e `0600`. `SimulatedDisk` com os quatro modos de queda e `lying_sync`. `docs/formato.md` com cabeçalho, página e WAL campo a campo. E os quatro pontos da revisão, como estão na arquitetura:
  - **Abertura:** criação atômica do banco na ordem banco, depois WAL; `RealDisk` cria só o último nível do diretório e sincroniza o pai; `pagebase.wal` com quadros e sem `pagebase.db` recusa abrir (`XX001`).
  - **Commit com resultado desconhecido:** falha de escrita ou de `sync` no commit devolve `08007`, envenena o motor para leitura e escrita, e `servir` termina com código diferente de 0.
  - **Recuperação:** separa cauda rasgada de corrupção. Marca de commit seguida de quadro válido na cadeia, depois do quadro inválido, recusa abrir com `XX001` sem tocar nos arquivos. Cauda rasgada é descartada e a recuperação devolve quantos quadros saíram; `main` imprime o aviso no stderr.
  - **Varredura barata:** carga de poucas centenas de operações com vários checkpoints; queda dentro da recuperação cobrindo todas as operações de uma imagem por par (tipo de operação, modo); tempo impresso.
- **Prova:** `cd ~/projeto && python3 ../programa/bin/vez pesado 3 env CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 cargo test --locked --test crash_pages --test corruption -- --nocapture` imprime `pontos de escrita cobertos: N de N` e o tempo, e passa. Casos obrigatórios: `lying_disk_is_detected` (perda acusada ou abertura recusada); trava de diretório; falha de `sync` no commit com `LoseAll` (reabre no commit anterior) e com `KeepAll` (reabre no commit que falhou), erro `08007` nos dois; WAL com quadros sem `pagebase.db` recusa abrir; bit virado no banco; bit virado no WAL no primeiro commit e em um do meio (recusa abrir, arquivos idênticos aos de antes) e no último commit (abre no anterior e informa os quadros descartados); nenhuma imagem de queda da varredura é recusada como corrupção. Depois, a prova geral. Critérios 7, 9, 10 e a metade de páginas do 6.
- **Depende de:** T1. **Papel:** dev-back. **Modelo:** opus. **Effort:** xhigh.

### T3. B+tree e codificação de valores, contra modelo e com verificador de integridade

- **Arquivos:** `src/storage/btree/{mod,node,cursor}.rs`, `src/storage/check.rs`, `src/value/{mod,encoding}.rs`, `tests/btree_model.rs`, `docs/formato.md` (seção de nó e de chave).
- **Resultado:** B+tree de bytes para bytes sobre o paginador: células variáveis de até 1000 bytes, inserção com divisão, remoção sem junção, cursor de faixa pelas folhas ligadas, `destroy` devolvendo as páginas à lista livre. Codificação de linha e de chave que preserva a ordem; a chave codifica `-0.0` como `0.0`. Verificador: ordem das chaves, limites dos separadores, cadeia de folhas, CRC, e cada página alcançada exatamente uma vez (árvores, lista livre e cabeçalho somam o total).
- **Prova:** `cd ~/projeto && python3 ../programa/bin/vez pesado 3 env CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 cargo test --locked --test btree_model -- --nocapture`: 100 mil operações sorteadas iguais ao `BTreeMap`, verificador passando; propriedade `encode(a) < encode(b)` se e só se `a < b` para valores sorteados, com `encode(-0.0) == encode(0.0)` e os extremos de `INTEGER` e `REAL` entre os sorteados; varredura de queda de uma carga de árvore no disco simulado. Depois, a prova geral. Metade do critério 12.
- **Depende de:** T2. **Papel:** dev-back. **Modelo:** opus. **Effort:** high.

### T4. SQL de uma tabela sobre a B+tree: catálogo, tipos, restrições, índices e transações

- **Arquivos:** `src/sql/{lexer,ast,parser,catalog,planner,expression}.rs`, `src/sql/executor/{mod,query,write}.rs`, `src/database.rs`, `src/error.rs`, `src/server/{messages,connection}.rs`, remoção de `src/storage/heap.rs`, `tests/sql_cases.rs`, `tests/sql/*.test`, `tests/end_to_end.rs`.
- **Resultado:** analisador da gramática inteira da v1, com árvore de no máximo 200 níveis contados na recursão e em cada volta dos laços de operador binário e de `JOIN` (`54001`); junção, `GROUP BY`, agregadas e `DISTINCT` são reconhecidos e recusados com `0A000` até a T7. Catálogo em B+tree e `pagebase_catalogo`. Os quatro tipos, tipagem estrita, expressões e funções escalares. `INSERT`, `UPDATE` e `DELETE` (alvos coletados antes de escrever), `NOT NULL`, `PRIMARY KEY` e `UNIQUE` por índice único, `CREATE INDEX` e `DROP`. `SELECT` com `WHERE`, `ORDER BY`, `LIMIT` e `OFFSET`; busca por índice em igualdade e faixa na primeira coluna; `EXPLAIN`. `BEGIN`, `COMMIT`, `ROLLBACK`, estado abortado, DDL transacional, trava de uma transação por vez. SQLSTATE em todo erro. Conta `REAL` com resultado não finito devolve `22003`. O planejador só usa índice quando o literal, depois da conversão, tem o tipo da coluna. Instrução que cita `pg_catalog` (identificador nos tokens da instrução, mesmo que ela não possa ser analisada) devolve `0A000` com a dica e não muda o estado da transação. No servidor entra só o mínimo para o resto da cadeia compilar e para a T5 testar pela rede: os quatro tipos no `RowDescription` e no `DataRow`, SQLSTATE no `ErrorResponse`, estado `I`, `T` ou `E` no `ReadyForQuery` e `ROLLBACK` quando a conexão cai. Limites, protocolo estendido e linha de comando ficam na T6.
- **Prova:** `cd ~/projeto && python3 ../programa/bin/vez pesado 3 env CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 cargo test --locked --test sql_cases --test end_to_end`: um caso ou mais por linha da tabela do subconjunto (menos as da T7), casos de erro com SQLSTATE e de `EXPLAIN`. Casos obrigatórios em `tests/sql/`: `WHERE x = 0.0` por índice acha a linha gravada com `-0.0`, e `UNIQUE` recusa `0.0` depois de `-0.0`; `id < 5.5` em coluna `INTEGER` indexada devolve as linhas certas e o `EXPLAIN` mostra varredura; `1e308 * 10` devolve `22003`; `BEGIN`, `INSERT`, consulta a `pg_catalog` (`0A000`), `INSERT`, `COMMIT` grava as duas linhas; cadeia de 201 termos em `+` devolve `54001`. Em `tests/end_to_end.rs`, pela rede: `REAL` e `BOOLEAN` voltam certos, erro traz SQLSTATE, e conexão fechada no meio de uma transação não deixa linha. Depois, a prova geral. Critérios 2 (parcial) e 13.
- **Depende de:** T3. **Papel:** dev-back. **Modelo:** opus. **Effort:** high.

### T5. Provas de correção: diferencial contra o SQLite, queda no nível SQL e queda de processo

- **Arquivos:** `tests/differential/{main,generator}.rs`, `tests/differential/DIVERGENCIAS.md`, `tests/crash_sql.rs`, `tests/crash_process.rs`, `tests/volume.rs`. Correções em `src/` para os defeitos achados, cada uma com caso novo em `tests/sql/`.
- **Resultado:** gerador por semente que emite esquema, escrita e consultas nos dois dialetos e compara valores tipados, linhas afetadas e acerto ou erro por instrução; 300 sementes de 50 instruções por padrão, `PAGEBASE_SEED` para reproduzir uma. Varredura de queda com carga SQL (DDL, divisão de página, `UPDATE`, `DELETE`, índice, `ROLLBACK`, checkpoint) comparada ao estado depois de cada commit, com queda dentro da recuperação. Teste que mata o servidor 20 vezes com `SIGKILL` sob carga. Carga de 200 mil linhas. A varredura SQL usa o mesmo desenho barato da T2 (`checkpoint_frames = 8`, poucas centenas de operações, queda na recuperação por par de tipo e modo) e imprime o tempo; somada à de páginas, fica em até 5 minutos. Se a varredura ficar lenta, diminui a carga, nunca a cobertura dos pontos. O gerador diferencial não emite `-0.0` nem conta `REAL` que estoure; as duas diferenças entram em `DIVERGENCIAS.md`.
- **Prova:** `cd ~/projeto && python3 ../programa/bin/vez pesado 3 env CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 cargo test --locked --test differential --test crash_sql --test crash_process --test volume -- --nocapture`: zero divergência em 15 mil instruções, `pontos de escrita cobertos: N de N`, 20 quedas sem perda. Depois, a prova geral. Critérios 6, 8, 11 (sem junção e agregação) e 12.
- **Depende de:** T4. **Papel:** tester. **Modelo:** opus. **Effort:** high.

### T6. Servidor PostgreSQL completo na consulta simples e linha de comando

- **Arquivos:** `src/server/{mod,messages,connection}.rs`, `src/cli/{mod,inspect,table_output}.rs`, `src/main.rs`, `tests/server.rs`, `tests/psql.rs`, `tests/cli.rs`, `tests/robustness.rs`.
- **Resultado:** o que falta do protocolo descrito na arquitetura (tipos, SQLSTATE, estado e `ROLLBACK` na queda da conexão já vieram da T4): recusa de SSL e GSS, `ParameterStatus`, várias instruções por mensagem como transação implícita, protocolo estendido recusado até o `Sync`, e os testes de soquete cru do estado `I`, `T` e `E`, inclusive o da consulta a `pg_catalog` que mantém `T`. Limites: 8 MiB por mensagem, 32 conexões, 10 segundos de início, só loopback. Queda de conexão desfaz a transação. `pagebase sql` (sem servidor, `-c` ou entrada padrão, tabela alinhada). `pagebase verificar` pega a trava e roda a recuperação: sai com 0, com 1 em banco ou WAL corrompido, e com o servidor de pé recusa com "pare o servidor antes de verificar". `pagebase inspecionar` (cabeçalho, `--pagina N`, `--wal`) lê os arquivos crus, só leitura, sem trava e sem recuperação, e funciona com o servidor de pé. `tests/psql.rs` procura o `psql` em `PAGEBASE_PSQL`, no `PATH` e em `/opt/homebrew/opt/libpq/bin`; sem `psql`, avisa e passa, ou falha com `PAGEBASE_REQUIRE_PSQL=1`.
- **Prova:** `cd ~/projeto && python3 ../programa/bin/vez pesado 3 env CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 PAGEBASE_REQUIRE_PSQL=1 cargo test --locked --test server --test psql --test cli --test robustness -- --nocapture`. Casos obrigatórios: em `tests/server.rs`, `BEGIN`, `INSERT`, a consulta do Tab do `psql` copiada de `docs/decisoes.md`, `ReadyForQuery` continua `T`, `COMMIT`, e outra conexão lê a linha; em `tests/cli.rs`, `inspecionar --wal` mostra quadros com o servidor de pé e depois de `SIGKILL` e zero depois de religar, `verificar` recusa com o servidor de pé, sai com 1 em WAL corrompido no meio, e a religada depois de uma cauda rasgada avisa no stderr; em `tests/robustness.rs`, 1 milhão de termos em `+`, 1 milhão em `OR`, 100 mil `JOIN` e 10 mil parênteses devolvem `54001`, 200 termos e 200 parênteses avaliam certo, e o teste termina conferindo que o servidor é o mesmo processo (`try_wait` sem saída) e que o stderr dele não tem `panicked`. Depois, a prova geral. Critérios 3, 4, 5, 16, o `pagebase verificar` do 9 e o `inspecionar` do 15.
- **Depende de:** T5. **Papel:** dev-back. **Modelo:** sonnet. **Effort:** high.

### T7. Consultas com mais de uma tabela e agregação

- **Arquivos:** `src/sql/planner.rs`, `src/sql/expression.rs`, `src/sql/executor/{query,join,aggregate}.rs`, `tests/sql/*.test`, `tests/differential/generator.rs`, `tests/differential/DIVERGENCIAS.md`.
- **Resultado:** `INNER JOIN` e `LEFT JOIN` por laço aninhado, com busca por índice na tabela interna quando o `ON` é igualdade em coluna indexada; `GROUP BY`, `HAVING`, `COUNT`, `SUM`, `AVG`, `MIN`, `MAX`; `DISTINCT`; `ORDER BY` por apelido. Coluna fora do `GROUP BY` é erro. O gerador diferencial passa a emitir tudo isso.
- **Prova:** `cd ~/projeto && python3 ../programa/bin/vez pesado 3 env CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 cargo test --locked --test sql_cases --test differential -- --nocapture`: casos para cada item, e 15 mil instruções com junção e agregação sem divergência. Depois, a prova geral. Fecha os critérios 2 e 11.
- **Depende de:** T6. **Papel:** dev-back. **Modelo:** sonnet. **Effort:** high.

### T8. Abertura do projeto: README, roteiro de leitura, licença, comunidade, CI e página

- **Arquivos:** `README.md`, `README.en.md`, `LICENSE`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `.github/ISSUE_TEMPLATE/{bug,ideia}.yml`, `.github/PULL_REQUEST_TEMPLATE.md`, `.github/workflows/{ci,pages}.yml`, `docs/leitura.md`, `docs/sql.md`, `docs/primeiras-tarefas.md`, `site/index.html`, `site/style.css`.
- **Resultado:** README em português (o que é, começar em três comandos, subconjunto de SQL, como a durabilidade é provada, limites conhecidos) e versão curta em inglês. Roteiro de leitura na ordem disco → SQL. Apache-2.0. Código de conduta e política de segurança sem e-mail, apontando para o relato privado do GitHub. CI em `ubuntu-latest` e `macos-latest` com `actions/checkout@v7`, instalando o cliente do PostgreSQL no Linux e rodando `scripts/check.sh` com `PAGEBASE_REQUIRE_PSQL=1`; job que confere a versão mínima com `cargo +1.89 check --locked`. Pages com `configure-pages@v6`, `upload-pages-artifact@v5` e `deploy-pages@v5` publicando `site/`. Página com a direção e os tokens da arquitetura, usando a skill `front-end-design-system`, com os lugares de `site/midia/demo.mp4` e `site/midia/print-{prompt,queda,recuperacao}.png` que a T9 preenche. Oito primeiras tarefas ou mais. Não roda `cargo`: a T7 pode estar no meio de uma edição.
- **Prova:** `cd ~/projeto && ruby -ryaml -e 'Dir[".github/**/*.yml"].each { |f| YAML.load_file(f) }; puts "yaml ok"' && for f in LICENSE CONTRIBUTING.md CODE_OF_CONDUCT.md SECURITY.md README.md README.en.md docs/leitura.md docs/sql.md docs/primeiras-tarefas.md site/index.html site/style.css .github/PULL_REQUEST_TEMPLATE.md .github/workflows/ci.yml .github/workflows/pages.yml; do test -s "$f" || { echo "falta $f"; exit 1; }; done && grep -q "Apache License" LICENSE && grep -q "scripts/check.sh" .github/workflows/ci.yml && echo "abertura ok"`. Página servida com `python3 -m http.server 4229 --bind 127.0.0.1 --directory site` e conferida no navegador: teclado, tema claro e escuro, `prefers-reduced-motion`. Critério 17 e a estrutura do 18.
- **Depende de:** T6. **Papel:** dev-front. **Modelo:** sonnet. **Effort:** high.

### T9. QA: README do zero, critérios com evidência, prints e vídeo reais

- **Arquivos:** `docs/validacao.md`, `scripts/demo/{session.sh,record.py,render.py}`, `site/midia/demo.mp4`, `site/midia/print-{prompt,queda,recuperacao}.png`; ajustes em `README.md`, `README.en.md` e `site/index.html` quando afirmarem algo que não passou.
- **Resultado:** clone local em pasta temporária, README seguido do zero com `cargo build --release`, cada um dos 18 critérios com comando e resultado em `docs/validacao.md` (passou, falhou ou não testado), com o tempo medido das varreduras e da prova geral. O modo interativo do critério 3 é conferido com o `psql` real em pseudoterminal (o mesmo `record.py`): `begin;`, `insert`, `select * from cli` seguido de Tab, outro `insert`, `commit;`; o prompt fica em `*`, nunca em `!`, e as duas linhas aparecem depois. Mídia do produto real sem capturar a tela do dono: `session.sh` roda a sessão de verdade na porta 4220, nesta ordem: servidor, `psql -a -f`, carga, `kill -9`, `pagebase inspecionar --wal` (há quadros), religada, contagem, servidor parado, `pagebase verificar` (sai com 0) e `pagebase inspecionar --wal` (zero quadros); `record.py` grava saída e tempos por pseudoterminal (Python 3.9, só biblioteca padrão); `render.py` gera o vídeo com `ffmpeg` (filtro `ass`, espaço inicial como `\h`) e tira os três prints do próprio vídeo, tudo por `vez pesado 3`. A página informa a data da gravação e que o vídeo é a saída do terminal renderizada, com a transcrição ao lado. O que não passou sai do README e da página ou vira limite conhecido. Não conserta código de produto.
- **Prova:** `cd ~/projeto && test -s docs/validacao.md && test "$(ls site/midia/print-*.png | wc -l)" -ge 3 && ffprobe -v error -show_entries format=duration -of csv=p=0 site/midia/demo.mp4 && grep -c "midia/" site/index.html`; a prova geral rodada no clone; página servida em `127.0.0.1:4229` mostrando vídeo e prints. Critérios 1, 15 e 18, e a conferência final de todos.
- **Depende de:** T7, T8. **Papel:** qa. **Modelo:** sonnet. **Effort:** high.

## Cenários que o pedido não citou

- O `fsync` comum do macOS não garante gravação no disco; a biblioteca padrão do Rust usa `F_FULLFSYNC`, que custa 2,98 ms por commit aqui.
- `fsync` que falha uma vez não pode ser repetido como se nada tivesse acontecido.
- Dois processos abrindo o mesmo diretório.
- Queda durante a recuperação e durante a criação do banco.
- Cliente que some com transação aberta, e cliente parado que bloqueia os outros.
- `psql -c "a; b"` manda as duas instruções em uma mensagem só, que precisa ser uma transação.
- `\dt` do `psql` consulta `pg_catalog`. O Tab também, sozinho e escondendo o erro: sem exceção, autocompletar aborta a transação aberta.
- Falha de `sync` no commit não quer dizer que o commit não aconteceu: os quadros já estavam no arquivo.
- Bit virado no meio do WAL não pode virar "pára aqui": depois dele há commits confirmados.
- Alguém apaga ou move só o `pagebase.db` e deixa o WAL.
- Pânico em thread de conexão não derruba o processo no perfil de desenvolvimento, que é o que os testes sobem.
- `1+1+1+...` não aninha parênteses e mesmo assim gera árvore funda.
- `-0.0` e `0.0` são iguais em SQL e diferentes em bits.
- `inspecionar` e `verificar` não podem depender de abrir o banco do jeito que o servidor abre.
- Quase todo driver usa o protocolo estendido por padrão.
- SQLite e PostgreSQL divergem em ordenação de `NULL`, `LIKE`, divisão por zero, estouro e tipagem.
- Um teste de queda que nunca falha pode estar quebrado: o disco mentiroso prova que ele pega.
- Tarefas paralelas em Rust na mesma árvore de trabalho quebram a compilação uma da outra.

## Crítica ao próprio plano

- **T1 é grande.** Fica viável porque usa dois tipos, três instruções e armazenamento provisório. Se estourar, corta-se sintaxe, nunca o WAL.
- **Cadeia quase toda em série.** Mais lenta no relógio, mas é o que evita compilação quebrada entre tarefas.
- **A T5 pode achar defeito fundo na árvore ou no paginador.** A correção fica na própria T5; se não couber, o critério aparece como falho em `docs/validacao.md`.
- **Teto de 10 mil linhas.** Estimativa de 7 a 8 mil. Se apertar, saem primeiro `LIKE`, as funções escalares e o detalhe do `inspecionar`.
- **Se a T7 falhar**, T8 já terá descrito junção e agregação; a T9 só roda com a T7 entregue, e a validação final do programa confere README e página contra o que passou.
- **A T2 ficou maior.** Recebeu a classificação de corrupção no WAL, o commit de resultado desconhecido e as regras de abertura. Continua sendo a tarefa de maior esforço (opus, xhigh). Se não couber, corta-se a variedade da carga da varredura, nunca um dos casos obrigatórios.
- **A regra de corrupção no WAL pode recusar uma queda legítima se estiver errada.** Por isso a varredura exige que nenhuma imagem de queda seja recusada como corrupção.
- **Vídeo renderizado, não capturado da tela.** É a saída real com os tempos reais, e a página diz isso. Evita depender de permissão de gravação de tela e de expor a tela do dono.

## Pronto quando

- [ ] `scripts/check.sh` passa em um clone limpo.
- [ ] Os 18 critérios estão em `docs/validacao.md` com comando e resultado.
- [ ] `pontos de escrita cobertos: N de N` nas duas varreduras, e o disco mentiroso é detectado.
- [ ] Zero divergência do SQLite em 15 mil instruções, com junção e agregação.
- [ ] 20 quedas com `kill -9` sem perder commit confirmado.
- [ ] Tab no `psql` dentro de transação não aborta nada; corrupção no meio do WAL recusa abrir; falha de `sync` devolve `08007`.
- [ ] As duas varreduras em até 5 minutos e a prova geral em até 15.
- [ ] README e página só afirmam o que passou, com os limites conhecidos.
- [ ] `site/` tem vídeo e três prints do produto real.
- [ ] Nenhum e-mail, segredo ou dado pessoal no repositório.
