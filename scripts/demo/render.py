#!/usr/bin/env python3
"""Desenha a gravação do terminal como listagem em formulário contínuo e tira os prints do vídeo.

    render.py SAIDA.cast PASTA    # grava demo.mp4 e print-{prompt,queda,recuperacao}.png, e os mesmos com -escuro

Precisa do ffmpeg com o filtro `ass` (libass) e, no macOS, usa a fonte Menlo do sistema.
"""
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

# As telas que viram print, no último estado antes da limpeza seguinte. A quarta fica só no vídeo.
PRINTS = {0: "prompt", 1: "queda", 2: "recuperacao"}
# A tela da queda só tem dez linhas: o resto do papel sai do print. A altura está também em site/index.html.
PRINT_HEIGHTS = {"queda": 336}
PROMPTS = ("$ ", "pagebase> ", "     ...> ")
# As cores são as de site/style.css, nos dois temas.
THEMES = {
    "": {
        "paper": "fcfdfa", "band": "dcefdd", "hole": "cbd8cd", "edge": "9aac9e",
        "text": "0f1920", "command": "125a2e", "comment": "475a4f",
    },
    "-escuro": {
        "paper": "0c130f", "band": "15251a", "hole": "050806", "edge": "3d5243",
        "text": "e6f0e6", "command": "a8dfb0", "comment": "a5b9a9",
    },
}
WIDTH, HEIGHT, LINE, TOP, LEFT = 1280, 840, 28, 28, 56
# Faixa de três linhas, como no papel de verdade.
BAND_HEIGHT = 3 * LINE
ESCAPE = re.compile(r"\x1b\[([0-9;]*)([A-Za-z])|(.)", re.DOTALL)

HEADER = f"""[Script Info]
ScriptType: v4.00+
PlayResX: {WIDTH}
PlayResY: {HEIGHT}
WrapStyle: 2

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: listagem,Menlo,24,&H00000000,&H00000000,&H00000000,&H00000000,0,0,0,0,100,100,0.01,0,1,0,0,7,0,0,0,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"""


def bands(theme):
    """Filtro do ffmpeg com as faixas do papel."""
    boxes = [
        f"drawbox=x=0:y={top}:w=iw:h={BAND_HEIGHT}:color=0x{theme['band']}:t=fill"
        for top in range(0, HEIGHT, 2 * BAND_HEIGHT)
    ]
    return ",".join(boxes)


def holes(theme):
    """Os furos da margem como desenho vetorial do ASS, por baixo do texto."""
    circle = "m 0 -9 b 5 -9 9 -5 9 0 b 9 5 5 9 0 9 b -5 9 -9 5 -9 0 b -9 -5 -5 -9 0 -9"
    colors = f"\\1c&H{bgr(theme['hole'])}&\\3c&H{bgr(theme['edge'])}&\\bord1.5"
    return [
        f"Dialogue: 0,0:00:00.00,9:00:00.00,listagem,,0,0,0,,{{\\an7\\pos({x},{y}){colors}\\p1}}{circle}"
        for x in (24, WIDTH - 24)
        for y in range(BAND_HEIGHT // 4, HEIGHT, BAND_HEIGHT // 2)
    ]


def bgr(color):
    """O ASS escreve as cores ao contrário."""
    return f"{color[4:6]}{color[2:4]}{color[0:2]}".upper()


def screens(cast):
    """Devolve [(instante, linhas visíveis)] e o instante em que cada tela terminou."""
    header, *events = [json.loads(line) for line in cast.read_text(encoding="utf-8").splitlines()]
    columns, rows = header["width"], header["height"]
    lines, column = [""], 0
    frames, ends = [], []
    for instant, _, data in events:
        for found in ESCAPE.finditer(data):
            _, final, character = found.groups()
            if final == "J":
                frames.append((instant, lines[-rows:]))
                ends.append(instant)
                lines, column = [""], 0
            if final or character == "\x07":
                continue
            if character == "\r":
                column = 0
            elif character == "\n":
                lines.append("")
            elif character == "\t":
                column = (column // 8 + 1) * 8
            else:
                if column >= columns:
                    lines.append("")
                    column = 0
                lines[-1] = lines[-1][:column].ljust(column) + character + lines[-1][column + 1:]
                column += 1
        frames.append((instant, lines[-rows:]))
    ends.append(events[-1][0])
    return frames, ends


def timestamp(seconds):
    return f"{int(seconds // 3600)}:{int(seconds // 60) % 60:02}:{seconds % 60:05.2f}"


def styled(line, theme):
    prompt = next((prompt for prompt in PROMPTS if line.startswith(prompt)), "")
    color = theme["comment" if line.startswith("# ") else "command" if prompt else "text"]
    weight = 1 if prompt else 0
    text = line.replace("\\", "\\\u2060").replace("{", "\\{").replace("}", "\\}").replace(" ", "\\h")
    return f"\\c&H{bgr(color)}&\\b{weight}}}{text}"


def render(cast, output, suffix, theme):
    frames, ends = screens(cast)
    duration = frames[-1][0] + 2.5
    events = []
    # Cada linha é um evento só, do instante em que aparece até mudar: a posição não depende da fonte.
    shown = {}
    for start, lines in [*frames, (duration, [])]:
        for row in range(max(len(lines), len(shown) and max(shown) + 1)):
            line = lines[row] if row < len(lines) else ""
            since, previous = shown.get(row, (start, ""))
            if line == previous:
                continue
            if previous and timestamp(since) != timestamp(start):
                position = f"{{\\pos({LEFT},{TOP + row * LINE})"
                events.append(
                    f"Dialogue: 1,{timestamp(since)},{timestamp(start)},listagem,,0,0,0,,{position}{styled(previous, theme)}"
                )
            shown[row] = (start, line)

    output.mkdir(parents=True, exist_ok=True)
    video = (output / f"demo{suffix}.mp4").resolve()
    ffmpeg = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y"]
    with tempfile.TemporaryDirectory(prefix="pagebase-", dir="/tmp") as work:
        Path(work, "demo.ass").write_text(HEADER + "\n".join([*holes(theme), *events]) + "\n", encoding="utf-8")
        source = f"color=c=0x{theme['paper']}:s={WIDTH}x{HEIGHT}:r=15:d={duration:.2f}"
        subprocess.run(
            [*ffmpeg, "-f", "lavfi", "-i", source, "-vf", f"{bands(theme)},ass=demo.ass", "-c:v", "libx264",
             "-threads", "2", "-crf", "26", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(video)],
            cwd=work, check=True)
    for screen, name in PRINTS.items():
        subprocess.run(
            [*ffmpeg, "-ss", f"{ends[screen] - 0.2:.2f}", "-i", str(video), "-frames:v", "1",
             "-vf", f"crop=iw:{PRINT_HEIGHTS.get(name, HEIGHT)}:0:0",
             str(output / f"print-{name}{suffix}.png")],
            check=True)
    print(f"{video.name}: {duration:.1f} s, {len(events)} linhas; prints: {', '.join(PRINTS.values())}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    for suffix, theme in THEMES.items():
        render(Path(sys.argv[1]), Path(sys.argv[2]), suffix, theme)
