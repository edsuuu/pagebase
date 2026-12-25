# Como contribuir

O pagebase tem duas promessas: não perder commit confirmado e caber em um fim de semana de leitura. Uma contribuição precisa respeitar as duas.

Comece por [`docs/leitura.md`](docs/leitura.md). Para escolher o que fazer, veja [`docs/primeiras-tarefas.md`](docs/primeiras-tarefas.md). Mudança grande começa por uma issue, antes do código.

## Preparar

- Rust 1.89 ou mais novo, com `rustfmt` e `clippy`.
- Cliente `psql`, só para os testes de compatibilidade. No Ubuntu, `postgresql-client`; no macOS com Homebrew, `libpq` (os testes acham o `psql` dele sem mexer no `PATH`; outro caminho vai em `PAGEBASE_PSQL`).
- `python3`, usado pelo teste do prompt e pelos roteiros da página.
- macOS ou Linux.

## Conferir

```sh
PAGEBASE_REQUIRE_PSQL=1 scripts/check.sh
```

É o mesmo que o CI roda: formato, lint sem aviso, regras de leitura e todos os testes. Sem `PAGEBASE_REQUIRE_PSQL=1`, os testes com `psql` avisam e passam quando não o encontram. Os testes que sobem servidor usam portas de 4221 a 4229.

| Para rodar só | Comando |
|---|---|
| Os roteiros de SQL | `cargo test --test sql_cases` |
| A queda em cada ponto de escrita | `cargo test --test crash_pages --test crash_sql -- --nocapture` |
| A comparação com o SQLite | `cargo test --test differential -- --nocapture` |
| Uma semente que divergiu | `PAGEBASE_SEED=123 cargo test --test differential -- --nocapture` |

## Regras do código

- **Teste primeiro.** A mudança traz um teste que falha sem ela. SQL entra como roteiro em `tests/sql/`.
- **Nomes em inglês**, por extenso. Comentários e mensagens para quem usa, em português.
- Todo arquivo de `src/` começa com `//!` dizendo o papel e as invariantes, e tem no máximo 600 linhas. `src/` inteiro, no máximo 10 mil.
- **Nenhuma dependência no binário** e nenhum `unsafe`. Dependência de teste tem versão exata.
- Um módulo só usa os que estão abaixo dele: `disk`, `storage`, `value`, `sql`, `database`, `server`, `cli`.
- O que o banco não faz responde `0A000` ou `42601`. Nunca um resultado diferente do pedido.
- Onde PostgreSQL e SQLite divergem, vale o PostgreSQL.
- Mudou bytes em disco: atualize `docs/formato.md`. Aceitou SQL novo: atualize `docs/sql.md` e o gerador em `tests/differential/`.

## Enviar

Um assunto por pull request, com mensagens de commit de uma linha (`feat: ...`, `fix: ...`, `test: ...`, `docs: ...`). A contribuição é recebida sob a licença [Apache-2.0](LICENSE), como diz a seção 5 dela.

## A página

`site/` é HTML, CSS e um script próprio, sem build. As folhas da primeira dobra vêm de um índice de verdade; para refazê-las depois de compilar:

```sh
python3 scripts/site-pages.py target/release/pagebase
python3 -m http.server 4229 --bind 127.0.0.1 --directory site
```

O vídeo e os prints saem de uma sessão de verdade, com `kill -9` no meio. Precisa do `ffmpeg` com libass:

```sh
python3 scripts/demo/record.py sessao /tmp/demo.cast -- scripts/demo/session.sh
python3 scripts/demo/render.py /tmp/demo.cast site/media
```

Mudou a página ou o design system (`docs/design-system.html`)? O teste abre as duas nos três navegadores, em seis larguras e nos dois temas:

```sh
cd qa
npm ci && npx playwright install
npm test
PRINTS=../docs/evidencias/design npx playwright test --project=chromium   # grava os prints
```
