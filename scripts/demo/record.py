#!/usr/bin/env python3
"""Grava um programa por pseudoterminal, com a saída e o instante de cada trecho (asciinema v2).

    record.py sessao SAIDA.cast -- COMANDO [ARG...]    # digita digitado.sql no prompt do pagebase
    record.py tab SAIDA.cast    # Tab dentro de transação no psql real; sai com 1 se falhar

Só biblioteca padrão, Python 3.9. O modo tab sobe o servidor de target/release na porta 4220 e
põe na 4221 um repasse que anota o que o psql mandou, para provar que o Tab chegou ao servidor.
"""
import codecs
import fcntl
import json
import os
import pty
import re
import select
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
from pathlib import Path

COLUMNS, ROWS = 92, 28
SERVER_PORT, PROXY_PORT = 4220, 4221
REPOSITORY = Path(__file__).resolve().parents[2]
TYPED = Path(__file__).with_name("digitado.sql")
PROMPT_END = "> "


class Recording:
    def __init__(self, argv, env):
        self.pid, self.terminal = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLUMNS, 0, 0))
            os.execvpe(argv[0], argv, env)
        self.started = time.monotonic()
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.events = []
        self.output = ""
        self.seen = 0

    def read(self, timeout):
        """Lê o que houver até `timeout` segundos. Devolve False no fim da saída."""
        if not select.select([self.terminal], [], [], timeout)[0]:
            return True
        try:
            data = os.read(self.terminal, 4096)
        except OSError:
            return False
        if not data:
            return False
        text = self.decoder.decode(data)
        self.events.append([round(time.monotonic() - self.started, 4), "o", text])
        self.output += text
        return True

    def drain(self, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline and self.read(0.05):
            pass

    def expect(self, pattern, timeout=15):
        deadline = time.monotonic() + timeout
        while True:
            found = re.compile(pattern).search(self.output, self.seen)
            if found:
                self.seen = found.end()
                return
            if time.monotonic() > deadline or not self.read(0.05):
                raise SystemExit(f"FALHOU: esperava {pattern!r}, veio {self.output[self.seen:]!r}")

    def send(self, keys):
        os.write(self.terminal, keys.encode())

    def save(self, path):
        header = {"version": 2, "width": COLUMNS, "height": ROWS}
        lines = [json.dumps(item, ensure_ascii=False) for item in [header, *self.events]]
        Path(path).write_text("\n".join(lines) + "\n", encoding="utf-8")


def type_line(recording, line):
    recording.drain(0.6)
    for key in line:
        recording.send(key)
        recording.drain(0.03)
    recording.send("\r")


def record_session(path, argv):
    recording = Recording(argv, dict(os.environ))
    lines = TYPED.read_text(encoding="utf-8").splitlines()
    while recording.read(1):
        # Só há prompt enquanto o `pagebase sql` espera uma linha.
        if lines and recording.output.endswith(PROMPT_END):
            type_line(recording, lines.pop(0))
    status = os.waitpid(recording.pid, 0)[1]
    recording.save(path)
    sys.stdout.write(recording.output.replace("\r\n", "\n"))
    return status >> 8 if os.WIFEXITED(status) else 1


def forward(source, target, seen):
    try:
        while True:
            data = source.recv(4096)
            if not data:
                break
            if seen is not None:
                seen.extend(data)
            target.sendall(data)
    except OSError:
        pass
    finally:
        target.close()


def start_proxy(sent_by_client):
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", PROXY_PORT))
    listener.listen()

    def accept():
        while True:
            try:
                client = listener.accept()[0]
            except OSError:
                return
            server = socket.create_connection(("127.0.0.1", SERVER_PORT))
            threading.Thread(target=forward, args=(client, server, sent_by_client), daemon=True).start()
            threading.Thread(target=forward, args=(server, client, None), daemon=True).start()

    threading.Thread(target=accept, daemon=True).start()
    return listener


def check_tab(path):
    psql = shutil.which("psql") or "/opt/homebrew/opt/libpq/bin/psql"
    sent = bytearray()
    with tempfile.TemporaryDirectory(prefix="pagebase-", dir="/tmp") as work:
        server = subprocess.Popen(
            [str(REPOSITORY / "target/release/pagebase"), "servir", "--dados", f"{work}/meubanco"],
            stdout=subprocess.PIPE,
        )
        proxy = None
        try:
            if not server.stdout.readline():
                raise SystemExit("FALHOU: o servidor não subiu (porta 4220 em uso?)")
            proxy = start_proxy(sent)
            # HOME na pasta temporária: sem .psqlrc, .editrc nem histórico de quem roda.
            env = dict(os.environ, HOME=work, TERM="xterm", PSQLRC="/dev/null",
                       PSQL_HISTORY="/dev/null", PAGER="cat", PGUSER="demo", PGDATABASE="demo")
            session = Recording([psql, "-h", "127.0.0.1", "-p", str(PROXY_PORT)], env)

            def line(text, prompt):
                # Uma pausa de gente: digitar antes de o libedit assumir o terminal duplica o eco.
                session.drain(0.3)
                session.send(text + "\r")
                session.expect(prompt)

            session.expect("demo=> ")
            line("CREATE TABLE cliente (id INTEGER PRIMARY KEY, nome TEXT);", "demo=> ")
            line("begin;", r"demo=\*> ")
            transaction = session.seen
            line("INSERT INTO cliente VALUES (1, 'Ana');", r"demo=\*> ")
            session.send("select * from cli")
            session.drain(0.5)
            before_tab = len(sent)
            session.send("\t")
            session.drain(1.5)
            session.send("\t")
            session.drain(1.5)
            tab_queries = bytes(sent[before_tab:])
            line("ente;", r"demo=\*> ")
            line("INSERT INTO cliente VALUES (2, 'Bia');", r"demo=\*> ")
            line("commit;", "demo=> ")
            aborted = "!>" in session.output[transaction:]
            line("SELECT * FROM cliente ORDER BY id;", r"Ana[^\n]*\n[^\n]*Bia[\s\S]*\(2 rows\)[\s\S]*demo=> ")
            # O outro sinal do prompt: transação abortada mostra "!".
            line("begin;", r"demo=\*> ")
            line("select * from nada;", "demo=!> ")
            line("rollback;", "demo=> ")
            session.send("\\q\r")
            while session.read(1):
                pass
            os.waitpid(session.pid, 0)
            session.save(path)
            # O libedit redesenha a linha depois do Tab: fica só o que sobrou na tela, depois do \r.
            plain = re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]|\x07", "", session.output)
            sys.stdout.write("\n".join(line.rstrip("\r").split("\r")[-1] for line in plain.split("\n")))
            if aborted:
                raise SystemExit("FALHOU: o prompt ficou abortado (!) dentro da transação")
            if b"pg_catalog" not in tab_queries:
                raise SystemExit("FALHOU: o Tab não mandou consulta ao servidor; o teste não provou nada")
            print(f"\nOK: o Tab mandou {tab_queries.count(b'pg_catalog.pg_class')} consulta(s) a "
                  "pg_catalog, o prompt ficou em * e as duas linhas foram gravadas.")
        finally:
            if proxy:
                proxy.close()
            server.kill()
            server.wait()
    return 0


def main():
    if len(sys.argv) >= 5 and sys.argv[1] == "sessao" and sys.argv[3] == "--":
        return record_session(sys.argv[2], sys.argv[4:])
    if len(sys.argv) == 3 and sys.argv[1] == "tab":
        return check_tab(sys.argv[2])
    sys.exit(__doc__)


if __name__ == "__main__":
    sys.exit(main())
