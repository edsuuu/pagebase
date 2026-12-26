# Validação

## Rodada da página em formulário contínuo

Em 25/12/2026, macOS 27.2 ARM64. Só a página, o design system e os testes de tela mudaram: nada em `src/` nem em `tests/`, e o produto não foi recompilado.

| O que | Resultado |
|---|---|
| `npx playwright test --workers=1`, em `qa/` | 303 testes passaram no Chromium, no Firefox e no WebKit: 320, 375, 768, 1024, 1440 e 1920 px, claro e escuro, com e sem movimento, e onze tamanhos entre eles |
| O que cada tela confere | Rolagem lateral, texto cortado, sobreposto ou coberto, palavra partida, linha pela metade na janela, imagem quebrada, console, alvo de 24 px (44 no celular), contraste de 4,5:1 nas duas faixas e de 3:1 no traço |
| `WIDE_FONT=Verdana npx playwright test --project=chromium` | 100 passaram e 1 foi pulado de propósito: a página aguenta outra letra no lugar da IBM Plex Mono |
| As 900 posições do controle | Em 375 e 1440 px, todas ligam raiz, página interna e folha certas, e a consulta não muda de altura |
| `python3 scripts/site-pages.py`, com o binário que já estava compilado | 62 páginas, 900 chaves, caminho 4, 97, 76, e o mesmo arquivo ao repetir |
| Teste do cinza | A primeira dobra em 480 px e sem cor, ao lado das 17 da foto de 24/12: não repete nenhuma. Juízo de quem desenhou; falta o de quem revisa |

O CI com o trabalho novo da página passou depois, na execução [51821676926](https://github.com/edsuuu/pagebase/actions/runs/51821676926): 303 testes da página no Ubuntu, nos três motores. Não testado: leitor de tela e aparelho de verdade. O vídeo não foi tocado nesta rodada: só mudou o nome do arquivo.

## Rodada do nome novo e do comando próprio

Em 23/12/2026, macOS 27.2 ARM64, Rust 1.97.1, depois da troca do nome, do prompt e da página. O que está abaixo desta seção é da rodada anterior; os comandos aparecem com o nome novo e a página e a gravação descritas aqui substituem as de lá.

| O que | Resultado |
|---|---|
| `PAGEBASE_REQUIRE_PSQL=1 scripts/check.sh` | Saída 0: formato, clippy, leitura e 73 testes, em 2 min 4 s, com parte já compilada e a máquina dividida |
| README do zero, em clone local e com `psql` fora do `PATH` | `cargo install --path . --locked --offline --root` em pasta temporária; o bloco do README digitado em pseudoterminal deu a saída escrita, byte a byte |
| Roteiro por arquivo | Parou no primeiro erro, `42703`, com saída 1 e sem prompt |
| Blocos de `docs/sql.md` por `pagebase sql` | Em sequência, saída 0 |
| "Usar de outro programa" | `pagebase servir` atendeu o `psql` 18; `pagebase verificar` ao mesmo tempo recusou e mandou fechar o outro processo |
| Prompt | `cargo test --test cli`: abertura, prompt, continuação, erro que não encerra, `sair`, Ctrl+D e entrada por pipe sem mudança |
| Gravação | 1553 commits confirmados, `kill -9`, 596 quadros no WAL, 1554 linhas ao abrir de novo, `verificar` com saída 0 e 0 quadros |
| Folhas da página | `python3 scripts/site-pages.py` duas vezes deu o mesmo arquivo: 62 páginas, 900 chaves. As 900 posições do controle, conferidas uma a uma no navegador, ligam raiz, página interna e folha certas |
| 375, 768 e 1440 px, claro e escuro | Sem rolagem horizontal e console sem erro, em Chrome sem janela; também em 1024, 1280 e 1920 px no claro |
| Menor contraste de texto | 6,13 no claro e 7,71 no escuro, em todos os textos, contando a faixa e o papel como fundo |
| Teclado | O Tab passa por links, controle, listagens, vídeo e prints, com foco visível; a seta move o controle e as três folhas |
| Movimento reduzido e sem JavaScript | Nenhuma transição; sem JavaScript a leitura de `parafuso-0423` já vem impressa e só o controle some |
| Vídeo | Toca, e a busca foi até os 40 s; 61 s, 1280x840, um arquivo por tema. Quadros a cada 4 s e os prints vistos um por um |

O que faltava nesta rodada e passou depois: `git clone` do endereço novo, CI em Linux e macOS com o Firefox do Playwright ([51821676926](https://github.com/edsuuu/pagebase/actions/runs/51821676926)) e Pages ([51821676817](https://github.com/edsuuu/pagebase/actions/runs/51821676817)). Não testado: Safari, leitor de tela, aparelho de verdade.

# Rodada anterior

Última rodada de QA em 23/12/2026, no commit `67a04c4`, já com as correções da rodada anterior. Os números são desta rodada, salvo quando o texto diz outra coisa. Resultado: os 18 critérios passaram no que esta máquina alcança. Os dois defeitos de texto achados foram corrigidos depois. Depois da publicação, o CI passou em Linux e macOS, e a página abriu no GitHub Pages.

Ambiente: macOS 27.2 ARM64, 8 núcleos e 24 GB divididos com outros builds, Rust 1.97.1, `psql` 18.3.

Método: clone local em uma pasta temporária nova, README seguido do zero, `scripts/check.sh` inteiro nesse clone, as provas de queda, corrupção, diferencial, volume e robustez repetidas com `--nocapture`, e os critérios conferidos à mão no binário de release. Os comandos com `cargo` passaram por `vez pesado 3`, com `CARGO_BUILD_JOBS=2` e `RUST_TEST_THREADS=2`.

## README do zero

| Passo | Resultado | O que se viu |
|---|---|---|
| `git clone https://github.com/edsuuu/pagebase` | passou depois | Na rodada o repositório ainda não estava no GitHub, e o clone foi da pasta local. Em 26/12/2026 o `git clone` sem credencial trouxe o commit `61ab5d1`; os passos seguintes não foram refeitos a partir dele |
| `cargo build --release` | passou | 7,6 s |
| `./target/release/pagebase servir --dados ./meubanco` | passou | `pagebase escutando em 127.0.0.1:4220` |
| `psql -h 127.0.0.1 -p 4220` | passou | Não está no `PATH` desta máquina; o caminho do Homebrew que o README dá funcionou |
| Bloco SQL do README | passou | `CREATE TABLE`, `INSERT 0 3`, linhas Bia e Caio, `DELETE 3`, `ROLLBACK`, contagem 3 |
| Ctrl-C, ligar de novo | passou | Servidor saiu com SIGINT (Ctrl-C por pseudoterminal); contagem 3 na religada; `git status` limpo |

## Critérios de aceite

`scripts/check.sh` com `PAGEBASE_REQUIRE_PSQL=1` rodou todos os testes citados e saiu com 0.

| # | Critério | Resultado | Comando e evidência |
|---|---|---|---|
| 1 | Primeiro uso pelo README | passou | Tabela acima; `end_to_end`: 10 testes |
| 2 | Subconjunto de SQL | passou | `sql_cases`: 5 testes. À mão, os blocos de `docs/sql.md` em sequência com `ON_ERROR_STOP`, saída 0; 24 construções fora da lista (`ALTER`, `UNION`, subconsulta, `CASE`, `CAST`, `RETURNING`, `WITH`...) deram erro com SQLSTATE e o servidor seguiu de pé. `1/0` deu `22012`; estouro, `22003`; `id = '5'`, `42883`; coluna fora do `GROUP BY`, `42803` |
| 3 | `psql` 18 | passou | `psql`: 2 testes. À mão: `NULL` por último, contagens, `-c` com duas instruções em que a segunda falha e desfaz a primeira, `23505` com `VERBOSITY=verbose`, saída 1 no `-c` e 3 no `-f` com `ON_ERROR_STOP`. Modo interativo abaixo |
| 4 | Driver `postgres` | passou | `server`: 12 testes, entre eles `postgres_crate_gets_0a000_from_the_extended_protocol_and_goes_on` |
| 5 | Transações | passou | `server`. À mão, a segunda conexão esperou o `COMMIT` da primeira e leu a linha nova; `DROP` e `CREATE` voltaram no `ROLLBACK`; um `psql` morto com `DELETE` aberto não apagou nada |
| 6 | Queda simulada em todo ponto de escrita | passou | `crash_pages` e `crash_sql`: páginas 229 de 229 pontos, 648 na recuperação, 9647 reaberturas; SQL 146 de 146, 936 na recuperação, 11902 reaberturas; nenhuma recusada |
| 7 | O teste de queda pega defeito | passou | `lying_disk_is_detected`: 222 de 229 quedas acusadas (`LoseAll`), 221 de 229 (`Random`) |
| 8 | `kill -9` no processo | passou | `crash_process`: 20 quedas, 2397 transações no banco, 12 sem confirmação, nenhuma perdida nem pela metade. A sessão gravável, refeita agora: 1498 commits confirmados, 1498 no banco |
| 9 | Corrupção detectada | passou | `corruption` (4 testes) e `cli` (11): 1160 bits virados no banco e 2964 no WAL, todos acusados ou recusados. À mão, um bit virado na página 2: `verificar` deu `XX001` e saída 1 |
| 10 | Proteções de abertura e de sync | passou | `crash_pages`: `failed_commit_is_unknown_and_stops_the_pager`, `second_process_in_the_same_directory_is_refused`, `wal_with_frames_and_no_database_is_refused`. À mão, a segunda instância recusou com `55006` |
| 11 | Diferencial contra o SQLite | passou | `differential`: 300 sementes, 16027 instruções, zero divergência do SQLite 3.55.0 |
| 12 | B+tree contra modelo e volume | passou | `btree_model`: 100000 operações iguais ao `BTreeMap`; `volume`: 200000 linhas com índice secundário, 31,2 s |
| 13 | Índice usado | passou | `sql_cases`. À mão: `x = 1`, `x > 3` e `BETWEEN` usam `a_x`; coluna sem índice e `<>` dão varredura completa |
| 14 | Código legível por regra | passou | `scripts/check-readability.sh`: `leitura: regras cumpridas`. `src/` com 7633 linhas, maior arquivo 541 |
| 15 | Roteiro e raio-x | passou | Todo arquivo de `src/` aparece em `docs/leitura.md`, sem link quebrado. 45 quadros no WAL com o servidor de pé, os mesmos 45 depois do `kill -9` e 0 depois de religar; 185424 bytes = 24 + 45 × 4120. Cabeçalho e CRC das 13 páginas conferidos por um leitor à parte, escrito a partir de `docs/formato.md`. `verificar` com o servidor de pé recusou e mandou pará-lo |
| 16 | Sem pânico | passou | `robustness`: 1 milhão em `+`, 1 milhão em `OR`, 100 mil `JOIN` e 10 mil parênteses deram `54001`; 100000 mensagens aleatórias. À mão, `--escuta 0.0.0.0` recusado |
| 17 | Repositório pronto para publicar | passou | Os 4 YAML carregam, arquivos presentes, `LICENSE` Apache, 10 primeiras tarefas, "Limites conhecidos" nos dois READMEs. CI em Ubuntu e macOS: [51821676926](https://github.com/edsuuu/pagebase/actions/runs/51821676926). Pages: [51821676817](https://github.com/edsuuu/pagebase/actions/runs/51821676817) |
| 18 | Página | passou | Ver "Página" |

## Defeitos abertos

Nenhum conhecido. Os dois últimos eram de texto e foram corrigidos depois desta rodada: `docs/sql.md` e `docs/objetivo.md` agora citam `42883` para função que não existe aqui, e o comentário de `scripts/demo/session.sh` não fala mais do erro de pipe.

## Tab no `psql`, dentro de transação

`python3 scripts/demo/record.py tab saida.cast` usa o `psql` real em pseudoterminal e sai com erro se o prompt abortar ou se o Tab não chegar ao servidor. O Tab foi apertado duas vezes depois de `select * from cli`. Como ele não completa, a linha foi terminada à mão. A linha repetida é o redesenho do libedit no pseudoterminal.

```text
psql (18.3, server 18.0 (pagebase 0.1.0))
Type "help" for help.

demo=> CREATE TABLE cliente (id INTEGER PRIMARY KEY, nome TEXT);
CREATE TABLE
demo=> begin;
BEGIN
demo=*> INSERT INTO cliente VALUES (1, 'Ana');
INSERT 0 1
demo=*> select * from cliselect * from cli

demo=*> select * from cliente;
 id | nome 
----+------
  1 | Ana
(1 row)

demo=*> INSERT INTO cliente VALUES (2, 'Bia');
INSERT 0 1
demo=*> commit;
COMMIT
demo=> SELECT * FROM cliente ORDER BY id;
 id | nome 
----+------
  1 | Ana
  2 | Bia
(2 rows)

demo=> begin;
BEGIN
demo=*> select * from nada;
ERROR:  a tabela "nada" não existe
demo=!> rollback;
ROLLBACK
demo=> \q

OK: o Tab mandou 2 consulta(s) a pg_catalog, o prompt ficou em * e as duas linhas foram gravadas.
```

## Sessão gravada

`scripts/demo/session.sh`, gravada por `record.py` e desenhada por `render.py` em `site/media/demo.mp4` (61,1 s, 1280x840) e nos três prints. A transcrição inteira está na página.

| Passo | Gravação publicada | Mesma sessão, nesta rodada |
|---|---|---|
| Servidor e `psql -a -f` | Três linhas depois do `ROLLBACK` | Igual |
| Carga e `kill -9` depois de 5 s | 1345 commits confirmados ao `psql` | 1498 |
| `inspecionar --wal` | 761 quadros | 73 |
| Religada e contagem | 1346 linhas: os confirmados e o que chegou ao disco sem resposta | 1498 |
| Servidor parado, `verificar` | `banco íntegro`, saída 0 | Igual |
| `inspecionar --wal` | 0 quadros | 0 |

O script falha se um commit confirmado sumir, se não houver quadro depois da queda ou se sobrar quadro no fim. A quantidade de quadros depende de quando foi a última cópia do WAL para o banco.

A mídia não foi regravada: o que ela mostra continua igual ao que o binário atual faz.

## Tempos medidos

| O que | Tempo | Meta |
|---|---|---|
| `scripts/check.sh` em clone limpo (fmt, clippy, leitura e testes; saída 0) | 6 min 6 s, com a máquina dividida | até 15 min |
| As duas varreduras de queda somadas | 75,2 s dentro do `check.sh`; 51,6 s na repetição | até 5 min |
| Carga gravada, um commit por `INSERT` | 1345 em 5 s na gravação e 1498 nesta rodada, 270 a 300 por segundo | o README diz cerca de 300 |

## Página

Servida de `site/` em `127.0.0.1:4228` e aberta em Chrome sem janela.

| Conferência | Resultado |
|---|---|
| 375, 768 e 1440 px, claro e escuro | Sem rolagem horizontal, console sem erro, nenhuma animação rodando |
| 375 px com movimento reduzido, e depois também sem JavaScript | Nenhuma transição nem animação; sem JavaScript o texto continua lá e só o controle da figura some |
| Prints | Dois na seção do `psql` e o terceiro como capa do vídeo; carregam nas três larguras |
| Vídeo | Toca, e a busca foi até os 30 s; 1280x720, sem erro de mídia |
| Teclado | O Tab passa, com foco visível, pelos links, pelo controle da figura, pela transcrição, pelos prints e pelos blocos de terminal. Dentro do vídeo o foco é o dos controles do navegador, não conferido |
| Menor contraste de texto, fora do SVG | 6,13 no claro e 7,90 no escuro, calculado em todos os textos |

As imagens dessa rodada foram trocadas pelas da página nova. Em 375 px o texto dentro dos prints fica pequeno demais para ler; cada um abre em tamanho cheio e a transcrição do vídeo tem o mesmo texto.

## Correções da rodada anterior

Em 23/12/2026, até o commit `062b34b`. Cada linha foi reproduzida antes de corrigir.

| Defeito | Correção | Prova |
|---|---|---|
| `scripts/check.sh` falhava no clippy do Rust 1.100, que é o que o CI instala | `src/storage/wal.rs` separa os quadros com `as_chunks` | `RUSTUP_TOOLCHAIN=1.100.0 PAGEBASE_REQUIRE_PSQL=1 scripts/check.sh` em clone limpo: saída 0 em 4 min 51 s. O clippy do 1.97.1 também passa |
| `inspecionar --wal \| head -n 1` às vezes dava `Broken pipe` e saída 1 | Saída fechada pelo leitor não é erro em nenhum comando. `pagebase sql` roda o roteiro até o fim e ainda acusa erro de SQL | `closed_output_is_not_an_error_and_loses_no_statement`, que falhava sempre antes. À mão, com 461 quadros no WAL: 100 repetições, 100 saídas 0, stderr vazio |
| `--help` saía com 1 | `--help`, `-h` e `help`, sozinhos ou depois do comando, mostram o uso e saem com 0. Sem argumento nenhum continua 1 | `help_is_not_an_error` |
| `verificar` pedia duas vezes para parar o servidor | Uma vez só | `sql_and_check_refuse_while_the_server_is_up` |
| `./meubanco` aparecia no `git status` | Entrou no `.gitignore` | `git status --short` vazio com `meubanco/` no clone |
| A página dizia "Ao lado" com a figura embaixo | "A figura é um índice de verdade" | Aberta em 375, 768, 960 e 1440 px, claro e escuro |
| O SQL da primeira dobra quebrava no meio do valor | Uma condição por linha, no HTML e no script | Nas mesmas larguras, as 900 chaves dão sempre 3 linhas; sem rolagem horizontal e console sem erro |

## Não testado

- Testes no Rust 1.89: o CI só confere que compila.
- Safari, leitor de tela e aparelho de verdade. O Firefox é o do Playwright, no CI.
- Queda de energia real; só a simulada.
- `JOIN ... ON TRUE` grande o bastante para faltar memória.

## Depende do dono

- Nada para publicar: o repositório está público, com o GitHub Pages e o relato privado de vulnerabilidade ligados, conferidos em 26/12/2026.
