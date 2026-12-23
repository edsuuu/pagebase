#!/usr/bin/env python3
"""Desenha a gravação do terminal em vídeo e tira os três prints do próprio vídeo.

    render.py SAIDA.cast PASTA    # grava PASTA/demo.mp4 e PASTA/print-{psql,queda,inspecionar}.png

Precisa do ffmpeg com o filtro `ass` (libass) e, no macOS, usa a fonte Menlo do sistema.
"""
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

# O último estado de cada tela, antes da limpeza seguinte, vira um print. A tela 4 fica só no vídeo.
PRINTS = ["psql", "queda", "inspecionar"]
# As cores do terminal da página, em BGR como o ASS pede.
BACKGROUND, TEXT, COMMAND, COMMENT = "0x1d150f", "DAE6EF", "3FBCF4", "94A9BB"
ESCAPE = re.compile(r"\x1b\[([0-9;]*)([A-Za-z])|(.)", re.DOTALL)

HEADER = f"""[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720
WrapStyle: 2

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: terminal,Menlo,24,&H00{TEXT},&H00{TEXT},&H00000000,&H00000000,0,0,0,0,100,100,0.01,0,1,0,0,7,20,0,24,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"""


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


def styled(line):
    color = COMMAND if line.startswith("$ ") else COMMENT if line.startswith("# ") else TEXT
    text = line.replace("\\", "\\\u2060").replace("{", "\\{").replace("}", "\\}").replace(" ", "\\h")
    # Linha vazia sem nada dentro sai com meia altura e desalinha a grade.
    return f"{{\\c&H{color}&}}{text or chr(92) + 'h'}"


def render(cast, output):
    frames, ends = screens(cast)
    duration = frames[-1][0] + 2.5
    events = []
    for index, (start, lines) in enumerate(frames):
        end = frames[index + 1][0] if index + 1 < len(frames) else duration
        if timestamp(start) != timestamp(end):
            text = "\\N".join(styled(line) for line in lines)
            events.append(f"Dialogue: 0,{timestamp(start)},{timestamp(end)},terminal,,0,0,0,,{text}")

    output.mkdir(parents=True, exist_ok=True)
    video = (output / "demo.mp4").resolve()
    ffmpeg = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y"]
    with tempfile.TemporaryDirectory(prefix="jatoba-db-", dir="/tmp") as work:
        Path(work, "demo.ass").write_text(HEADER + "\n".join(events) + "\n", encoding="utf-8")
        source = f"color=c={BACKGROUND}:s=1280x720:r=15:d={duration:.2f}"
        subprocess.run(
            [*ffmpeg, "-f", "lavfi", "-i", source, "-vf", "ass=demo.ass", "-c:v", "libx264",
             "-threads", "2", "-crf", "26", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(video)],
            cwd=work, check=True)
    for name, end in zip(PRINTS, ends):
        subprocess.run(
            [*ffmpeg, "-ss", f"{end - 0.2:.2f}", "-i", str(video), "-frames:v", "1",
             str(output / f"print-{name}.png")],
            check=True)
    print(f"{video.name}: {duration:.1f} s, {len(events)} telas; prints: {', '.join(PRINTS)}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    render(Path(sys.argv[1]), Path(sys.argv[2]))
