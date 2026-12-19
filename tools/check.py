#!/usr/bin/env python3
"""The checks that need no ESP toolchain and no emulator, for every commit and for CI.

    tools/check.py            # everything below
    tools/check.py --chips    # also Clippy on the firmware for each chip (the toolchains
                              # of tools/fw.py; the S3's needs `. ~/export-esp-1.100.sh`)

In order, stopping at nothing so that one run shows every failure:

1. The book's sources: `tools/build_book.py check` (includes, anchors, images).
2. Formatting: `cargo fmt --check` in the firmware, host and desktop workspaces.
3. Clippy with `-D warnings`, all targets: the firmware's chip-independent crates on the
   host (the `*-logic` crates and drivers, as `run_examples.py --tests` picks them), the
   host workspace, and the desktop workspace (nightly Rust and SDL2, Appendix A).
4. Tests: the chip-independent crates, then the host workspace without its emulated
   tests (`firmware-tests` and sim-harness's `tests/emulated.rs`), which build firmware
   for both chips; `run_examples.py --tests` runs those.

`--chips` adds Clippy on every other firmware crate, built for its chips as `tools/fw.py`
builds it: each chip feature, alone and with each of the crate's other features
(Bluetooth LE only on the S3, as the book builds it). Chapter 10 describes the layers.
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
import tomllib
from pathlib import Path

import fw
import run_examples as rx
from book import BOOK, ROOT


def run(name: str, cmd: list[str], cwd: Path, env: dict[str, str] | None = None) -> bool:
    print(f"\n== {name}\n+ {' '.join(cmd)}", flush=True)
    return subprocess.run(cmd, cwd=cwd, env=env).returncode == 0


def desktop_env() -> dict[str, str]:
    """On macOS, Homebrew's SDL2 for LVGL's C build, unless the caller set the paths
    (on Linux, libsdl2-dev installs where the compiler looks anyway)."""
    env = dict(os.environ)
    brew = Path("/opt/homebrew")
    if sys.platform == "darwin" and brew.is_dir():
        env.setdefault("CFLAGS", f"-I{brew / 'include'}")
        env.setdefault("LIBRARY_PATH", str(brew / "lib"))
    return env


def chip_lints() -> list[tuple[str, list[str], Path, dict[str, str]]]:
    """Clippy for every firmware crate that builds only for a chip: on each chip it has a
    feature for (both, for the LVGL crates that have none), with each extra feature."""
    host_only = set(rx.host_crates())
    checks = []
    for crate in rx.members():
        manifest = tomllib.loads((crate / "Cargo.toml").read_text())
        package = manifest["package"]["name"]
        if package in host_only:
            continue
        features = manifest.get("features", {})
        chips = [chip for chip in fw.CHIPS if chip in features] or list(fw.CHIPS)
        extras = [f for f in features if f not in (*fw.CHIPS, "default")]
        for chip in chips:
            c = fw.CHIPS[chip]
            env = dict(os.environ, CARGO_TARGET_DIR=str(fw.target_dir(chip)),
                       **fw.c_env(chip))
            base = [chip] if chip in features else []
            for wanted in [base, *([*base, extra] for extra in extras)]:
                if chip != "s3" and "ble" in wanted:
                    continue
                if chip != "s3" and package == "t6-ble":
                    continue
                flags = ["--features", ",".join(wanted)] if wanted else []
                cmd = ["cargo", f"+{c['toolchain']}", "clippy", "-p", package,
                       "--target", c["target"], *flags, *c["extra"], "--release", "--",
                       "-D", "warnings"]
                name = f"clippy {package} on the {chip} ({'+'.join(wanted) or 'no feature'})"
                checks.append((name, cmd, BOOK.firmware, env))
    return checks


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--chips", action="store_true",
                    help="also Clippy on the firmware for each chip")
    args = ap.parse_args()

    firmware, host, desktop = BOOK.firmware, BOOK.host, BOOK.code / "desktop"
    logic = [arg for package in rx.host_crates() for arg in ("-p", package)]
    deny = ["--", "-D", "warnings"]
    checks: list[tuple[str, list[str], Path, dict[str, str] | None]] = [
        ("book sources", [sys.executable, "tools/build_book.py", "check"], ROOT, None),
        ("fmt firmware", ["cargo", "+stable", "fmt", "--all", "--check"], firmware, None),
        ("fmt host", ["cargo", "fmt", "--all", "--check"], host, None),
        ("fmt desktop", ["cargo", "fmt", "--all", "--check"], desktop, None),
        ("clippy chip-independent firmware",
         ["cargo", "+stable", "clippy", *logic, "--all-targets", *deny], firmware, None),
        ("clippy host", ["cargo", "clippy", "--workspace", "--all-targets", *deny], host,
         None),
        ("clippy desktop", ["cargo", "clippy", "--workspace", "--all-targets", *deny],
         desktop, desktop_env()),
    ]
    if args.chips:
        checks += chip_lints()
    checks += [
        ("test chip-independent firmware", ["cargo", "+stable", "test", *logic],
         firmware, None),
        ("test host (lib, bins)",
         ["cargo", "test", "--workspace", "--exclude", "firmware-tests", "--lib",
          "--bins"], host, None),
        ("test host (doc)",
         ["cargo", "test", "--workspace", "--exclude", "firmware-tests", "--doc"], host,
         None),
    ]

    failed = [name for name, cmd, cwd, env in checks if not run(name, cmd, cwd, env)]
    print(f"\n{len(checks) - len(failed)} of {len(checks)} checks passed")
    for name in failed:
        print(f"  FAILED: {name}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
