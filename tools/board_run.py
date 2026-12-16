#!/usr/bin/env python3
"""Run the book's programs on a board and in esp32sim, and compare the two consoles.

Appendix I tells how the book's programs were run on real boards with this tool, and
what each board showed. For every program that `tools/run_examples.py` emulates on the
chip, it builds the program, boots it in esp32sim with the program's harness arguments,
writes the same merged flash image to the board, reads the board's console until the
program's `exit-on` text or a time limit, and keeps the program's own lines of both.

Usage:
    tools/board_run.py s3 --port /dev/cu.usbmodem101            # every program
    tools/board_run.py s3 --port PORT --only ch05 ch21_settings  # by name prefix
    LAB_SSID=... LAB_PASSPHRASE=... tools/board_run.py s3 --port PORT --only ch18 ch19

The results go to code/firmware/target/board-runs/<chip>/ (outside git): for each
program `<bin>.sim.txt` and `<bin>.board.txt` (its own lines), `<bin>.board.raw.txt`
(everything the port printed) and `summary.md`, one line per program: identical, the
same lines with other numbers, or different.

How the board is driven, and why:
- The image is the one esp32sim boots, written whole from offset 0 with `espflash
  write-bin --monitor`, so each program starts from the flash esp32sim starts from,
  data partitions blank. A program whose image is larger than the board's flash
  (espflash `board-info`) is skipped.
- The console is the chip's USB-Serial-JTAG port. When it disappears (deep sleep turns
  it off, a replug moves it), the tool waits for it and reads on without a reset.
- A boot that stops in the ROM's download mode ("waiting for download") ends the run:
  something holds GPIO 0 low, such as a USB-to-UART bridge's DTR line (Appendix I).
- A `flash-file` program's second boot, which esp32sim makes by booting the same flash
  again, is a reset by RTS on the open port, with DTR low so that GPIO 0 stays high.
  espflash's monitor could not reset a running S3 into its bootloader on that port.
- Settings from the environment that start with `LAB_` (the network's name and
  passphrase, the servers) go to the board's builds only, in a target folder of their
  own, so the emulated runs keep the book's defaults and the repository's build cache
  never holds a passphrase.
"""

from __future__ import annotations

import argparse
import fcntl
import os
import re
import select
import struct
import subprocess
import sys
import termios
import time
import tomllib
from dataclasses import dataclass
from pathlib import Path

import fw
import run_examples as rx
from book import BOOK

# The network and the servers a board's build is given, kept out of the emulated
# builds (rx.build reads os.environ).
BOARD_ENV = {k: os.environ.pop(k) for k in list(os.environ) if k.startswith("LAB_")}

# Lines espflash prints itself, around the program's.
ESPFLASH_RE = re.compile(
    r"^(\[20\d\d-|Commands:|    CTRL\+|Chip type:|Crystal frequency:|Flash size:|"
    r"Features:|MAC address:|App/part\. size:|Saved PC:|Error: |  [│├╰]|<<)"
)
DOWNLOAD_MODE = "waiting for download"


@dataclass
class Board:
    chip: str
    port: str
    flash_bytes: int

    def espflash(self, *args: str) -> list[str]:
        return [fw.tool(fw.TOOLS / "bin" / "espflash", "ESPFLASH", "espflash"), *args,
                "--chip", fw.CHIPS[self.chip]["espflash_chip"], "--port", self.port,
                "--non-interactive", "--skip-update-check"]


def board_info(chip: str, port: str) -> Board:
    """The board's flash size, from espflash `board-info`."""
    probe = Board(chip, port, 0)
    res = subprocess.run(probe.espflash("board-info"), capture_output=True, text=True)
    found = re.search(r"Flash size:\s+(\d+)MB", res.stdout + res.stderr)
    if res.returncode != 0 or not found:
        sys.exit(f"board_run.py: no board on {port}:\n{(res.stdout + res.stderr)[-400:]}")
    return Board(chip, port, int(found[1]) << 20)


def wait_for_port(port: str, seconds: float = 15) -> bool:
    deadline = time.monotonic() + seconds
    while not os.path.exists(port):
        if time.monotonic() > deadline:
            return False
        time.sleep(0.2)
    time.sleep(0.5)
    return True


class Console:
    """Lines from a byte stream, checked for the program's last line as they come."""

    def __init__(self, sink: list[str], until: str | None):
        self.sink, self.until, self.rest = sink, until, b""

    def feed(self, chunk: bytes) -> str | None:
        """Takes `chunk`; returns why to stop, if it is time to."""
        *lines, self.rest = (self.rest + chunk).split(b"\n")
        for raw in lines:
            line = raw.decode(errors="replace").rstrip("\r")
            self.sink.append(line)
            if self.until and self.until in line:
                return "exit-on seen"
            if DOWNLOAD_MODE in line:
                return "stopped in download mode (GPIO 0 held low)"
        # A last line may come without its newline.
        if self.until and self.until.encode() in self.rest:
            self.flush()
            return "exit-on seen"
        return None

    def flush(self) -> None:
        if self.rest:
            self.sink.append(self.rest.decode(errors="replace").rstrip("\r"))
            self.rest = b""


def open_port(port: str) -> int:
    fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    attrs = termios.tcgetattr(fd)
    attrs[2] &= ~termios.HUPCL
    attrs[3] &= ~(termios.ICANON | termios.ECHO)
    termios.tcsetattr(fd, termios.TCSANOW, attrs)
    return fd


def read_port(port: str, deadline: float, console: Console, reset: bool) -> str:
    """Reads the port until `console` says stop or the deadline, opening it again
    whenever it comes back; with `reset`, first resets the chip by RTS."""
    while time.monotonic() < deadline:
        if not os.path.exists(port):
            time.sleep(0.2)
            continue
        try:
            fd = open_port(port)
        except OSError:
            time.sleep(0.2)
            continue
        try:
            if reset:
                bit = lambda b: struct.pack("I", b)
                fcntl.ioctl(fd, termios.TIOCMBIC, bit(termios.TIOCM_DTR))
                fcntl.ioctl(fd, termios.TIOCMBIS, bit(termios.TIOCM_RTS))
                time.sleep(0.1)
                fcntl.ioctl(fd, termios.TIOCMBIC, bit(termios.TIOCM_RTS))
                reset = False
            while time.monotonic() < deadline:
                ready, _, _ = select.select([fd], [], [], 0.5)
                if not ready:
                    continue
                try:
                    chunk = os.read(fd, 4096)
                except OSError:
                    break
                if not chunk:
                    break
                if stop := console.feed(chunk):
                    return stop
        finally:
            os.close(fd)
    console.flush()
    return "deadline"


def write_and_monitor(board: Board, image: Path, deadline: float,
                      console: Console) -> str:
    """espflash write-bin --monitor, then the port itself if espflash lets go of it
    (deep sleep, a reset that moves the port) before the program is done."""
    proc = subprocess.Popen([*board.espflash("write-bin", "--monitor", "--no-addresses"),
                             "0x0", str(image)],
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    os.set_blocking(proc.stdout.fileno(), False)
    try:
        while time.monotonic() < deadline:
            ready, _, _ = select.select([proc.stdout], [], [], 0.5)
            if ready and (chunk := proc.stdout.read()):
                if stop := console.feed(chunk):
                    return stop
                continue
            if proc.poll() is not None:
                console.flush()
                console.sink.append(f"<<espflash exited {proc.returncode}; reading the port>>")
                return read_port(board.port, deadline, console, reset=False) + " (port read)"
        console.flush()
        return "deadline"
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill()


def board_run(board: Board, p: rx.Program, image: Path) -> tuple[str, list[str], list[str]]:
    """The outcome, the program's own lines and everything the port printed."""
    if image.stat().st_size > board.flash_bytes:
        return f"skipped: the image needs {image.stat().st_size >> 20} MiB of flash", [], []
    until = p.opts.get("exit-on")
    seconds = min(float(p.opts.get("max-seconds", "10")) * 2 + 60, 480)
    raw: list[str] = []
    outcome = "no port"
    # A port that is gone for a moment fails espflash's connection: write again
    # rather than read what the old program prints.
    for _ in range(3):
        if not wait_for_port(board.port):
            break
        raw.clear()
        outcome = write_and_monitor(board, image, time.monotonic() + seconds,
                                    Console(raw, until))
        if not any("Error while connecting" in line for line in raw[:5]):
            break
    if "flash-file" in p.opts and outcome.startswith("exit-on"):
        raw.append("<<second boot: reset>>")
        outcome += " / " + (read_port(board.port, time.monotonic() + seconds,
                                      Console(raw, until), reset=True)
                            if wait_for_port(board.port) else "no port")
    lines = [line for line in rx.program_lines("\n".join(raw))
             if not ESPFLASH_RE.match(line)]
    return outcome, lines, raw


def uses_network(p: rx.Program) -> bool:
    """Whether the program's crate is Chapter 18's or depends on it: its build reads
    the network's settings."""
    manifest = tomllib.loads((p.crate / "Cargo.toml").read_text())
    return p.package == "ch18-wifi" or "ch18-wifi" in manifest.get("dependencies", {})


def board_build(chip: str, p: rx.Program) -> tuple[Path | None, Path | None, str]:
    """The program built with BOARD_ENV, in a target folder of its own, and its image."""
    c = fw.CHIPS[chip]
    target = fw.FIRMWARE / "target" / f"board-{c['toolchain']}"
    features = ",".join([chip, *filter(None, p.opts.get("features", "").split(","))])
    cmd = ["cargo", f"+{c['toolchain']}", "build", "-q", "--release", "-p", p.package,
           "--bin", p.name, "--target", c["target"], "--features", features, *c["extra"]]
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), **fw.c_env(chip), **BOARD_ENV)
    res = subprocess.run(cmd, cwd=BOOK.firmware, env=env, capture_output=True, text=True)
    if res.returncode != 0:
        return None, None, "board build failed: " + res.stderr.strip()[-300:]
    elf = target / c["target"] / "release" / p.name
    image = target / "images" / f"{p.name}-{chip}.bin"
    image.parent.mkdir(parents=True, exist_ok=True)
    espflash = fw.tool(fw.TOOLS / "bin" / "espflash", "ESPFLASH", "espflash")
    res = subprocess.run([espflash, "save-image", "--chip", c["espflash_chip"], "--merge",
                          *fw.partition_table(p.package), *fw.flash_size(p.package),
                          str(elf), str(image)], capture_output=True, text=True)
    if res.returncode != 0:
        return None, None, "board image failed: " + (res.stdout + res.stderr)[-300:]
    return elf, image, ""


def emulated_lines(p: rx.Program, chip: str, image: Path, elf: Path) -> tuple[bool, list[str]]:
    """The program's lines in esp32sim, over every run its harness makes."""
    runs: list[list[str]] = []
    run_once = rx.run_once

    def recording(cmd: list[str]) -> tuple[bool, list[str]]:
        ok, lines = run_once(cmd)
        runs.append(lines)
        return ok, lines

    rx.run_once = recording
    try:
        ok, _ = rx.emulate(p, chip, image, elf, False, False)
    finally:
        rx.run_once = run_once
    return ok, [line for run in runs for line in run]


def compare(sim: list[str], board: list[str]) -> str:
    if sim == board:
        return "identical"
    digits = re.compile(r"\d+")
    if [digits.sub("#", s) for s in sim] == [digits.sub("#", b) for b in board]:
        return "same lines, other numbers"
    return "different"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("chip", choices=list(fw.CHIPS))
    ap.add_argument("--port", required=True, help="the chip's USB-Serial-JTAG port")
    ap.add_argument("--only", nargs="*", default=[], help="program name prefixes")
    ap.add_argument("--out", type=Path, help="results folder (default: under target/)")
    a = ap.parse_args()

    out = a.out or fw.FIRMWARE / "target" / "board-runs" / a.chip
    out.mkdir(parents=True, exist_ok=True)
    board = board_info(a.chip, a.port)
    progs = [p for p in rx.discover()
             if p.mode == "emulate" and a.chip in p.chips and "/trials/" not in str(p.crate)
             and (not a.only or any(p.name.startswith(x) for x in a.only))]
    rows = []
    for p in progs:
        t0 = time.time()
        elf, err = rx.build(p, a.chip)
        image, err = rx.image(a.chip, elf, p.package) if elf else (None, err)
        if image is None:
            rows.append(f"| `{p.name}` | build failed | | {err[:80]} |")
            print(f"{p.name:<28} {err[:160]}", flush=True)
            continue
        sim_ok, sim = emulated_lines(p, a.chip, image, elf)
        if BOARD_ENV and uses_network(p):
            elf, image, err = board_build(a.chip, p)
            if image is None:
                rows.append(f"| `{p.name}` | {'ok' if sim_ok else 'failed'} | | {err[:80]} |")
                continue
        outcome, lines, raw = board_run(board, p, image)
        for suffix, text in (("sim", sim), ("board", lines), ("board.raw", raw)):
            (out / f"{p.name}.{suffix}.txt").write_text("\n".join(text) + "\n")
        verdict = compare(sim, lines)
        rows.append(f"| `{p.name}` | {'ok' if sim_ok else 'failed'} | {outcome} | {verdict} |")
        print(f"{p.name:<28} esp32sim {'ok' if sim_ok else 'FAILED':<6} board {outcome:<30} "
              f"{verdict} ({len(sim)}/{len(lines)} lines) {time.time() - t0:.0f}s",
              flush=True)
    (out / "summary.md").write_text(
        f"Board on {a.port}, {board.flash_bytes >> 20} MiB of flash.\n\n"
        "| Program | esp32sim | Board | Consoles |\n|---|---|---|---|\n"
        + "\n".join(rows) + "\n")
    print(f"\n{out / 'summary.md'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
