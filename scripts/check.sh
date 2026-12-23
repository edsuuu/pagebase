#!/bin/sh
# Prova geral do projeto: formato, lint, regras de leitura e testes.
set -eu
cd "$(dirname "$0")/.."

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"

cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
scripts/check-readability.sh
cargo test --locked
