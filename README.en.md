# jatoba-db

A small relational database written in Rust (B+tree, WAL, transactions) that you talk to with `psql`. Two promises: never lose a confirmed commit, and be small enough to understand by reading it. Code, comments and error messages are aimed at Portuguese speakers: identifiers are in English, the rest is in Portuguese.

Meant for learning how a database works and for small local projects. **Not for production.**

[Versão em português](README.md), which is the complete one.

## Quick start

macOS or Linux, Rust 1.89 or newer, and the `psql` client.

```sh
git clone https://github.com/edsuuu/jatoba-db
cd jatoba-db
cargo build --release
./target/release/jatoba servir --dados ./mydb   # serve, data directory
psql -h 127.0.0.1 -p 4220                       # in another terminal
```

Accepted SQL is listed in [`docs/sql.md`](docs/sql.md); anything else returns an error with a SQLSTATE.

## Known limitations

- One transaction at a time; an idle open transaction blocks everyone.
- Simple query protocol only, so drivers that need prepared statements do not work. `\d` and `\dt` do not work; query `jatoba_catalogo`.
- Joins are nested loops; a large join is built in memory.
- No password and no TLS: it listens on loopback only, and any local process can read and write.
- Rows and index keys are limited to 1000 encoded bytes. Results are built in memory. No statement cancel or timeout.
- A `08007` error on `COMMIT` means the outcome is unknown: restart and check.
- Power loss has not been tested on real hardware; it is simulated. Developed and tested on macOS ARM64; Linux only as far as CI shows; no Windows.
- Built and tested with Rust 1.97.1 and 1.100.0 only; the declared minimum, 1.89, has not been checked yet.
- The file format may change before 1.0.

## License

[Apache-2.0](LICENSE).
