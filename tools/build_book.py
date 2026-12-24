#!/usr/bin/env python3
"""Build tool for the book (adapted from *Bevy Beyond Games*).

Sub-commands
    check [FILES...]   validate includes, anchors and image links (default: every book/src file)
    md                 expand includes -> book/chapters/NN-slug.md (numbered titles)
    diagrams           render book/diagrams/*.dot -> book/images/*.svg
    pdf [--only SLUG]  the whole book's PDF (pandoc -> Typst); with --only, a preview of
                       one chapter in book/.build/ instead (not kept)
    all                diagrams + md + readme + pdf
    readme             refresh the contents in README.md

Markdown sources live in book/src and use mdBook-style includes:
    {{#include ../../code/firmware/ch05-embassy/src/bin/ch05_tasks.rs:anchor}}
    {{#include ../../code/firmware/ch05-embassy/src/bin/ch05_tasks.rs}}
    {{#include ../../code/firmware/ch05-embassy/src/bin/ch05_tasks.rs:10:20}}
Anchors are delimited by `// ANCHOR: name` and `// ANCHOR_END: name` lines (or `#`,
`--`, `/*` and `(*` comments). SUMMARY.md lists every planned chapter; a chapter whose
source does not exist yet is skipped by the build and shown as planned in the README.
A chapter that is still a sketch is built like any other: it says so on its first lines.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import textwrap
from dataclasses import dataclass
from pathlib import Path

from book import BOOK, ROOT, Book

INCLUDE_RE = re.compile(r"\{\{#include\s+([^}\s]+)\s*\}\}")
ANCHOR_RE = re.compile(r"^\s*(?://|#|--|/\*|\(\*)\s*ANCHOR(_END)?:\s*([A-Za-z0-9_\-]+)")
HARNESS_RE = re.compile(r"^\s*//\s*harness:")
IMAGE_RE = re.compile(r"!\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
FENCE_RE = re.compile(r"^(\s*)(`{3,}|~{3,})(.*)$")


# --------------------------------------------------------------------------------------
# Book structure
# --------------------------------------------------------------------------------------

@dataclass
class Entry:
    kind: str          # "preface" | "chapter" | "appendix" | "part"
    file: str | None   # source file name in book/src (None for parts)
    title: str         # part title, or fallback chapter title
    label: str = ""    # "1", "2", ..., "A", "B", ...
    part_intro: str | None = None  # source file for a part introduction page


def read_summary(vol: Book) -> list[Entry]:
    """Parse the book's SUMMARY.md (mdBook format) into an ordered list of entries."""
    summary = vol.src / "SUMMARY.md"
    if not summary.exists():
        return []
    entries: list[Entry] = []
    chapter_no = 0
    appendix_no = 0
    in_appendix = False
    for raw in summary.read_text().splitlines():
        line = raw.strip()
        if not line or line == "# Summary":
            continue
        m_part = re.match(r"^#\s+(.*)$", line)
        if m_part:
            title = m_part.group(1).strip()
            in_appendix = title.lower().startswith("appendi")
            entries.append(Entry("part", None, title))
            continue
        m_link = re.match(r"^(?:[-*]\s+)?\[(.*?)\]\((.*?)\)\s*$", line)
        if not m_link:
            continue
        title, file = m_link.group(1), m_link.group(2)
        if file.startswith("part-"):
            # Part introduction text attached to the preceding part heading.
            if entries and entries[-1].kind == "part":
                entries[-1].part_intro = file
            continue
        if not line.startswith(("-", "*")):
            entries.append(Entry("preface", file, title))
        elif in_appendix:
            label = chr(ord("A") + appendix_no)
            appendix_no += 1
            entries.append(Entry("appendix", file, title, label))
        else:
            chapter_no += 1
            entries.append(Entry("chapter", file, title, str(chapter_no)))
    return entries


def written(vol: Book, entry: Entry) -> bool:
    return entry.file is not None and (vol.src / entry.file).exists()


# --------------------------------------------------------------------------------------
# Include expansion
# --------------------------------------------------------------------------------------

class IncludeError(Exception):
    pass


def include_target(md_path: Path, spec: str) -> tuple[Path, str | None]:
    """The file and the selector (anchor or line range, if any) of an include's
    `path[:selector]`, with the path taken from the Markdown file's folder."""
    file_part, colon, selector = spec.partition(":")
    return (md_path.parent / file_part).resolve(), selector if colon else None


def extract(path: Path, selector: str | None) -> str:
    if not path.exists():
        raise IncludeError(f"included file not found: {path}")
    lines = path.read_text().splitlines()
    if selector is None:
        body = lines
    elif re.fullmatch(r"\d*:\d*", selector):
        a, b = selector.split(":")
        start = int(a) - 1 if a else 0
        end = int(b) if b else len(lines)
        body = lines[start:end]
    elif re.fullmatch(r"\d+", selector):
        body = lines[int(selector) - 1:]
    else:
        body, inside, found = [], False, False
        for ln in lines:
            m = ANCHOR_RE.match(ln)
            if m and m.group(2) == selector:
                if m.group(1):  # END
                    inside = False
                else:
                    inside, found = True, True
                continue
            if inside:
                body.append(ln)
        if not found:
            raise IncludeError(f"anchor '{selector}' not found in {path}")
        if inside:
            raise IncludeError(f"anchor '{selector}' has no ANCHOR_END in {path}")
    body = [ln for ln in body if not ANCHOR_RE.match(ln) and not HARNESS_RE.match(ln)]
    # Trim leading/trailing blank lines, then dedent.
    while body and not body[0].strip():
        body.pop(0)
    while body and not body[-1].strip():
        body.pop()
    return textwrap.dedent("\n".join(body))


def expand_includes(md_path: Path, text: str) -> str:
    def repl(m: re.Match) -> str:
        code = extract(*include_target(md_path, m.group(1)))
        # A directive indented inside a list item: indent every included line
        # like the directive, or the fence ends after the first line.
        line_start = text.rfind("\n", 0, m.start()) + 1
        indent = text[line_start : m.start()]
        if indent and not indent.strip():
            code = "\n".join(
                (indent + line) if line.strip() and i else line
                for i, line in enumerate(code.split("\n"))
            )
        return code

    return INCLUDE_RE.sub(repl, text)


def normalize_fences(text: str) -> str:
    """`rust,ignore` / `rust,no_run` -> `rust`; `wesl` -> `wgsl` (for highlighters)."""
    out = []
    for ln in text.splitlines():
        m = FENCE_RE.match(ln)
        if m and m.group(3).strip():
            info = m.group(3).strip()
            lang = info.split(",")[0].split()[0]
            if lang == "wesl":
                lang = "wgsl"
            if lang in ("console", "shell", "bash", "zsh"):
                lang = "sh"
            ln = f"{m.group(1)}{m.group(2)}{lang}"
        out.append(ln)
    return "\n".join(out) + ("\n" if text.endswith("\n") else "")


# --------------------------------------------------------------------------------------
# check
# --------------------------------------------------------------------------------------

def check_file(vol: Book, md: Path) -> list[str]:
    errors: list[str] = []
    name = md.relative_to(ROOT)
    text = md.read_text()
    for m in INCLUDE_RE.finditer(text):
        spec = m.group(1)
        try:
            content = extract(*include_target(md, spec))
            if not content.strip():
                errors.append(f"{name}: include '{spec}' is empty")
        except IncludeError as e:
            errors.append(f"{name}: {e}")
    for m in IMAGE_RE.finditer(text):
        ref = m.group(1)
        if re.match(r"^[a-z]+://", ref):
            continue
        p = (md.parent / ref).resolve()
        if not p.exists():
            dot = vol.diagrams / (p.stem + ".dot")
            if p.suffix == ".svg" and dot.exists():
                continue  # rendered at build time
            errors.append(f"{name}: image not found: {ref}")
    # Unbalanced fences
    fences = sum(1 for ln in text.splitlines() if FENCE_RE.match(ln))
    if fences % 2:
        errors.append(f"{name}: odd number of code fences ({fences})")
    if not re.search(r"^# ", text, re.M):
        errors.append(f"{name}: missing H1 title")
    if len(re.findall(r"^# ", strip_code(text), re.M)) > 1:
        errors.append(f"{name}: more than one H1 heading")
    return errors


def strip_code(text: str) -> str:
    out, inside = [], False
    for ln in text.splitlines():
        if FENCE_RE.match(ln):
            inside = not inside
            continue
        if not inside:
            out.append(ln)
    return "\n".join(out)


def cmd_check(files: list[str]) -> int:
    paths = [Path(f).resolve() for f in files] or sorted(BOOK.src.glob("*.md"))
    errors: list[str] = []
    checked = 0
    for p in paths:
        if p.name == "SUMMARY.md" or p.name.startswith("part-"):
            continue
        errors += check_file(BOOK, p)
        checked += 1
    for e in errors:
        print("error:", e)
    print(f"checked {checked} file(s): {len(errors)} error(s)")
    return 1 if errors else 0


# --------------------------------------------------------------------------------------
# md
# --------------------------------------------------------------------------------------

def numbered_title(entry: Entry, text: str) -> str:
    def fix(m: re.Match) -> str:
        title = m.group(1).strip()
        if entry.kind == "chapter":
            return f"# Chapter {entry.label} · {title}"
        if entry.kind == "appendix":
            return f"# Appendix {entry.label} · {title}"
        return f"# {title}"

    return re.sub(r"^# (.*)$", fix, text, count=1, flags=re.M)


def render_md(vol: Book, entry: Entry) -> str:
    src = vol.src / entry.file
    text = src.read_text()
    text = expand_includes(src, text)
    text = normalize_fences(text)
    return numbered_title(entry, text)


def cmd_md(vol: Book) -> int:
    n = 0
    for e in read_summary(vol):
        if e.kind == "part" or not written(vol, e):
            continue
        vol.chapters.mkdir(parents=True, exist_ok=True)
        (vol.chapters / Path(e.file).name).write_text(render_md(vol, e))
        n += 1
    print(f"wrote {n} chapter file(s) to {vol.chapters.relative_to(ROOT)}")
    return 0


# --------------------------------------------------------------------------------------
# diagrams
# --------------------------------------------------------------------------------------

def cmd_diagrams(vol: Book) -> int:
    n = 0
    for dot in sorted(vol.diagrams.glob("*.dot")):
        vol.images.mkdir(parents=True, exist_ok=True)
        svg = vol.images / (dot.stem + ".svg")
        if svg.exists() and svg.stat().st_mtime >= dot.stat().st_mtime:
            continue
        subprocess.run(["dot", "-Tsvg", str(dot), "-o", str(svg)], check=True)
        n += 1
    print(f"rendered {n} diagram(s)")
    return 0


# --------------------------------------------------------------------------------------
# readme
# --------------------------------------------------------------------------------------

TOC_START, TOC_END = "<!-- toc:start -->", "<!-- toc:end -->"


def replace_block(path: Path, start: str, end: str, lines: list[str]) -> None:
    block = start + "\n" + "\n".join(lines).strip("\n") + "\n" + end
    text = path.read_text()
    a, b = text.index(start), text.index(end) + len(end)
    path.write_text(text[:a] + block + text[b:])


def book_toc(vol: Book) -> list[str]:
    """The book's contents, with links relative to README.md."""
    lines = []
    for e in read_summary(vol):
        if e.kind == "part":
            lines.append(f"\n**{e.title}**\n")
            lines.append("| | Chapter |")
            lines.append("|---|---|")
            continue
        md = f"book/chapters/{Path(e.file).name}"
        title = f"[{e.title}]({md})" if written(vol, e) else f"{e.title} (planned)"
        if e.kind == "preface":
            lines.append(f"{title}\n")
        else:
            lines.append(f"| {e.label} | {title} |")
    return lines


def cmd_readme() -> int:
    replace_block(BOOK.readme, TOC_START, TOC_END, book_toc(BOOK))
    print("updated README.md")
    return 0


# --------------------------------------------------------------------------------------
# main
# --------------------------------------------------------------------------------------

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("check")
    c.add_argument("files", nargs="*")
    sub.add_parser("md")
    sub.add_parser("diagrams")
    p = sub.add_parser("pdf")
    p.add_argument("--only", help="preview only the chapter whose file name starts with this")
    sub.add_parser("all")
    sub.add_parser("readme")
    a = ap.parse_args()
    match a.cmd:
        case "readme":
            return cmd_readme()
        case "check":
            return cmd_check(a.files)
        case "md":
            return cmd_md(BOOK)
        case "diagrams":
            return cmd_diagrams(BOOK)
        case "pdf" | "all":
            import pdf_build  # only the PDF needs it, and it imports this module

            if a.cmd == "all":
                cmd_diagrams(BOOK)
                cmd_md(BOOK)
                cmd_readme()
                return pdf_build.build(BOOK, read_summary(BOOK))
            return pdf_build.build(BOOK, read_summary(BOOK), only=a.only)
    return 1


if __name__ == "__main__":
    sys.exit(main())
