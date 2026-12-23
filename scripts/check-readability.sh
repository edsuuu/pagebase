#!/bin/sh
# Regras do critério 14: o código precisa caber em um fim de semana de leitura.
set -eu
cd "$(dirname "$0")/.."

problems=$(
    find src -name '*.rs' | sort | while read -r file; do
        head -n 1 "$file" | grep -q '^//!' || echo "$file: falta o comentário //! na primeira linha"
        lines=$(wc -l < "$file")
        [ "$lines" -le 600 ] || echo "$file: $lines linhas, o máximo é 600"
    done

    total=$(find src -name '*.rs' -exec cat {} + | wc -l)
    [ "$total" -le 10000 ] || echo "src: $total linhas, o máximo é 10000"

    for root in src/lib.rs src/main.rs; do
        grep -q '^#!\[forbid(unsafe_code)\]' "$root" || echo "$root: falta #![forbid(unsafe_code)]"
    done
)

tree=$(cargo tree --locked --edges normal,build --prefix none)
[ "$(echo "$tree" | wc -l)" -eq 1 ] || problems="$problems
dependência em tempo de execução: $tree"

if [ -n "$problems" ]; then
    echo "$problems" >&2
    exit 1
fi
echo "leitura: regras cumpridas"
