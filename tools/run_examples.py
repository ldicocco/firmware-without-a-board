#!/usr/bin/env python3
"""Verify every program of the book: build it for its chips and run it in esp32sim.

Adapted from *Bevy Beyond Games*' runner. Each firmware program (a `[[bin]]` of a crate in
code/firmware/) carries a directive on one of its first 15 lines:

    // harness: emulate [chips=s3,s31] [exit-on="TEXT"] [max-seconds=N] [args="..."]
                    [args-s3="..."] [args-s31="..."] [screen=NAME] [sd-card]
                    [peer=PACKAGE] [flash-file]
    // harness: build-only [chips=s3,s31] [features=NAME,...]

A program may have two harness lines with different `chips=`, to be emulated on one chip
and only built for the other.

`emulate` builds the program for each chip (tools/fw.py's toolchains), writes its flash
image, boots it in esp32sim and passes if the emulator exits with status 0 (with
`exit-on`, only when the text was printed). `screen=NAME` saves the display as
book/images/screens/NAME-<chip>.png when --screens is given (esp32sim's --tft-png).
`args` go to esp32sim on every chip, `args-s3`/`args-s31` on that chip only (such as
its board); esp32sim runs in the repository's root, so paths in them start there.
`sd-card` puts a blank FAT16 card in the S3's SD slot (Chapter 21): an image that
code/host's lab-card makes once, given as `--sd`, so each run writes to a copy of it.
`peer=PACKAGE` runs code/host's PACKAGE as a board in another process (Chapter 24): it
starts `PACKAGE SOCKET`, which listens on the Unix socket SOCKET, and gives esp32sim
`--board socket:SOCKET`. `features=NAME,...` builds with the crate's features NAME
besides the chip's (Chapter 25's `ble`). `flash-file` runs the program twice on one flash
file that starts out missing (esp32sim's `--flash-file`, Chapter 21), as two `fw.py run`
with `--flash-file` would: the first run seeds the file from the image and leaves what
the program stored, the second boots from it, and the second run's console follows the
first's in the golden file.

Golden files: when code/firmware/<crate>/golden/<bin>-<chip>.txt exists, its lines must
appear in the run's console in that order (other lines may come between them).
`--bless` writes them from the run, keeping the program's own lines (without the ROM's,
the bootloader's and the emulator's).

Usage:
    tools/run_examples.py                      # every program, every chip it names
    tools/run_examples.py --only ch05          # programs whose name starts with ch05
    tools/run_examples.py --chip s31           # one chip
    tools/run_examples.py --screens            # also refresh book/images/screens/
    tools/run_examples.py --bless              # (re)write the golden files
    tools/run_examples.py --tests              # also the host tests: the chip-independent crates,
                                               # then code/host (the harness and the emulated tests)

The ESP32-S3's builds need the Xtensa GCC on PATH (`. ~/export-esp-1.100.sh`, or
`. ~/export-esp.sh` if espup wrote its default file; Appendix A).
"""

from __future__ import annotations

import argparse
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

import fw
from book import BOOK, ROOT

HARNESS_RE = re.compile(r"^\s*//\s*harness:\s*(\S+)(.*)$")
# Console lines that are not the program's: the mask ROM, the bootloader, the emulator.
NOT_PROGRAM_RE = re.compile(
    r"^(\[emu\]|\[irq\]|\[script\]|I \(\d+\)|W \(\d+\)|E \(\d+\)|ESP-ROM|Build:|rst:|boot:|"
    r"SPIWP|mode:|SPI mode:|load:|entry |configsip|configspi:|esp32s31?: )"
)


@dataclass
class Program:
    name: str        # the [[bin]] name
    package: str
    crate: Path      # the crate's folder
    src: Path
    mode: str        # emulate | build-only
    opts: dict = field(default_factory=dict)

    @property
    def chips(self) -> list[str]:
        return self.opts.get("chips", "s3,s31").split(",")

    def golden(self, chip: str) -> Path:
        return self.crate / "golden" / f"{self.name}-{chip}.txt"


def parse_directives(path: Path) -> list[tuple[str, dict]]:
    """Every harness line among the file's first 15: one program may be emulated on one
    chip and only built for another (two lines, each with its `chips=`)."""
    directives = []
    for line in path.read_text().splitlines()[:15]:
        if m := HARNESS_RE.match(line):
            opts = dict(tok.partition("=")[::2] for tok in shlex.split(m.group(2)))
            directives.append((m.group(1), opts))
    return directives


def members() -> list[Path]:
    manifest = tomllib.loads((BOOK.firmware / "Cargo.toml").read_text())
    return [BOOK.firmware / m for m in manifest["workspace"]["members"]]


def discover() -> list[Program]:
    progs = []
    for crate in members():
        manifest = tomllib.loads((crate / "Cargo.toml").read_text())
        package = manifest["package"]["name"]
        bins = [(b["name"], crate / b.get("path", f"src/bin/{b['name']}.rs"))
                for b in manifest.get("bin", [])]
        if not bins and (crate / "src" / "main.rs").exists():
            bins = [(package, crate / "src" / "main.rs")]
        for name, src in bins:
            if src.exists():
                progs.extend(Program(name, package, crate, src, *d)
                             for d in parse_directives(src))
    return progs


def build(p: Program, chip: str) -> tuple[Path | None, str]:
    c = fw.CHIPS[chip]
    features = ",".join([chip, *filter(None, p.opts.get("features", "").split(","))])
    cmd = ["cargo", f"+{c['toolchain']}", "build", "-q", "--release", "-p", p.package,
           "--bin", p.name, "--target", c["target"], "--features", features, *c["extra"]]
    env = dict(os.environ, CARGO_TARGET_DIR=str(fw.target_dir(chip)), **fw.c_env(chip))
    res = subprocess.run(cmd, cwd=BOOK.firmware, env=env, capture_output=True, text=True)
    if res.returncode != 0:
        return None, "build failed: " + res.stderr.strip()[-300:]
    return fw.target_dir(chip) / c["target"] / "release" / p.name, ""


def image(chip: str, elf: Path, crate: str) -> tuple[Path | None, str]:
    out = fw.target_dir(chip) / "images" / f"{elf.name}-{chip}.bin"
    out.parent.mkdir(parents=True, exist_ok=True)
    espflash = fw.tool(fw.TOOLS / "bin" / "espflash", "ESPFLASH", "espflash")
    res = subprocess.run([espflash, "save-image", "--chip", fw.CHIPS[chip]["espflash_chip"],
                          "--merge", *fw.partition_table(crate), *fw.flash_size(crate),
                          str(elf), str(out)],
                         capture_output=True, text=True)
    if res.returncode != 0:
        return None, "image failed: " + (res.stdout + res.stderr).strip()[-300:]
    return out, ""


def sd_card() -> tuple[Path | None, str]:
    """The blank card image of programs with `sd-card`, made by lab-card if missing."""
    card = BOOK.firmware / "target" / "cards" / "blank.img"
    if not card.exists():
        card.parent.mkdir(parents=True, exist_ok=True)
        res = subprocess.run(["cargo", "+stable", "run", "-q", "-p", "lab-card", "--", "new",
                              str(card)], cwd=BOOK.host, capture_output=True, text=True)
        if res.returncode != 0:
            return None, "lab-card failed: " + res.stderr.strip()[-300:]
    return card, ""


# ANCHOR: peer
def start_peer(package: str, socket: Path) -> tuple[subprocess.Popen | None, str]:
    """Builds and starts code/host's `package` listening on `socket`, and waits until
    it does, since esp32sim connects to the socket as soon as it starts."""
    build = subprocess.run(["cargo", "+stable", "build", "-q", "-p", package],
                           cwd=BOOK.host, capture_output=True, text=True)
    if build.returncode != 0:
        return None, f"{package} failed to build: " + build.stderr.strip()[-300:]
    peer = subprocess.Popen(["cargo", "+stable", "run", "-q", "-p", package, "--",
                             str(socket)], cwd=BOOK.host, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, text=True)
    deadline = time.monotonic() + 30
    while not socket.exists():
        if peer.poll() is not None or time.monotonic() > deadline:
            peer.kill()
            return None, f"{package} did not listen on {socket}: " + peer.stderr.read()[-300:]
        time.sleep(0.05)
    return peer, ""
# ANCHOR_END: peer


def program_lines(console: str) -> list[str]:
    """The program's own console lines: up to the emulator's end-of-run report, without
    the lines of the mask ROM, the bootloader and the emulator."""
    lines = []
    for ln in console.splitlines():
        if ln.startswith("[emu] stop:"):
            break
        if ln.strip() and not NOT_PROGRAM_RE.match(ln):
            lines.append(ln.rstrip())
    return lines


def contains_in_order(lines: list[str], wanted: list[str]) -> str | None:
    """None if every wanted line appears in `lines` in order, else the first missing one."""
    it = iter(lines)
    for w in wanted:
        if not any(ln == w for ln in it):
            return w
    return None


def emulate(p: Program, chip: str, flash: Path, elf: Path, screens: bool, bless: bool) -> tuple[bool, str]:
    args = shlex.split(p.opts.get("args", "")) + shlex.split(p.opts.get(f"args-{chip}", ""))
    if p.opts.get("peer"):
        with tempfile.TemporaryDirectory(prefix="peer-") as folder:
            socket = Path(folder) / "board.sock"
            peer, err = start_peer(p.opts["peer"], socket)
            if peer is None:
                return False, err
            try:
                return run_emulator(p, chip, flash, elf, screens, bless,
                                    args + ["--board", f"socket:{socket}"])
            finally:
                try:
                    peer.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    peer.kill()
    return run_emulator(p, chip, flash, elf, screens, bless, args)


def run_emulator(p: Program, chip: str, flash: Path, elf: Path, screens: bool, bless: bool,
                 args: list[str]) -> tuple[bool, str]:
    esp32sim = fw.tool(fw.TOOLS / "bin" / "esp32sim", "ESP32SIM", "esp32sim")
    rom = fw.rom_dir() / fw.CHIPS[chip]["rom"]
    cmd = [esp32sim, "--chip", chip, "--boot", "rom", "--rom", str(rom),
           "--flash-image", str(flash), "--elf", str(elf), "--console", "usb", "--no-dump",
           "--max-seconds", p.opts.get("max-seconds", "10"), *fw.board_defaults(args)]
    if p.opts.get("exit-on"):
        cmd += ["--exit-on", p.opts["exit-on"]]
    if "sd-card" in p.opts:
        card, err = sd_card()
        if card is None:
            return False, err
        cmd += ["--sd", str(card)]
    if screens and p.opts.get("screen"):
        BOOK.screens.mkdir(parents=True, exist_ok=True)
        cmd += ["--tft-png", str(BOOK.screens / f"{p.opts['screen']}-{chip}.png")]
    if "flash-file" in p.opts:
        with tempfile.TemporaryDirectory(prefix="flash-") as folder:
            kept = ["--flash-file", str(Path(folder) / "flash.bin")]
            kept += fw.fresh_program(chip, flash, kept)
            lines = []
            for _ in range(2):
                ok, more = run_once(cmd + kept + args)
                if not ok:
                    return False, more[0]
                lines += more
    else:
        ok, lines = run_once(cmd + args)
        if not ok:
            return False, lines[0]
    golden = p.golden(chip)
    if bless:
        golden.parent.mkdir(parents=True, exist_ok=True)
        golden.write_text("\n".join(lines) + "\n")
        return True, f"blessed {golden.relative_to(ROOT)} ({len(lines)} lines)"
    if golden.exists():
        missing = contains_in_order(lines, golden.read_text().splitlines())
        if missing is not None:
            return False, f"golden {golden.name}: missing or out of order: {missing!r}"
        return True, f"matches {golden.name}"
    return True, " | ".join(lines[-2:])


def run_once(cmd: list[str]) -> tuple[bool, list[str]]:
    """One run of esp32sim: the program's console lines, or why it failed."""
    try:
        res = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True,
                             errors="replace", timeout=600)
    except subprocess.TimeoutExpired:
        return False, ["timed out (600 s of wall time)"]
    # With --exit-on, esp32sim may stop before the last line's newline arrives, so the
    # two streams are joined on a line break of their own.
    lines = program_lines(res.stdout + "\n" + res.stderr)
    if res.returncode != 0:
        return False, [f"esp32sim exit {res.returncode}: " + " | ".join(lines[-3:])]
    return True, lines


def check(p: Program, chip: str, screens: bool, bless: bool) -> tuple[bool, str]:
    elf, err = build(p, chip)
    if elf is None:
        return False, err
    if p.mode == "build-only":
        return True, "built"
    flash, err = image(chip, elf, p.package)
    if flash is None:
        return False, err
    return emulate(p, chip, flash, elf, screens, bless)


def host_crates() -> list[str]:
    """The firmware's chip-independent crates (those without an `s3` feature, such as the
    `*-logic` crates and drivers), which build and test on the host. Crates on LVGL
    (`oxivgl`) are left out: its C build needs a chip's GCC, or nightly on the host
    (code/desktop builds them there)."""
    packages = []
    for crate in members():
        manifest = tomllib.loads((crate / "Cargo.toml").read_text())
        on_lvgl = "oxivgl" in manifest.get("dependencies", {})
        if "s3" not in manifest.get("features", {}) and not on_lvgl:
            packages.append(manifest["package"]["name"])
    return packages


def host_tests(only: str | None) -> list[tuple[str, bool, str]]:
    """`cargo test` for the firmware's chip-independent crates on the host, then for the
    host workspace."""
    results = []
    for package in host_crates():
        if only and not package.startswith(only):
            continue
        res = subprocess.run(["cargo", "+stable", "test", "-q", "-p", package],
                             cwd=BOOK.firmware, capture_output=True, text=True)
        results.append((package, res.returncode == 0, summarize(res)))
    if not only:
        # The host workspace: the harness's own tests and every chapter's emulated
        # tests (Chapter 10), which build the firmware they boot.
        res = subprocess.run(["cargo", "+stable", "test", "-q", "--workspace"],
                             cwd=BOOK.host, capture_output=True, text=True)
        results.append(("code/host", res.returncode == 0, summarize(res)))
    return results


def summarize(res: subprocess.CompletedProcess) -> str:
    """How many tests passed and failed, over all of a `cargo test`'s test binaries."""
    passed = failed = 0
    for ln in (res.stdout + res.stderr).splitlines():
        if m := re.match(r"test result: \w+\. (\d+) passed; (\d+) failed", ln):
            passed += int(m[1])
            failed += int(m[2])
    return f"{passed} passed, {failed} failed"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--only", help="only programs whose name starts with this prefix")
    ap.add_argument("--chip", choices=list(fw.CHIPS), help="only this chip")
    ap.add_argument("--screens", action="store_true", help="refresh book/images/screens/")
    ap.add_argument("--bless", action="store_true", help="(re)write the golden files")
    ap.add_argument("--tests", action="store_true",
                    help="also the host tests: chip-independent crates, then code/host")
    a = ap.parse_args()

    progs = [p for p in discover() if not a.only or p.name.startswith(a.only)]
    if any("s3" in p.chips for p in progs) and a.chip != "s31" and not shutil.which(fw.XTENSA_GCC):
        print(f"note: {fw.XTENSA_GCC} is not on PATH; {fw.EXPORT_HINT}", file=sys.stderr)
    failed = passed = 0
    for p in progs:
        for chip in p.chips:
            if a.chip and chip != a.chip:
                continue
            t0 = time.time()
            ok, info = check(p, chip, a.screens, a.bless)
            failed += not ok
            passed += ok
            print(f"{'PASS' if ok else 'FAIL'}  {p.mode:<10} {chip:<3} {p.package}/{p.name:<28} "
                  f"{time.time() - t0:6.1f}s  {info[:140]}", flush=True)
    if a.tests:
        for package, ok, info in host_tests(a.only):
            failed += not ok
            passed += ok
            print(f"{'PASS' if ok else 'FAIL'}  tests      host {package:<32} {info}", flush=True)
    print(f"\n{passed} passed, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
