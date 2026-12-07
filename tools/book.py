"""The book, and where it keeps its files.

Adapted from *Bevy Beyond Games*' `tools/volumes.py`, for a single book:

    README.md                   the book's page: its contents (generated) and how to run it
    book/src/                   chapter sources (sketches until written), part pages, SUMMARY.md
    book/chapters/              generated: one .md per chapter, code included
    book/diagrams/              Graphviz sources of the diagrams
    book/images/                rendered diagrams; images/screens/ the displays captured in esp32sim
    book/fonts/                 fonts for the PDF (SIL Open Font License)
    book/Firmware-Without-a-Board.pdf   generated: the whole book
    code/firmware/              the firmware workspace, both chips (tools/fw.py)
    code/host/                  the host workspace: harness, board models, tests
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOOLS = ROOT / "tools"

# Also in tools/typst/book.typ, which typesets them.
TITLE = "Firmware Without a Board"
SUBTITLE = "Embedded Rust with Embassy on the ESP32-S3 and ESP32-S31"
AUTHOR = "Luciano Di Cocco"


class Book:
    name = TITLE
    dir = ROOT
    readme = ROOT / "README.md"
    book = ROOT / "book"
    src = book / "src"
    chapters = book / "chapters"
    images = book / "images"
    screens = images / "screens"
    diagrams = book / "diagrams"
    fonts = book / "fonts"
    build = book / ".build"
    pdf = book / "Firmware-Without-a-Board.pdf"
    code = ROOT / "code"
    firmware = code / "firmware"
    host = code / "host"


BOOK = Book()


def font_paths() -> list[Path]:
    """The bundled fonts, for Typst's `--font-path`."""
    return [BOOK.fonts] if BOOK.fonts.is_dir() else []
