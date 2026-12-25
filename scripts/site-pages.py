#!/usr/bin/env python3
"""Escreve em site/index.html as folhas da primeira dobra, a partir de um índice de verdade.

Cria um banco temporário com o binário do pagebase, lê as páginas do índice com `pagebase inspecionar` e
reescreve o que está entre os marcadores da página. Rode da raiz do projeto, depois de compilar:

    python3 scripts/site-pages.py [caminho/do/pagebase]
"""
import random
import re
import subprocess
import sys
import tempfile
from pathlib import Path

KINDS = ["arruela", "bucha", "junta", "parafuso", "pino", "porca", "rolamento"]
ROWS = 900
SHOWN_PIECE = 423
PAGE = Path(__file__).resolve().parent.parent / "site" / "index.html"
NOTES = [
    "caixa aberta na conferencia, contagem refeita",
    "lote novo, guardado na prateleira do fundo",
    "medida em polegada, separar das metricas",
    "reservada para a manutencao da prensa dois",
    "devolvida pela oficina, embalagem sem lacre",
    "pedido minimo de cem unidades por caixa",
]
LEVELS = ["Folha", "Página interna", "Raiz"]


def token(piece):
    return f"{KINDS[piece % len(KINDS)]}-{piece:04d}"


def run(binary, *arguments, text=None):
    result = subprocess.run(
        [binary, *arguments], input=text, capture_output=True, text=True, check=True
    )
    return result.stdout


def build_database(binary, directory):
    chance = random.Random(7)
    pieces = list(range(1, ROWS + 1))
    chance.shuffle(pieces)
    lines = [
        "CREATE TABLE estoque (id INTEGER PRIMARY KEY, ficha TEXT);",
        "CREATE INDEX estoque_ficha ON estoque (ficha);",
        "BEGIN;",
    ]
    for piece in pieces:
        note = "; ".join(chance.sample(NOTES, 3))
        lines.append(f"INSERT INTO estoque VALUES ({piece}, '{token(piece)} {note}');")
    lines.append("COMMIT;")
    run(binary, "sql", "--dados", directory, text="\n".join(lines))
    # Abrir de novo copia o WAL para pagebase.db, de onde `inspecionar --pagina` lê.
    run(binary, "sql", "--dados", directory, "-c", "SELECT 1")


def read_page(binary, directory, number):
    text = run(binary, "inspecionar", "--dados", directory, "--pagina", str(number))
    level = int(re.search(r"nível: (\d+)", text).group(1))
    cells = []
    used = 10
    for line in text.splitlines():
        cell = re.match(r"\s+\d+: chave ([0-9a-f]*)(?:\.\.\.)? \((\d+) bytes\)(.*)", line)
        if not cell:
            continue
        key, length, rest = cell.groups()
        child = re.search(r"filho: página (\d+)", rest)
        # Vetor de posições, cabeçalho da célula, chave e o valor de 4 bytes do nó interno.
        used += 2 + 4 + int(length) + (4 if child else 0)
        word = bytes.fromhex(key)[1:].decode("ascii", "replace").split(" ")[0]
        cells.append((word, int(child.group(1)) if child else None))
    return {"page": number, "level": level, "cells": cells, "fill": used / 4096}


def read_tree(binary, directory):
    catalog = run(binary, "inspecionar", "--dados", directory, "--pagina", "1")
    root = int(re.search(r"\('indice', 'estoque_ficha', 'estoque', (\d+),", catalog).group(1))

    def walk(number, low, high):
        node = read_page(binary, directory, number)
        node["low"], node["high"] = low, high
        node["children"] = []
        if node["level"] == 0:
            node["keys"] = [word for word, _ in node["cells"]]
            return node
        bounds = [low] + [word for word, _ in node["cells"][1:]] + [high]
        for position, (_, child) in enumerate(node["cells"]):
            node["children"].append(walk(child, bounds[position], bounds[position + 1]))
        node["keys"] = [key for child in node["children"] for key in child["keys"]]
        return node

    return walk(root, "", "")


def all_nodes(node):
    yield node
    for child in node["children"]:
        yield from all_nodes(child)


def path_to(node, key):
    path = [node]
    while node["children"]:
        node = next(c for c in node["children"] if c["high"] == "" or key < c["high"])
        path.append(node)
    return path


def pages_of(tree, level):
    return [node for node in all_nodes(tree) if node["level"] == level]


def row(node, position, key):
    """Uma linha da folha: no nó interno, o limite de baixo e a página filha; na folha, a chave."""
    word, child = node["cells"][position]
    if child is None:
        return f"<li{' class=read' if word == key else ''}>{word}</li>"
    follows = node["cells"][position + 1][0] if position + 1 < len(node["cells"]) else node["high"]
    is_read = key is not None and word <= key and (follows == "" or key < follows)
    limit = f"&gt;= {word}" if word else "menor chave"
    return (
        f"<li{' class=read' if is_read else ''} data-child={child}>{limit} <span>p. {child}</span></li>"
    )


def draw_level(tree, read, key):
    """Um nível inteiro da árvore como formulário contínuo: as páginas na ordem das chaves."""
    lines, sheets, feed = 0, [], None
    for node in pages_of(tree, read["level"]):
        items = [f'<li class="edge">página {node["page"]}</li>']
        lines += 1
        for position in range(len(node["cells"])):
            items.append(row(node, position, key if node is read else None))
            if "class=read" in items[-1]:
                feed = lines
            lines += 1
        sheets.append(
            f'<ol class="page" data-page="{node["page"]}" data-fill="{round(100 * node["fill"])}">'
            + "".join(items)
            + "</ol>"
        )
    noun = "chaves" if read["level"] == 0 else "filhos"
    return "\n".join(
        [
            '<div class="level" data-state="read">',
            f'<p class="label"><b>{LEVELS[read["level"]]}</b> <span class="number">p. {read["page"]}</span>'
            f'<small>{len(read["cells"])} {noun}, {round(100 * read["fill"])}% ocupada</small>'
            f'<i class="gauge" style="--fill: {round(100 * read["fill"])}%"></i></p>',
            f'<div class="window" aria-hidden="true"><div class="roll" style="--feed: {feed}">',
            *sheets,
            "</div></div>",
            "</div>",
        ]
    )


def draw_bars(tree, leaf):
    """As folhas em miniatura: largura pela quantidade de chaves, altura cheia pela ocupação."""
    return "".join(
        f'<i{" class=read" if node is leaf else ""} style="--keys: {len(node["cells"])}; '
        f'--fill: {round(100 * node["fill"])}%"></i>'
        for node in pages_of(tree, 0)
    )


def replace(text, name, content, separator="\n"):
    pattern = re.compile(f"(<!-- {name}:start -->).*?(<!-- {name}:end -->)", re.S)
    text, count = pattern.subn(lambda m: separator.join((m[1], content, m[2])), text)
    assert count == 1, f"faltam os marcadores de {name} em {PAGE}"
    return text


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else "target/release/pagebase"
    binary = str(Path(binary).resolve())
    with tempfile.TemporaryDirectory(prefix="pagebase-pages-") as directory:
        build_database(binary, directory)
        tree = read_tree(binary, directory)
        key = token(SHOWN_PIECE)
        query = f"SELECT id FROM estoque WHERE ficha BETWEEN '{key} ' AND '{key}!'"
        plan = run(binary, "sql", "--dados", directory, "-c", f"EXPLAIN {query}")
        assert "pelo índice estoque_ficha" in plan, plan
        assert f" {SHOWN_PIECE}\n" in run(binary, "sql", "--dados", directory, "-c", query)

    assert tree["level"] == 2, f"a página mostra três níveis e a árvore tem {tree['level'] + 1}"
    assert tree["keys"] == sorted(token(piece) for piece in range(1, ROWS + 1))
    for piece in range(1, ROWS + 1):
        assert token(piece) in path_to(tree, token(piece))[-1]["keys"], token(piece)

    path = path_to(tree, key)
    pages = sum(1 for _ in all_nodes(tree))
    text = PAGE.read_text()
    assert f"'{key} '" in text, f"a consulta escrita na página não procura {key}"
    position = tree["keys"].index(key) + 1
    assert f'max="{ROWS}" value="{position}"' in text, f"o controle deve começar em {position}"
    text = replace(text, "levels", "\n".join(draw_level(tree, node, key) for node in path))
    text = replace(text, "bars", draw_bars(tree, path[-1]))
    numbers = ", ".join(str(node["page"]) for node in path)
    text = replace(text, "total", f"Páginas lidas: {numbers}. São {len(path)}, de {pages} do índice.", "")
    PAGE.write_text(text)
    print(f"{PAGE.name}: {pages} páginas, {ROWS} chaves, posição {position}, caminho {numbers}")


if __name__ == "__main__":
    main()
