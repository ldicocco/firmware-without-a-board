# Appendix A · Setting Up Your Environment

This appendix takes you from a fresh machine to running every program in the book in
the emulator. You need two Rust toolchains, because the two chips have different CPU
architectures, plus espflash to write flash images, esp32sim to run them, and the
chips' mask ROMs. A board is optional; the last section says what to add if you have
one.

Everything here was checked on 7 December 2026 on macOS (Apple silicon) with the
versions named. The steps are the same on Linux. On Windows, use WSL 2.

## The pieces and why each is needed

| Piece | Version | Needed for |
| --- | --- | --- |
| Rust (stable) with `riscv32imafc-unknown-none-elf` | 1.100.0 | the ESP32-S31's firmware, the host tools and tests |
| Espressif's Rust fork `esp-1.98`, installed by espup | 1.98.1.0 | the ESP32-S3's firmware (Xtensa) |
| Espressif's Xtensa GCC | from espup | linking the ESP32-S3's firmware |
| espflash | 4.7.0 (4.5.0 or newer) | flash images for both chips |
| esp32sim | `main` at `50efed94` | running the firmware |
| mask ROMs | esp-rom-elfs 20260528 | booting the emulated chips as silicon boots |
| Python 3 | any recent | `tools/fw.py` |

Why two toolchains? The ESP32-S31 has RISC-V cores, and upstream Rust supports its
target, `riscv32imafc-unknown-none-elf`, on the stable channel with a prebuilt `core`
and `alloc`. The ESP32-S3 has Xtensa cores, which upstream LLVM and Rust do not
support yet, so Espressif maintains a fork of the compiler. That fork builds `core`
and `alloc` for the chip from source (`-Zbuild-std`), and it links with Espressif's
GCC.

## Rust for the ESP32-S31 and the host

Install Rust with `rustup` from <https://rustup.rs>, or update it, and add the S31's
target:

```sh
rustup update stable
rustup target add riscv32imafc-unknown-none-elf
rustc --version          # 1.100.0 or newer
```

The firmware workspace declares `rust-version = "1.95"`, the oldest compiler that the
pinned crates accept. The book was produced with 1.100.0.

## The Xtensa toolchain for the ESP32-S3

espup installs Espressif's Rust fork and its GCC:

```sh
cargo install espup --locked
espup install --name esp-1.98 --toolchain-version 1.98.1.0 \
    --targets esp32s3 --export-file ~/export-esp-1.98.sh
```

`--name` installs the fork as a rustup toolchain called `esp-1.98`, so that
`cargo +esp-1.98` selects it. Without `--name`, espup calls every version it installs
`esp`, replacing the previous one, and a project that says `+esp` builds with
whichever version you installed last. The book names the version for that reason.

The export file puts the Xtensa GCC on your `PATH`. Load it in every shell that
builds for the ESP32-S3, or from your shell's profile:

```sh
. ~/export-esp-1.98.sh
rustc +esp-1.98 --version    # rustc 1.98.1-nightly (...) (1.98.1.0)
```

> [!NOTE]
> **Why 1.98.1.0 and not a newer fork?** With esp-hal 1.2.3, the forks 1.99.0.0 and
> 1.100.0.0 build and link the book's firmware, but the ESP32-S3 images they produce
> fault at start-up in esp32sim, before `main` runs. Images built by 1.98.1.0 run.
> This was found on 7 December 2026 and is not yet confirmed on silicon; Chapter 26
> uses it as an example of an emulator and a board that may disagree. When a newer
> fork is confirmed to work, the book's `tools/fw.py` changes one line.

## espflash

espflash turns the linked program, an ELF file, into the image the chip boots: a
bootloader, a partition table and your application, in one file that is exactly what
would be written to flash. The ESP32-S31 needs espflash 4.5.0 or newer.

```sh
cargo install espflash --version 4.7.0 --locked
espflash --version           # espflash 4.7.0
```

If another project needs an older espflash, install this one into the book's folder
instead, where `tools/fw.py` looks first:

```sh
cargo install espflash --version 4.7.0 --locked --root .tools
```

Chapter 7 decodes defmt logs on the host with `defmt-print`, which you can install now
or when you get there:

```sh
cargo install defmt-print --locked
defmt-print --version        # defmt-print 1.2.0
```

## esp32sim

esp32sim is not on crates.io. Its releases carry prebuilt binaries for macOS and
Linux (<https://github.com/mikroverk/esp32sim/releases>), but the book needs fixes that
came after the latest release, `v0.4.0`, so build it from the revision the book pins
(Appendix E):

```sh
git clone https://github.com/mikroverk/esp32sim
cd esp32sim
git checkout 50efed94
cargo build --release -p esp32sim
mkdir -p ../firmware-without-a-board/.tools/bin
cp target/release/esp32sim ../firmware-without-a-board/.tools/bin/
```

Adjust the last two paths to where you cloned the book's repository. Instead of
copying the binary, you can point the variable `ESP32SIM` at it, or put it on your
`PATH`.

## The mask ROMs

A real chip starts by running code in its mask ROM, which loads the second-stage
bootloader from flash. esp32sim runs the same ROM code, so it needs the ROM images.
Espressif publishes them (Apache-2.0), and esp32sim's repository has a script that
downloads them and checks their hashes:

```sh
sh tools/fetch-rom-elfs.sh ../firmware-without-a-board/.tools/roms
```

Run it from the esp32sim checkout. It fetches the ROMs of every chip esp32sim
supports; the book uses `esp32s3_rev0_rom.elf` and `esp32s31_rev0_rom.elf`. The
variable `ESP32SIM_ROM_DIR` can name another folder.

## Getting and running the book's code

```sh
git clone <the book's repository> firmware-without-a-board
cd firmware-without-a-board
. ~/export-esp-1.98.sh
tools/fw.py s3  run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
tools/fw.py s31 run -p ch01-hello --bin ch01_hello -- --exit-on "ch01_hello: done" --max-seconds 5
```

The first build of each chip takes under a minute, later builds seconds. Each run
ends with the emulator's report. If everything is in place, the program's own lines
are these, on the ESP32-S31 (the ESP32-S3 says `esp32s3`):

```text
Hello from the esp32s31!
step 1 at 500 ms
step 2 at 1000 ms
step 3 at 1500 ms
ch01_hello: done
```

`tools/fw.py` does three things, and prints each command before it runs it:

1. **Build.** For the S3, `cargo +esp-1.98 build --release --target
   xtensa-esp32s3-none-elf -Zbuild-std=core,alloc --features s3`. For the S31,
   `cargo +stable build --release --target riscv32imafc-unknown-none-elf --features
   s31`. Each toolchain gets a target directory of its own (`code/firmware/target/esp-1.98`,
   `code/firmware/target/stable`), because their build artifacts cannot be mixed.
2. **Image.** `espflash save-image --chip esp32s3|esp32s31 --merge`, into the same
   target directory's `images/`.
3. **Run.** `esp32sim --chip s3|s31 --boot rom --rom <the chip's ROM> --flash-mb 4
   --flash-image <image> --elf <program> --console usb --board none`, followed by
   everything you write after `--`. Pass your own `--board` to replace `none`.

`build` and `image` stop after the first and second step. `--debug` uses the dev
profile, which the workspace also optimizes for size.

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| `error: toolchain 'esp-1.98' is not installed` | espup installed the fork under another name: run the espup command above with `--name esp-1.98` |
| `linker 'xtensa-esp32s3-elf-gcc' not found` | the export file is not loaded in this shell: `. ~/export-esp-1.98.sh` |
| `can't find crate for 'core'` on the S31 | the target is missing: `rustup target add riscv32imafc-unknown-none-elf` |
| espflash rejects `--chip esp32s31` | espflash older than 4.5.0; check which one runs with `espflash --version` |
| `fw.py: no mask ROMs` | fetch them into `.tools/roms` or set `ESP32SIM_ROM_DIR` |
| the S3 stops right after the bootloader, `stop: Simcall` and a bus fault | the firmware was built by a newer fork than 1.98.1.0 (see the note above) |
| every line printed twice on the S3 | `--console all` shows both UART0 and USB-Serial-JTAG, and the program prints on both; `fw.py` uses `--console usb` |
| a run never ends | give esp32sim `--max-seconds N` or `--exit-on TEXT`; without them it runs until you stop it |

## With a board

You do not need a board for any chapter. If you have one, an ESP32-S3 development
board with USB is the most useful, and any of the boards esp32sim models lets you
compare the emulated run with the real one. To flash and watch the console:

```sh
espflash flash --monitor --chip esp32s3 code/firmware/target/esp-1.98/xtensa-esp32s3-none-elf/release/ch01_hello
```

Chapter 26 covers flashing, the differences to expect on silicon, and what to do when
the emulator and the board disagree.
