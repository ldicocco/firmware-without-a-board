"""PDF generation for the book (called from tools/build_book.py; adapted from
*Bevy Beyond Games*).

Pipeline:
    book/src/NN-x.md --(expand includes)--> book/.build/NN-x.md
                     --(pandoc + tools/pandoc/filters.lua)--> book/.build/NN-x.typ
and the whole book is assembled from those Typst fragments (typst +
tools/typst/book.typ) into book/Firmware-Without-a-Board.pdf, the only PDF that is
kept. A single chapter can be typeset on its own as a preview, into
book/.build/NN-x.pdf (ignored by git).
"""

from __future__ import annotations

import datetime
import re
import shutil
import subprocess
import sys
from pathlib import Path

import build_book as bb
import book
from book import ROOT, TOOLS, Book

# Typst resolves paths that start with "/" against `--root` (the repository), so the
# generated files import the template the same way at any depth.
TEMPLATE_IMPORT = '#import "/tools/typst/book.typ": *'
FRAGMENT_IMPORT = '#import "/tools/typst/book.typ": callout, learn-box\n'
FILTER = TOOLS / "pandoc" / "filters.lua"


def run(cmd: list[str], cwd: Path | None = None) -> None:
    res = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    if res.returncode != 0:
        sys.stderr.write(res.stdout + res.stderr)
        raise SystemExit(f"command failed: {' '.join(cmd)}")
    if res.stderr.strip():
        # typst/pandoc warnings: show them, they usually point at real problems
        sys.stderr.write(res.stderr)


def to_typst(build: Path, src_md: Path, stem: str) -> Path:
    """Convert one Markdown source, its `{{#include}}` directives expanded, into a Typst
    fragment in `build`."""
    text = bb.normalize_fences(bb.expand_includes(src_md, src_md.read_text()))
    md = build / f"{stem}.md"
    md.write_text(text)
    typ = build / f"{stem}.typ"
    run(
        [
            "pandoc",
            "-f", "gfm",
            "-t", "typst",
            "--wrap=preserve",
            "--lua-filter", str(FILTER),
            "-M", f"idprefix={stem}-",
            md.name,
            "-o", typ.name,
        ],
        cwd=build,
    )
    # Fragments are `#include`d, and included files do not see the importer's
    # definitions: give each fragment access to the template's blocks.
    body = fix_table_alignment(typ.read_text())
    typ.write_text(FRAGMENT_IMPORT + body)
    return typ


def fix_table_alignment(typst: str) -> str:
    """Vertically center table cells (pandoc only sets horizontal alignment)."""

    def fix(m: re.Match) -> str:
        items = [x.strip() for x in m.group(1).split(",") if x.strip()]
        items = [("left" if x == "auto" else x) + " + horizon" for x in items]
        return "align: (" + ", ".join(items) + ",)"

    return re.sub(r"align: \(((?:auto|left|center|right|,)+)\)", fix, typst)


def compile_typst(main: Path, pdf: Path) -> None:
    fonts = [arg for path in book.font_paths() for arg in ("--font-path", str(path))]
    run(["typst", "compile", "--root", str(ROOT), *fonts, str(main), str(pdf)])


def split_part_title(title: str) -> tuple[str, str]:
    for sep in (" — ", " - ", ": "):
        if sep in title:
            a, b = title.split(sep, 1)
            return a.strip(), b.strip()
    return title.strip(), ""


def typst_str(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def chapter_number(entry: bb.Entry) -> int:
    """A chapter's number, an appendix's position (A is 1), 1 for the front matter."""
    if entry.kind == "chapter":
        return int(entry.label)
    if entry.kind == "appendix":
        return ord(entry.label) - ord("A") + 1
    return 1


def chapter_main(vol: Book, entry: bb.Entry, typ: Path) -> Path:
    kind = entry.kind if entry.kind in ("chapter", "appendix") else "front"
    number = chapter_number(entry)
    main = vol.build / f"{typ.stem}.main.typ"
    main.write_text(
        f"{TEMPLATE_IMPORT}\n"
        f'#show: chapter-doc.with(kind: "{kind}", number: {number})\n'
        f'#include "{typ.name}"\n'
    )
    return main


def about_page(date: str) -> str:
    return f"""
#page(header: none, footer: none)[
#set text(size: 9pt, fill: muted)
#set par(justify: false)
#v(1fr)
*#book-title* --- #book-subtitle

Copyright © 2026 #book-author

First edition, {date}. This book targets *esp-hal 1.3.0* with *esp-rtos 0.5.0* and
Embassy, on the ESP32-S3 (Espressif's Rust toolchain 1.100.0.0) and the ESP32-S31
(Rust 1.100 or newer, edition 2024), and runs every program in the esp32sim emulator,
release 0.5.0.

Every program shown in this book is part of the accompanying Cargo workspaces in the
`code/` directory of the book's repository, and was compiled and run, in the emulator
or on the board named with its output, while the book was produced. Code excerpts are
included verbatim from those source files.

The text of this book, its diagrams and its screen captures are licensed under the
Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International License
(CC BY-NC-SA 4.0). The example code, including the excerpts shown in the book, is
available under the MIT license or the Apache License, Version 2.0, at your option.
The bundled fonts (Fira Sans, Fira Mono, Mona Sans) are licensed under the SIL Open
Font License 1.1.

ESP32 is a trademark of Espressif Systems. esp32sim, esp-hal, Embassy and LVGL are
independent open-source projects; this book is not affiliated with or endorsed by
them or by Espressif.
#v(1cm)
]
"""


def book_main(vol: Book, entries: list[bb.Entry], typs: dict[str, Path]) -> Path:
    date = datetime.date.today().strftime("%B %Y")
    lines = [
        TEMPLATE_IMPORT,
        "#show: book-doc",
        f"#title-page(right: [First edition · {date}])",
        about_page(date),
        "#toc()",
        "#set page(numbering: \"i\")",
    ]
    main_matter_started = False
    mode = None
    for e in entries:
        if e.kind == "part":
            if not main_matter_started:
                lines.append('#set page(numbering: "1")')
                lines.append("#counter(page).update(1)")
                main_matter_started = True
            label, title = split_part_title(e.title)
            intro = "[]"
            if e.part_intro and (vol.src / e.part_intro).exists():
                stem = Path(e.part_intro).stem
                if stem in typs:
                    intro = f'include "{typs[stem].name}"'
            lines.append(f"#part-page({typst_str(label)}, {typst_str(title)}, {intro})")
            continue
        stem = Path(e.file).stem
        if stem not in typs:
            lines.append(f"// missing: {e.file}")
            continue
        if e.kind == "preface":
            if mode != "front":
                lines.append("#set heading(numbering: none)")
                mode = "front"
        elif e.kind == "chapter":
            if mode != "chapter":
                lines.append("#set heading(numbering: chapter-numbering, supplement: [Chapter])")
                mode = "chapter"
            lines.append(f"#start-chapter({chapter_number(e)})")
        elif e.kind == "appendix":
            if mode != "appendix":
                lines.append("#set heading(numbering: appendix-numbering, supplement: [Appendix])")
                mode = "appendix"
            lines.append(f"#start-chapter({chapter_number(e)})")
        lines.append(f'#include "{typs[stem].name}"')
    main = vol.build / "book.main.typ"
    main.write_text("\n".join(lines) + "\n")
    return main


def build(vol: Book, entries: list[bb.Entry], only: str | None = None) -> int:
    """Build the book's PDF or, with `only`, a preview of the matching chapters."""
    for tool in ("pandoc", "typst"):
        if not shutil.which(tool):
            raise SystemExit(f"{tool} is required")
    if not any(bb.written(vol, e) for e in entries if e.kind != "part"):
        print("no chapters written yet, no PDF to build")
        return 0
    bb.cmd_diagrams(vol)
    vol.build.mkdir(parents=True, exist_ok=True)

    typs: dict[str, Path] = {}
    # Part introductions (optional files book/src/part-*.md).
    for e in entries:
        if e.kind == "part" and e.part_intro and (vol.src / e.part_intro).exists():
            stem = Path(e.part_intro).stem
            typs[stem] = to_typst(vol.build, vol.src / e.part_intro, stem)

    previews = 0
    for e in entries:
        if e.kind == "part" or not bb.written(vol, e):
            continue
        stem = Path(e.file).stem
        if only is not None and not stem.startswith(only):
            continue
        typs[stem] = to_typst(vol.build, vol.src / e.file, stem)
        if only is not None:
            pdf = vol.build / f"{stem}.pdf"
            compile_typst(chapter_main(vol, e, typs[stem]), pdf)
            previews += 1
            print(f"preview: {pdf.relative_to(ROOT)}")
    if only is not None:
        if not previews:
            print(f"no written chapter starts with '{only}'")
        return 0 if previews else 1
    compile_typst(book_main(vol, entries, typs), vol.pdf)
    print(f"pdf: {vol.pdf.relative_to(ROOT)}")
    return 0
