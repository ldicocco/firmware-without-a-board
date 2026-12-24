#!/usr/bin/env python3
"""Builds the book's firmware for one chip, writes its flash image and runs it in esp32sim.

    tools/fw.py s3|s31 build -p CRATE --bin BIN [--debug] [--features F]
    tools/fw.py s3|s31 image -p CRATE --bin BIN [--debug] [--features F]
    tools/fw.py s3|s31 run   -p CRATE --bin BIN [--debug] [--features F] [-- ESP32SIM ARGS...]
    tools/fw.py s3|s31 parts -p CRATE --bin BIN [--debug] [--features F]
    tools/fw.py s3|s31 flash -p CRATE --bin BIN [--debug] [--features F] [-- ESPFLASH ARGS...]

The chip decides the toolchain, the target and the crate feature (Trial T1, 7 December 2026):

    s3   cargo +esp-1.100 --target xtensa-esp32s3-none-elf -Zbuild-std=core,alloc --features s3
    s31  cargo +stable    --target riscv32imafc-unknown-none-elf               --features s31

`--features F` adds Cargo features to the chip's, for the programs that need one: the Lab
Monitor's Bluetooth LE build is `-p lab-monitor --bin lab_monitor_ble --features ble`.

The S3's toolchain is Espressif's fork, installed by `espup install --toolchain-version 1.100.0.0`
(its GCC must be on PATH: `. ~/export-esp-1.100.sh`, the file Appendix A has espup write, or
`. ~/export-esp.sh`, espup's default). esp-hal 1.3.0 needs Rust 1.100, so the fork is named,
not taken as whatever `esp` espup installed last (Chapter 1).

`image` writes a merged flash image (bootloader, partition table, app) with espflash, which
must be 4.5.0 or newer for the S31; `run` boots it in esp32sim from the chip's mask ROM.
`parts` cuts the merged image into the three files esp32sim's browser page takes
(bootloader.bin, partition-table.bin, app.bin), in a folder beside the image.
`flash` writes the program to a board on a serial port with `espflash flash --monitor`
(Chapter 26), with the partition table `image` uses, so the board gets the layout the
emulator booted; arguments after `--` go to espflash then, for example
`-- --port /dev/ttyACM0` or `-- --erase-parts otadata`.
`run` with `--flash-file F` among esp32sim's arguments keeps the flash in F between runs
(Chapter 21): the first run seeds F from the image, and every run writes the program just
built on top of F, so its data partitions carry over.
Tools are found in `.tools/` first (`.tools/bin/espflash`, `.tools/roms/`), then through
ESPFLASH, ESP32SIM and ESP32SIM_ROM_DIR, then on PATH. Extra arguments after `--` go to
esp32sim, for example `-- --board atech14 --exit-on "done" --max-seconds 5`.
"""

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIRMWARE = ROOT / "code" / "firmware"
TOOLS = ROOT / ".tools"
XTENSA_GCC = "xtensa-esp32s3-elf-gcc"
# espup's export file puts the Xtensa GCC on PATH: the one Appendix A names, or espup's
# default when it was installed without `--export-file`.
EXPORT_HINT = "load it with `. ~/export-esp-1.100.sh` (or `. ~/export-esp.sh`, espup's default)"

CHIPS = {
    "s3": {
        "toolchain": "esp-1.100",
        "target": "xtensa-esp32s3-none-elf",
        "extra": ["-Zbuild-std=core,alloc"],
        "espflash_chip": "esp32s3",
        "rom": "esp32s3_rev0_rom.elf",
        "bootloader_offset": 0x0,
    },
    "s31": {
        "toolchain": "stable",
        "target": "riscv32imafc-unknown-none-elf",
        "extra": [],
        "espflash_chip": "esp32s31",
        "rom": "esp32s31_rev0_rom.elf",
        "bootloader_offset": 0x2000,
    },
}


def tool(local: Path, env: str, name: str) -> str:
    """A tool's path: `local` (in `.tools/`), else the variable `env`, else `name` on
    PATH."""
    if local.exists():
        return str(local)
    if from_env := os.environ.get(env):
        return from_env
    if found := shutil.which(name):
        return found
    sys.exit(f"fw.py: {name} not found (looked in {local}, ${env} and PATH)")


def espflash() -> str:
    return tool(TOOLS / "bin" / "espflash", "ESPFLASH", "espflash")


def esp32sim() -> str:
    return tool(TOOLS / "bin" / "esp32sim", "ESP32SIM", "esp32sim")


def rom_dir() -> Path:
    local = TOOLS / "roms"
    if local.is_dir():
        return local
    if from_env := os.environ.get("ESP32SIM_ROM_DIR"):
        return Path(from_env)
    sys.exit("fw.py: no mask ROMs (run esp32sim's tools/fetch-rom-elfs.sh .tools/roms)")


def run(cmd: list[str], **kwargs) -> None:
    print("+", " ".join(cmd), file=sys.stderr)
    result = subprocess.run(cmd, **kwargs)
    if result.returncode != 0:
        sys.exit(result.returncode)


def target_dir(chip: str) -> Path:
    # One target directory per toolchain: their artifacts are not interchangeable.
    return FIRMWARE / "target" / CHIPS[chip]["toolchain"]


def riscv_gcc() -> str | None:
    """Espressif's RISC-V GCC: $RISCV32_ESP_ELF_GCC, PATH, or the newest that ESP-IDF's
    installer put in ~/.espressif (the places `oxivgl-sys` looks)."""
    if from_env := os.environ.get("RISCV32_ESP_ELF_GCC"):
        return from_env
    if found := shutil.which("riscv32-esp-elf-gcc"):
        return found
    installed = sorted(Path.home().glob(
        ".espressif/tools/riscv32-esp-elf/*/riscv32-esp-elf/bin/riscv32-esp-elf-gcc"))
    return str(installed[-1]) if installed else None


# ANCHOR: c_env
def c_env(chip: str) -> dict[str, str]:
    """What a crate that compiles C needs (LVGL, Chapter 16): Espressif's GCC and archiver
    for the chip, since the cc crate would otherwise pick a compiler that does not exist
    (`riscv32-unknown-elf-gcc`) or emits big-endian Xtensa, and the host's `ar`, which on
    macOS drops ELF objects from the archive; on the S3, bindgen told where that GCC's C
    headers are (the S31's `oxivgl-sys` asks its GCC itself)."""
    target = CHIPS[chip]["target"].replace("-", "_")
    gcc = riscv_gcc() if chip == "s31" else shutil.which("xtensa-esp32s3-elf-gcc")
    if not gcc:
        return {}
    env = {f"CC_{target}": gcc, f"AR_{target}": gcc.removesuffix("gcc") + "ar"}
    if chip == "s31":
        return env | {"RISCV32_ESP_ELF_GCC": gcc}
    sysroot = subprocess.run([gcc, "-print-sysroot"], capture_output=True, text=True,
                             check=True).stdout.strip()
    return env | {f"BINDGEN_EXTRA_CLANG_ARGS_{target}": f"--sysroot={sysroot}"}
# ANCHOR_END: c_env


def cargo_build(chip: str, crate: str, binary: str, features: list[str] | None = None,
                *, release: bool = True, quiet: bool = False) -> list[str]:
    """The Cargo command that builds `binary` of `crate` for `chip`: the chip's
    toolchain, target and feature, with `features` beside it."""
    c = CHIPS[chip]
    return ["cargo", f"+{c['toolchain']}", "build", *(["-q"] if quiet else []),
            "-p", crate, "--bin", binary, "--target", c["target"],
            "--features", ",".join([chip, *(features or [])]), *c["extra"],
            *(["--release"] if release else [])]


def build_env(chip: str, target: Path | None = None, **extra: str) -> dict[str, str]:
    """The environment of a build for `chip`: its target directory (the toolchain's
    own unless `target` names another), what a crate that compiles C needs, and
    `extra`."""
    return dict(os.environ, CARGO_TARGET_DIR=str(target or target_dir(chip)),
                **c_env(chip), **extra)


def elf_path(chip: str, binary: str, *, release: bool = True,
             target: Path | None = None) -> Path:
    """Where Cargo writes `binary` for `chip` in `target` (by default the toolchain's
    target directory)."""
    profile = "release" if release else "debug"
    return (target or target_dir(chip)) / CHIPS[chip]["target"] / profile / binary


def image_path(chip: str, binary: str, target: Path | None = None) -> Path:
    """Where the merged flash image of `binary` for `chip` goes, in `images/` of
    `target` (by default the toolchain's target directory)."""
    return (target or target_dir(chip)) / "images" / f"{binary}-{chip}.bin"


def build(chip: str, crate: str, binary: str, release: bool,
          features: list[str] | None = None) -> Path:
    if chip == "s3" and not shutil.which(XTENSA_GCC):
        print(f"fw.py: note: {XTENSA_GCC} is not on PATH; {EXPORT_HINT}", file=sys.stderr)
    run(cargo_build(chip, crate, binary, features, release=release), cwd=FIRMWARE,
        env=build_env(chip))
    return elf_path(chip, binary, release=release)


def crate_dir(crate: str) -> Path | None:
    """The folder of the firmware crate named `crate`: `code/firmware/<crate>/`, or
    `code/firmware/trials/<crate>/` for a trial's."""
    for folder in (FIRMWARE / crate, FIRMWARE / "trials" / crate):
        if (folder / "Cargo.toml").exists():
            return folder
    return None


# ANCHOR: partition_table
def partition_table(crate: str) -> list[str]:
    """espflash's flag for the crate's own partition table, `partitions.csv` beside its
    Cargo.toml (Chapter 21); without one, espflash writes its default table."""
    folder = crate_dir(crate)
    table = folder / "partitions.csv" if folder else None
    return ["--partition-table", str(table)] if table and table.exists() else []
# ANCHOR_END: partition_table


def flash_size(crate: str) -> list[str]:
    """espflash's flag for a flash larger than its default 4 MiB, when the crate's
    partition table reaches past it (Chapter 25's ends at 6.1 MiB): the next power of
    two at or above the last partition's end."""
    folder = crate_dir(crate)
    table = folder / "partitions.csv" if folder else None
    if not (table and table.exists()):
        return []
    end = 0
    for line in table.read_text().splitlines():
        fields = [field.strip() for field in line.split("#")[0].split(",")]
        if len(fields) >= 5 and fields[3] and fields[4]:
            end = max(end, int(fields[3], 0) + int(fields[4], 0))
    mb = 4
    while mb * 1024 * 1024 < end:
        mb *= 2
    return [] if mb == 4 else ["--flash-size", f"{mb}mb"]


def save_image(chip: str, elf: Path, crate: str, out: Path) -> list[str]:
    """The espflash command that writes `elf`'s merged flash image to `out`, with the
    crate's partition table and flash size."""
    return [espflash(), "save-image", "--chip", CHIPS[chip]["espflash_chip"], "--merge",
            *partition_table(crate), *flash_size(crate), str(elf), str(out)]


def image(chip: str, elf: Path, crate: str) -> Path:
    out = image_path(chip, elf.name)
    out.parent.mkdir(parents=True, exist_ok=True)
    run(save_image(chip, elf, crate, out))
    return out


PARTITION_TABLE = (0x8000, 0xC00)
APP_OFFSET = 0x10000


def esp_image_len(data: bytes, start: int) -> int:
    """The length of the ESP image at `start`: its 24-byte header, its segments (each an
    8-byte header and its data), the checksum byte that ends a 16-byte block, and the
    SHA-256 digest when the header says one is appended."""
    if data[start] != 0xE9:
        sys.exit(f"fw.py: no ESP image at {start:#x} (magic {data[start]:#04x})")
    pos = start + 24
    for _ in range(data[start + 1]):
        pos += 8 + int.from_bytes(data[pos + 4 : pos + 8], "little")
    pos += 16 - (pos - start) % 16          # padding, then the checksum byte
    if data[start + 23] == 1:
        pos += 32
    return pos - start


def parts(chip: str, flash: Path) -> Path:
    data = flash.read_bytes()
    out = flash.with_suffix("")
    out.mkdir(exist_ok=True)
    boot = CHIPS[chip]["bootloader_offset"]
    pt_offset, pt_len = PARTITION_TABLE
    for name, start, length in [
        ("bootloader.bin", boot, esp_image_len(data, boot)),
        ("partition-table.bin", pt_offset, pt_len),
        ("app.bin", APP_OFFSET, esp_image_len(data, APP_OFFSET)),
    ]:
        (out / name).write_bytes(data[start : start + length])
        print(f"{out / name}: {length} bytes from {start:#x}", file=sys.stderr)
    return out


# ANCHOR: flash
def flash_board(chip: str, elf: Path, crate: str, extra: list[str]) -> None:
    """Writes the program to a board with espflash and opens its monitor: the same
    bootloader and partition table as the image the emulator boots. The flash size is
    left to espflash, which reads it from the board's flash chip and refuses a table
    that does not fit."""
    run([espflash(), "flash", "--monitor", "--chip", CHIPS[chip]["espflash_chip"],
         *partition_table(crate), *extra, str(elf)])
# ANCHOR_END: flash


def board_defaults(extra: list[str]) -> list[str]:
    """The flags `extra` leaves to us: `--board none` without a board, and 4 MiB of
    flash (the size `espflash save-image --merge` writes) unless `extra` gives a size or
    picks `mosaico`, which sets its own 16 MiB."""
    flags = []
    if "--board" not in extra:
        flags += ["--board", "none"]
    sets_flash = "--flash-mb" in extra or any(
        a == "--board" and b in ("mosaico", "esp-mosaico") for a, b in zip(extra, extra[1:]))
    if not sets_flash:
        flags += ["--flash-mb", "4"]
    return flags


# ANCHOR: fresh_program
def fresh_program(chip: str, flash: Path, extra: list[str]) -> list[str]:
    """With `--flash-file`, esp32sim boots from the file once it holds an image, and
    `--flash-image` only seeds a new file. So the program just built is written on
    top: its bootloader, partition table and application, each with `--flash-at`. The
    data partitions keep what the last run left in them, as `espflash flash` leaves
    them on a board (Chapter 26). An OTA slot other than the first keeps its old
    program, and the bootloader still picks the slot `otadata` names."""
    if "--flash-file" not in extra:
        return []
    folder = parts(chip, flash)
    pieces = [
        (CHIPS[chip]["bootloader_offset"], "bootloader.bin"),
        (PARTITION_TABLE[0], "partition-table.bin"),
        (APP_OFFSET, "app.bin"),
    ]
    return [arg for offset, name in pieces
            for arg in ("--flash-at", f"{offset:#x}={folder / name}")]
# ANCHOR_END: fresh_program


def esp32sim_boot(chip: str, flash: Path, elf: Path) -> list[str]:
    """esp32sim booting `flash` from the chip's mask ROM, as silicon boots, with `elf`'s
    symbols and the USB-Serial-JTAG console."""
    rom = rom_dir() / CHIPS[chip]["rom"]
    return [esp32sim(), "--chip", chip, "--boot", "rom", "--rom", str(rom),
            "--flash-image", str(flash), "--elf", str(elf), "--console", "usb"]


def emulate(chip: str, flash: Path, elf: Path, extra: list[str]) -> None:
    run([*esp32sim_boot(chip, flash, elf), *board_defaults(extra),
         *fresh_program(chip, flash, extra), *extra])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("chip", choices=CHIPS)
    parser.add_argument("action", choices=["build", "image", "run", "parts", "flash"])
    parser.add_argument("-p", "--package", required=True)
    parser.add_argument("--bin", required=True)
    parser.add_argument("--debug", action="store_true", help="dev profile instead of release")
    parser.add_argument("--features", default="",
                        help="Cargo features beside the chip's, comma-separated (e.g. ble)")
    argv = sys.argv[1:]
    split = argv.index("--") if "--" in argv else len(argv)
    args = parser.parse_args(argv[:split])
    extra = argv[split + 1 :]

    features = [f for f in args.features.split(",") if f]
    elf = build(args.chip, args.package, args.bin, release=not args.debug, features=features)
    if args.action == "build":
        return
    if args.action == "flash":
        flash_board(args.chip, elf, args.package, extra)
        return
    flash = image(args.chip, elf, args.package)
    if args.action == "run":
        emulate(args.chip, flash, elf, extra)
    elif args.action == "parts":
        parts(args.chip, flash)


if __name__ == "__main__":
    main()
