#!/bin/sh
# Sessão de demonstração com o binário real, sem servidor: SQL digitado no prompt, kill -9 no
# `pagebase sql` que está gravando e recuperação. Cada linha "$ ..." é o comando que roda de fato.
# Sai com erro se algum commit confirmado sumir, se o WAL não tiver quadros depois da queda ou se
# sobrar quadro no fim.
#
# Depois de cargo build --release (o record.py digita scripts/demo/digitado.sql no prompt):
#   python3 scripts/demo/record.py sessao SAIDA.cast -- scripts/demo/session.sh
# PAUSA=0 tira as pausas de leitura.
set -eu

repository=$(cd "$(dirname "$0")/../.." && pwd)
PATH="$repository/target/release:$PATH"
export PATH
pause=${PAUSA:-1.5}
load=''

work=$(mktemp -d /tmp/pagebase-XXXXXX)
cleanup() {
    [ -z "$load" ] || kill -9 "$load" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' INT TERM
cd "$work"

fail() { echo "FALHOU: $*" >&2; exit 1; }
note() { printf '# %s\n' "$*"; }
show() { printf '$ %s\n' "$1"; sleep "$pause"; }
run() { show "$1"; eval "$1"; sleep "$pause"; }
clear_screen() { sleep "$pause"; printf '\033[2J\033[H'; }

note '1. SQL no terminal, sem servidor'
run 'pagebase sql --dados ./meubanco'
clear_screen

note '2. uma carga, e a queda no meio dela'
run "pagebase sql --dados ./meubanco -c 'CREATE TABLE evento (id INTEGER, nota TEXT)'"
run "seq 100000 | sed \"s/.*/INSERT INTO evento VALUES (&, 'pedido &');/\" > carga.sql"
show 'pagebase sql --dados ./meubanco < carga.sql > carga.log &'
pagebase sql --dados ./meubanco < carga.sql > carga.log &
load=$!
# Sem a pausa de leitura aqui: o tempo da carga é o que o "sleep" diz.
printf '$ sleep 5\n'
sleep 5
printf '$ kill -9 %s   # o pagebase que está gravando\n' "$load"
kill -9 "$load" || fail "a carga acabou antes da queda"
wait "$load" 2>/dev/null || true
load=''
sleep "$pause"
note 'commits que ele confirmou antes de morrer:'
run "grep -c '^INSERT 0 1' carga.log"
confirmed=$(grep -c '^INSERT 0 1' carga.log)
[ "$confirmed" -gt 0 ] || fail "nenhum commit foi confirmado antes da queda"
clear_screen

note '3. o WAL que ficou no disco'
# sed e grep sem -q leem a saída até o fim.
run 'pagebase inspecionar --dados ./meubanco --wal | sed -n 1,9p'
pagebase inspecionar --dados ./meubanco --wal | grep -E '^quadros: [1-9]' >/dev/null || fail "sem quadros no WAL depois da queda"
note 'abrir de novo já recupera'
run "pagebase sql --dados ./meubanco -c 'SELECT COUNT(*) FROM evento'"
stored=$(pagebase sql --dados ./meubanco -c 'SELECT COUNT(*) FROM evento' | sed -n '3s/ //gp')
# Um a mais é o commit que chegou ao disco sem a confirmação sair.
[ "$stored" -ge "$confirmed" ] && [ "$stored" -le $((confirmed + 1)) ] ||
    fail "$confirmed confirmados e $stored no banco"
note "confirmados: $confirmed, no banco: $stored"
sleep "$pause"
clear_screen

note '4. conferência do banco inteiro'
run 'pagebase verificar --dados ./meubanco; echo "saída: $?"'
run 'pagebase inspecionar --dados ./meubanco --wal'
pagebase inspecionar --dados ./meubanco --wal | grep -x 'quadros: 0' >/dev/null || fail "sobrou quadro no WAL"
sleep "$pause"
