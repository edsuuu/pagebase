# pagebase

```sh
pagebase sql --dados ./mydb
```

A small relational database written in Rust (B+tree, WAL, transactions) that runs from a single command: no server and no client to install. Two promises: never lose a confirmed commit, and be small enough to understand by reading it. Code, comments and error messages are aimed at Portuguese speakers: identifiers are in English, the rest is in Portuguese.

Meant for learning how a database works and for small local projects. **Not for production.**

<picture>
  <source srcset="docs/evidencias/design/fold-1440-dark.jpg" media="(prefers-color-scheme: dark)">
  <img src="docs/evidencias/design/fold-1440-light.jpg" alt="pagebase page: a listing on continuous form paper, with a key lookup going from the root of the index down to its leaf">
</picture>

[Versão em português](README.md), which is the complete one.

## Quick start

macOS or Linux, and Rust 1.89 or newer.

```sh
git clone https://github.com/edsuuu/pagebase
cd pagebase
cargo install --path . --locked
pagebase sql --dados ./mydb   # --dados is the data directory
```

If your shell cannot find `pagebase`, add `~/.cargo/bin` to your `PATH` or run `./target/release/pagebase`.

```text
pagebase> CREATE TABLE city (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE
pagebase> INSERT INTO city VALUES (1, 'Recife'), (2, 'Natal');
INSERT 0 2
pagebase> SELECT name FROM city ORDER BY name;
  name
--------
 Natal
 Recife
(2 linhas)
pagebase> sair
```

End each statement with `;`. Leave with `sair` or Ctrl+D. It also takes `-c "SQL"` or a script on standard input.

Accepted SQL is listed in [`docs/sql.md`](docs/sql.md); anything else returns an error with a SQLSTATE.

## From another program

`pagebase servir --dados ./mydb` speaks the PostgreSQL simple query protocol on `127.0.0.1:4220`, without a password. Any client limited to that mode can connect, `psql` included. Only one process can open a data directory at a time.

## Known limitations

- One transaction at a time; an idle open transaction blocks everyone.
- The `pagebase sql` prompt has no history, arrow-key editing or Tab. The macOS terminal does not take a line longer than 1023 bytes: break the line or use `pagebase sql --dados DIR < file.sql`.
- The server speaks the simple query protocol only, so drivers that need prepared statements do not work. `\d` and `\dt` do not work; query `pagebase_catalogo`.
- Joins are nested loops; a large join is built in memory.
- No password and no TLS: the server listens on loopback only, and any local process can read and write.
- Rows and index keys are limited to 1000 encoded bytes. Results are built in memory. No statement cancel or timeout.
- A `08007` error on `COMMIT` means the outcome is unknown: restart and check.
- Power loss has not been tested on real hardware; it is simulated. Tested on macOS ARM64 and, through CI, on Linux (Ubuntu); no Windows.
- On the declared minimum, Rust 1.89, CI only checks that the code compiles; the tests run on stable Rust.
- The file format may change before 1.0.

## License

[Apache-2.0](LICENSE).
