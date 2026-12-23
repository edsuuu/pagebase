#!/bin/sh
# Sessão de demonstração com o binário e o psql reais: queda com kill -9 no meio de uma carga e
# recuperação. Cada linha "$ ..." é o comando que roda de fato. Sai com erro se algum commit
# confirmado sumir, se o WAL não tiver quadros depois da queda ou se sobrar quadro no fim.
#
# Depois de cargo build --release:  scripts/demo/session.sh   (PAUSA=0 roda sem pausas)
set -eu

repository=$(cd "$(dirname "$0")/../.." && pwd)
command -v psql >/dev/null 2>&1 || PATH="$PATH:/opt/homebrew/opt/libpq/bin"
PATH="$repository/target/release:$PATH"
# Usuário e banco fixos: o prompt e as mensagens não levam o nome de quem rodou.
export PATH PGUSER=demo PGDATABASE=demo PSQLRC=/dev/null PSQL_HISTORY=/dev/null PAGER=cat
pause=${PAUSA:-1.5}
server=''
load=''

work=$(mktemp -d /tmp/jatoba-db-XXXXXX)
cleanup() {
    [ -z "$load" ] || kill -9 "$load" 2>/dev/null || true
    [ -z "$server" ] || kill -9 "$server" 2>/dev/null || true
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

start_server() {
    show 'jatoba servir --dados ./meubanco &'
    jatoba servir --dados ./meubanco &
    server=$!
    attempts=0
    until psql -h 127.0.0.1 -p 4220 -qc 'SELECT 1' >/dev/null 2>&1; do
        attempts=$((attempts + 1))
        [ "$attempts" -lt 100 ] && kill -0 "$server" 2>/dev/null || fail "o servidor não subiu"
        sleep 0.1
    done
    # Se a porta já era de outro processo, o nosso servidor saiu e a resposta veio do outro.
    sleep 0.2
    kill -0 "$server" 2>/dev/null || fail "a porta 4220 já está em uso"
    sleep "$pause"
}

stop_server() {
    kill -9 "$server"
    wait "$server" 2>/dev/null || true
    server=''
}

cat > demo.sql <<'SQL'
CREATE TABLE cliente (id INTEGER PRIMARY KEY, nome TEXT NOT NULL, cidade TEXT);
INSERT INTO cliente VALUES (1, 'Ana', 'Recife'), (2, 'Bia', NULL), (3, 'Caio', 'Belém');
SELECT nome, cidade FROM cliente WHERE id >= 2 ORDER BY nome;
BEGIN;
DELETE FROM cliente;
ROLLBACK;
SELECT COUNT(*) FROM cliente;
SQL

note '1. servidor e psql'
start_server
run 'psql -h 127.0.0.1 -p 4220 -a -f demo.sql'
clear_screen

note '2. carga e queda no meio dela'
run "psql -h 127.0.0.1 -p 4220 -c 'CREATE TABLE evento (id INTEGER PRIMARY KEY, nota TEXT NOT NULL)'"
run "seq 100000 | sed \"s/.*/INSERT INTO evento VALUES (&, 'pedido &');/\" > carga.sql"
show 'psql -h 127.0.0.1 -p 4220 -f carga.sql > carga.log 2>&1 &'
psql -h 127.0.0.1 -p 4220 -f carga.sql > carga.log 2>&1 &
load=$!
# Sem a pausa de leitura aqui: o tempo da carga é o que o "sleep" diz.
printf '$ sleep 5\n'
sleep 5
printf '$ kill -9 %s   # o servidor, no meio da carga\n' "$server"
stop_server
wait "$load" || true
load=''
sleep "$pause"
run 'tail -n 5 carga.log'
note 'commits que o psql recebeu como confirmados:'
run "grep -c '^INSERT 0 1' carga.log"
confirmed=$(grep -c '^INSERT 0 1' carga.log)
[ "$confirmed" -gt 0 ] || fail "nenhum commit foi confirmado antes da queda"
clear_screen

note '3. o WAL que ficou no disco, religada e contagem'
# sed e grep sem -q leem a saída até o fim.
run 'jatoba inspecionar --dados ./meubanco --wal | sed -n 1,9p'
jatoba inspecionar --dados ./meubanco --wal | grep -E '^quadros: [1-9]' >/dev/null || fail "sem quadros no WAL depois da queda"
start_server
run "psql -h 127.0.0.1 -p 4220 -c 'SELECT COUNT(*) FROM evento'"
stored=$(psql -h 127.0.0.1 -p 4220 -Atc 'SELECT COUNT(*) FROM evento')
# Um a mais é o commit que chegou ao disco sem a resposta chegar ao cliente.
[ "$stored" -ge "$confirmed" ] && [ "$stored" -le $((confirmed + 1)) ] ||
    fail "$confirmed confirmados e $stored no banco"
note "confirmados: $confirmed, no banco: $stored"
sleep "$pause"
clear_screen

note '4. servidor parado: verificação e WAL'
show "kill -9 $server"
stop_server
run 'jatoba verificar --dados ./meubanco; echo "saída: $?"'
run 'jatoba inspecionar --dados ./meubanco --wal'
jatoba inspecionar --dados ./meubanco --wal | grep -x 'quadros: 0' >/dev/null || fail "sobrou quadro no WAL"
sleep "$pause"
