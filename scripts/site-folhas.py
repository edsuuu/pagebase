#!/usr/bin/env python3
"""Desenha em site/index.html os anéis da figura, a partir de um índice de verdade.

Cria um banco temporário com o binário do jatoba, lê as páginas do índice com `jatoba inspecionar` e
reescreve o que está entre os marcadores da página. Rode da raiz do projeto, depois de compilar:

    python3 scripts/site-aneis.py [caminho/do/jatoba]
"""
import html
import math
import random
import re
import subprocess
import sys
import tempfile
from pathlib import Path

SPECIES = ["angico", "cedro", "cumaru", "ipe", "jatoba", "peroba", "sucupira"]
ROWS = 900
SHOWN_PIECE = 421
PAGE = Path(__file__).resolve().parent.parent / "site" / "index.html"
NOTES = [
    "tabua serrada no lote sete, secagem ao ar livre",
    "viga lavrada a mao, sem rachadura aparente",
    "prancha com veio reto, guardada no galpao dois",
    "peca reservada para restaurar um assoalho antigo",
    "sobra de poda urbana, aproveitada na marcenaria",
    "ripa aplainada, umidade conferida na entrada",
]
# Raio de dentro e de fora de cada anel, da raiz (centro) para as folhas.
RINGS = [(0, 96), (108, 240), (252, 468)]


def token(piece):
    return f"{SPECIES[piece % len(SPECIES)]}-{piece:04d}"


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
        "CREATE TABLE madeira (id INTEGER PRIMARY KEY, ficha TEXT);",
        "CREATE INDEX madeira_ficha ON madeira (ficha);",
        "BEGIN;",
    ]
    for piece in pieces:
        note = "; ".join(chance.sample(NOTES, 3))
        lines.append(f"INSERT INTO madeira VALUES ({piece}, '{token(piece)} {note}');")
    lines.append("COMMIT;")
    run(binary, "sql", "--dados", directory, text="\n".join(lines))
    # Abrir de novo copia o WAL para jatoba.db, de onde `inspecionar --pagina` lê.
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
    root = int(re.search(r"\('indice', 'madeira_ficha', 'madeira', (\d+),", catalog).group(1))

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


def grain(angle):
    """Ondulação do tronco: a mesma em todos os anéis, para eles não se cruzarem."""
    return (
        1
        + 0.020 * math.sin(2 * angle + 0.7)
        + 0.012 * math.sin(5 * angle + 2.1)
        + 0.005 * math.sin(13 * angle)
    )


def point(radius, angle):
    reach = radius * grain(angle)
    return f"{500 + reach * math.sin(angle):.1f} {500 - reach * math.cos(angle):.1f}"


def sector(inner, outer, start, end):
    steps = max(2, int((end - start) / 0.04) + 1)
    angles = [start + (end - start) * i / steps for i in range(steps + 1)]
    points = [point(outer, a) for a in angles]
    if inner:
        points += [point(inner, a) for a in reversed(angles)]
    return "M" + "L".join(points) + "Z"


def draw(tree, shown):
    total = len(tree["keys"])
    depth = tree["level"]
    leaves = sum(1 for node in all_nodes(tree) if node["level"] == 0)
    inner = sum(1 for node in all_nodes(tree) if node["level"] == 1)
    lit = {node["page"] for node in shown}
    shapes = []

    def place(node, start):
        end = start + 2 * math.pi * len(node["keys"]) / total
        ring = depth - node["level"]
        low_radius, high_radius = RINGS[ring]
        outer = high_radius
        if node["level"] == 0:
            # A folha enche o setor de dentro para fora, na proporção do que a página tem ocupado.
            shapes.append(f'<path class="livre" d="{sector(low_radius, high_radius, start, end)}"/>')
            outer = low_radius + (high_radius - low_radius) * node["fill"]
        if ring == 0:
            end = start + 2 * math.pi
        classes = f"pagina n{ring}" + (" lida" if node["page"] in lit else "")
        shapes.append(
            f'<path class="{classes}" data-pagina="{node["page"]}" '
            f'data-de="{node["low"]}" data-ate="{node["high"]}" data-chaves="{len(node["cells"])}" '
            f'data-cheia="{round(100 * node["fill"])}" data-primeira="{node["keys"][0]}" '
            f'data-ultima="{node["keys"][-1]}" d="{sector(low_radius, outer, start, end)}"/>'
        )
        for child in node["children"]:
            start = place(child, start)
        return end

    place(tree, 0.0)
    bark = sector(0, 482, 0, 2 * math.pi)
    description = (
        f"Corte de tronco. No centro, a página raiz do índice; no anel do meio, {inner} páginas "
        f"internas; no anel de fora, {leaves} folhas com {total} chaves. O caminho da raiz até a "
        "folha procurada aparece em dourado."
    )
    return "\n".join(
        [
            '<svg id="aneis" viewBox="0 0 1000 1000" role="img" aria-labelledby="aneis-nome aneis-texto">',
            '<title id="aneis-nome">O índice madeira_ficha desenhado como os anéis de um tronco</title>',
            f'<desc id="aneis-texto">{html.escape(description)}</desc>',
            f'<path class="casca" d="{bark}"/>',
            *shapes,
            '<text x="500" y="492" class="rotulo">raiz</text>',
            f'<text x="500" y="534" class="rotulo numero">p. {tree["page"]}</text>',
            "</svg>",
        ]
    )


def describe(path):
    names = {2: "Raiz", 1: "Página interna", 0: "Folha"}
    items = []
    for node in path:
        keys = len(node["cells"])
        if node["level"]:
            what = f"{keys} filhos, {round(100 * node['fill'])}% ocupada"
        else:
            what = f"{keys} chaves, de {node['keys'][0]} a {node['keys'][-1]}"
        items.append(
            f"<li><b>{names[node['level']]}</b> <span class=\"numero\">p. {node['page']}</span>"
            f"<small>{what}</small></li>"
        )
    return "\n".join(items)


def replace(text, name, content):
    pattern = re.compile(f"(<!-- {name}:inicio -->).*?(<!-- {name}:fim -->)", re.S)
    text, count = pattern.subn(lambda m: f"{m[1]}\n{content}\n{m[2]}", text)
    assert count == 1, f"faltam os marcadores de {name} em {PAGE}"
    return text


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else "target/release/jatoba"
    binary = str(Path(binary).resolve())
    with tempfile.TemporaryDirectory(prefix="jatoba-aneis-") as directory:
        build_database(binary, directory)
        tree = read_tree(binary, directory)
        key = token(SHOWN_PIECE)
        query = f"SELECT id FROM madeira WHERE ficha >= '{key} ' AND ficha < '{key}!'"
        plan = run(binary, "sql", "--dados", directory, "-c", f"EXPLAIN {query}")
        assert "pelo índice madeira_ficha" in plan, plan
        assert f" {SHOWN_PIECE}\n" in run(binary, "sql", "--dados", directory, "-c", query)

    assert tree["level"] == 2, f"a figura tem três anéis e a árvore tem {tree['level'] + 1} níveis"
    assert tree["keys"] == sorted(token(piece) for piece in range(1, ROWS + 1))
    # A mesma regra que a página usa para achar o caminho, conferida para todas as peças.
    for piece in range(1, ROWS + 1):
        assert token(piece) in path_to(tree, token(piece))[-1]["keys"], token(piece)

    path = path_to(tree, key)
    pages = sum(1 for _ in all_nodes(tree))
    text = PAGE.read_text()
    assert f"ficha &gt;= '{key} '" in text, f"a consulta escrita na página não procura {key}"
    text = replace(text, "aneis", draw(tree, path))
    text = replace(text, "caminho", describe(path))
    text = replace(text, "total", f"<p class=\"nota\">{len(path)} páginas lidas, de {pages} do índice.</p>")
    PAGE.write_text(text)
    print(f"{PAGE.name}: {pages} páginas, {ROWS} chaves, caminho {[n['page'] for n in path]}")


if __name__ == "__main__":
    main()
