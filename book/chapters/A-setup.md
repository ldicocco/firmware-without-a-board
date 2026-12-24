# Appendix A · Setting Up Your Environment

This appendix takes you from a fresh machine to running every program in the book in
the emulator. You need two Rust toolchains, because the two chips have different CPU
architectures, plus espflash to write flash images, esp32sim to run them, and the
chips' mask ROMs. A board is optional; the last section says what to add if you have
one.

Everything here was checked on macOS (Apple silicon) with the versions named: on 7 and
8 December 2026, as each chapter that needs a piece was written; the Rust steps again
on 16 December, for esp-hal 1.3 and `esp-1.100`; and the esp32sim steps on 23 December,
for its release 0.5.0. The steps are the same on Linux. On Windows, use WSL 2.

## The pieces and why each is needed

| Piece | Version | Needed for |
| --- | --- | --- |
| Rust (stable) with `riscv32imafc-unknown-none-elf` | 1.100.1 | the ESP32-S31's firmware, the host tools and tests |
| Espressif's Rust fork `esp-1.100`, installed by espup | 1.100.0.0 | the ESP32-S3's firmware (Xtensa) |
| Espressif's Xtensa GCC | esp-15.2.0, from espup 0.17.1 | linking the ESP32-S3's firmware |
| espflash | 4.7.0 (4.5.0 or newer) | flash images for both chips |
| esp32sim | 0.5.0 | running the firmware |
| mask ROMs | esp-rom-elfs 20260528 | booting the emulated chips as silicon boots |
| Python 3 | 3.11 or newer | `tools/fw.py`, `tools/run_examples.py`, `tools/board_run.py` |
| Espressif's RISC-V GCC | esp-14.2.0 or newer | compiling LVGL's C for the ESP32-S31 (Chapters 16 and 17) |
| Python packages `pypng` and `lz4` | any recent | oxivgl's build script (Chapters 16 and 17) |
| Nightly Rust, SDL2 and a libclang | nightly 1.103.0, SDL2 2.32 | LVGL on the desktop (`code/desktop`, Chapter 16) |
| defmt-print (optional) | 1.2.0 | decoding defmt logs (Chapter 7) |
| cargo-bloat (optional) | 0.12.1 | what takes space in an image (Chapter 26) |

Why two toolchains? The ESP32-S31 has RISC-V cores, and upstream Rust supports its
target, `riscv32imafc-unknown-none-elf`, on the stable channel with a prebuilt `core`
and `alloc`. The ESP32-S3 has Xtensa cores, which upstream LLVM and Rust do not
support yet, so Espressif maintains a fork of the compiler. That fork builds `core`
and `alloc` for the chip from source (`-Zbuild-std`), and it links with Espressif's
GCC.

## Two checkouts, side by side

You work with two repositories: the book's, with the code of every chapter, and
esp32sim's, which holds the emulator's sources, its browser page, the firmware images
of its sample boards and the script that fetches the mask ROMs. Clone both into the
same folder, whichever you like:

```sh
git clone https://github.com/ldicocco/firmware-without-a-board
git clone https://github.com/mikroverk/esp32sim
```

```text
your folder/
├── firmware-without-a-board/   the book's code; .tools/ gets espflash, esp32sim, the ROMs
└── esp32sim/                   the emulator's sources, its web page, sample firmware
```

The book's commands rely on this layout where they reach from one checkout into the
other: `../firmware-without-a-board/.tools/bin/esp32sim` from esp32sim's checkout,
`--web-dir ../esp32sim/web` from the book's. Every command runs from the root of the
book's repository unless the text says otherwise; the few that run from esp32sim's
checkout, or from a folder of the book's such as `code/host`, say so or start with
their `cd`.

## Rust for the ESP32-S31 and the host

Install Rust with `rustup` from <https://rustup.rs>, or update it, and add the S31's
target:

```sh
rustup update stable
rustup target add riscv32imafc-unknown-none-elf
rustc --version          # 1.100.0 or newer
```

The firmware workspace declares `rust-version = "1.100"`, the oldest compiler that the
pinned crates accept: esp-hal 1.3.0 and its companion crates need Rust 1.100. The book
was produced with 1.100.0 and, since 9 December 2026, 1.100.1.

## The Xtensa toolchain for the ESP32-S3

espup installs Espressif's Rust fork and its GCC. The book used espup 0.17.1; later
releases install a newer GCC by default, which the book has not been checked with:

```sh
cargo install espup --version 0.17.1 --locked
espup install --name esp-1.100 --toolchain-version 1.100.0.0 \
    --targets esp32s3 --export-file ~/export-esp-1.100.sh
```

`--name` installs the fork as a rustup toolchain called `esp-1.100`, so that
`cargo +esp-1.100` selects it. Without `--name`, espup calls every version it installs
`esp`, replacing the previous one, and a project that says `+esp` builds with
whichever version you installed last. The book names the version for that reason.

The export file puts the Xtensa GCC on your `PATH`, and sets `LIBCLANG_PATH` to the
libclang that espup installed beside the fork. Load it in every shell that builds for
the ESP32-S3, or from your shell's profile:

```sh
. ~/export-esp-1.100.sh
rustc +esp-1.100 --version   # rustc 1.100.0-nightly (...) (1.100.0.0)
xtensa-esp32s3-elf-gcc --version
```

**Which export file.** espup writes an export file on every install. Without
`--export-file` it is `~/export-esp.sh` (`export-esp.ps1` on Windows), and each install
overwrites it, which is why the command above names a file of its own. If you
installed the fork without `--export-file`, or another project's espup run wrote the
default file later, load `~/export-esp.sh` instead: the book's tools need nothing from
the file but the Xtensa GCC on your `PATH` (and, for LVGL, the libclang), and they do
not care which file put it there. espup 0.17.1 installs the same GCC,
esp-15.2.0_20250920, whichever Rust version it installs, and the book's builds used it.
Wherever the book writes `. ~/export-esp-1.100.sh`, read the name of your own file.

> [!NOTE]
> **Why `esp-1.100`.** esp-hal 1.3.0 and its companion crates need Rust 1.100, so an
> older fork cannot build the book's firmware. Keep the fork and esp-hal together: with
> esp-hal 1.2.3, the forks 1.99.0.0 and 1.100.0.0 built S3 images that faulted at
> start-up, in esp32sim and on a real board alike, a bug of xtensa-lx-rt 0.23.0 that
> esp-hal's pull request #6497 fixed in xtensa-lx-rt 0.24.0 and esp-hal 1.3.0
> (Chapter 26). Older code built with `esp-1.98` is from that time (Appendix C).

## espflash

espflash turns the linked program, an ELF file, into the image the chip boots: a
bootloader, a partition table and your application, in one file that is exactly what
would be written to flash. The ESP32-S31 needs espflash 4.5.0 or newer.

```sh
cargo install espflash --version 4.7.0 --locked
espflash --version           # espflash 4.7.0
```

If another project needs an older espflash, install this one into the book's folder
instead, where `tools/fw.py` looks first (from the root of the book's repository):

```sh
cargo install espflash --version 4.7.0 --locked --root .tools
```

Chapter 7 decodes defmt logs on the host with `defmt-print`, which you can install now
or when you get there:

```sh
cargo install defmt-print --locked
defmt-print --version        # defmt-print 1.2.0
```

cargo-bloat, which Chapter 26 uses to see what takes space in an image, installs the
same way when you need it: `cargo install cargo-bloat --version 0.12.1 --locked`
(add `--root .tools` to keep it out of your global tools).

## esp32sim

esp32sim is not on crates.io. The book pins its release 0.5.0 (Appendix E), which
carries prebuilt binaries for macOS on Apple silicon, Linux x86_64 and Linux arm64
(<https://github.com/mikroverk/esp32sim/releases>); the Linux ones serve WSL 2 too.
From the folder that holds both checkouts, download the tarball for your machine and
the release's checksums, check the tarball, and copy the binary into the book's
`.tools/bin`:

```sh
V=0.5.0; T=macos-arm64                  # or linux-x86_64, linux-arm64
U=https://github.com/mikroverk/esp32sim/releases/download/v$V
curl -LO $U/esp32sim-$V-$T.tar.gz
curl -LO $U/esp32sim-$V-SHA256SUMS.txt
shasum -a 256 --ignore-missing -c esp32sim-$V-SHA256SUMS.txt   # <tarball>: OK
tar xzf esp32sim-$V-$T.tar.gz
mkdir -p firmware-without-a-board/.tools/bin
cp esp32sim-$V-$T/esp32sim firmware-without-a-board/.tools/bin/
firmware-without-a-board/.tools/bin/esp32sim --version          # esp32sim 0.5.0
```

`shasum` comes with Perl on macOS and most Linux systems; `sha256sum --ignore-missing
-c` does the same check. Go on only if it prints `OK` for your tarball.

Then put esp32sim's checkout on the same release, so that its browser page and sample
firmware match the binary:

```sh
cd esp32sim
git checkout v0.5.0
```

On a machine the release has no binary for, such as an Intel Mac, build the same
release in that checkout instead, with `cargo build --release -p esp32sim`, and copy
`target/release/esp32sim` into `../firmware-without-a-board/.tools/bin/`.

Instead of copying the binary, you can point the variable `ESP32SIM` at it, or put it
on your `PATH`. `tools/fw.py` finds it either way; the few commands that call
esp32sim directly name it by its path in `.tools/bin`, so with one of these choices,
put your own path there.

## The mask ROMs

A real chip starts by running code in its mask ROM, which loads the second-stage
bootloader from flash. esp32sim runs the same ROM code, so it needs the ROM images.
Espressif publishes them (Apache-2.0), and esp32sim's repository has a script that
downloads them and checks their hashes:

```sh
cd ../esp32sim
sh tools/fetch-rom-elfs.sh ../firmware-without-a-board/.tools/roms
```

The script runs from the esp32sim checkout, and `cd ../firmware-without-a-board` takes
you back to the book's afterwards. It fetches the ROMs of every chip esp32sim
supports; the book uses `esp32s3_rev0_rom.elf` and `esp32s31_rev0_rom.elf`. The
variable `ESP32SIM_ROM_DIR` can name another folder.

## For LVGL (Chapters 16 and 17)

LVGL is a C library, and its Rust binding compiles it for the chip in your build
(Chapter 16 explains each step). That needs a few more pieces.

**A C compiler for each chip.** The S3's is the Xtensa GCC that espup already
installed. For the S31 you need Espressif's RISC-V GCC: add `--esp-riscv-gcc` to the
espup command above, or use the one ESP-IDF's installer puts in
`~/.espressif/tools/riscv32-esp-elf/`. `tools/fw.py` looks on your `PATH`, then there,
and passes the compiler and its archiver to the build. The book was checked with
esp-14.2.0_20241119 from ESP-IDF's installer.

```sh
riscv32-esp-elf-gcc --version    # with the export file loaded, if espup installed it
```

**Python packages.** oxivgl's build script converts images with LVGL's Python script:

```sh
python3 -m pip install pypng lz4
```

**A libclang** for bindgen. espup installed one for the S3. For the S31, the system's
is used: on macOS it comes with Xcode's command-line tools (`xcode-select --install`),
on Debian and Ubuntu with `apt install libclang-dev`.

**Network on the first build.** `oxivgl-sys` downloads LVGL 9.5.0's sources from
GitHub once per target directory and checks their SHA-256.

**For the desktop program** (`code/desktop`), nightly Rust and SDL2:

```sh
rustup toolchain install nightly
brew install sdl2                    # macOS; on Debian and Ubuntu: apt install libsdl2-dev
cd code/desktop && cargo run -p ch16-desktop
```

`code/desktop/rust-toolchain.toml` selects nightly for that workspace only. The build
finds SDL2 through `pkg-config`; if another `pkg-config` comes first on your `PATH`
(GStreamer's framework installs one on macOS), point it at Homebrew's files with
`PKG_CONFIG_PATH=/opt/homebrew/lib/pkgconfig`.

## Getting and running the book's code

The book's code is at <https://github.com/ldicocco/firmware-without-a-board>, which you
cloned at the start. From the folder that holds both checkouts:

```sh
cd firmware-without-a-board
. ~/export-esp-1.100.sh            # or ~/export-esp.sh, espup's default name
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

1. **Build.** For the S3, `cargo +esp-1.100 build --release --target
   xtensa-esp32s3-none-elf -Zbuild-std=core,alloc --features s3`. For the S31,
   `cargo +stable build --release --target riscv32imafc-unknown-none-elf --features
   s31`. Each toolchain gets a target directory of its own
   (`code/firmware/target/esp-1.100`, `code/firmware/target/stable`), because their
   build artifacts cannot be mixed.
2. **Image.** `espflash save-image --chip esp32s3|esp32s31 --merge`, into the same
   target directory's `images/`.
3. **Run.** `esp32sim --chip s3|s31 --boot rom --rom <the chip's ROM> --flash-mb 4
   --flash-image <image> --elf <program> --console usb --board none`, followed by
   everything you write after `--`. Pass your own `--board` to replace `none`.

`build` and `image` stop after the first and second step. `--debug` uses the dev
profile, which the workspace also optimizes for size, and `--features F` adds Cargo
features beside the chip's (the Lab Monitor's Bluetooth LE build takes `ble`). Two more
actions use the same build: `parts` cuts the merged image into the three files
esp32sim's browser page takes (below), and `flash` writes the program to a board (the
last section).

## Every check at once

`tools/run_examples.py` builds every program of the book for the chips its first lines
name, runs it in esp32sim and compares its console with its golden file. With
`--tests` it then runs the host tests: `cargo test` on the chip-independent crates of
the firmware workspace, then on the whole host workspace (Chapter 10):

```sh
. ~/export-esp-1.100.sh                        # or ~/export-esp.sh, espup's default name
python3 tools/run_examples.py --tests          # everything; add --only ch05 or --chip s31
cd code/host && cargo +stable test             # the harness and the emulated tests only
```

The host workspace needs nothing beyond stable Rust and what the sections above put in
place. Its first build fetches esp32sim's crates from GitHub at the release the book
pins (tag `v0.5.0`), as libraries; its tests find the mask ROMs in `.tools/roms` (or
`ESP32SIM_ROM_DIR`), and they build the firmware they boot through `tools/fw.py`, so
the S3's tests need the export file loaded too. A first run of everything takes a
while, most of it building firmware for two chips; later runs reuse the builds.

## The browser page

esp32sim also runs in a browser tab at <https://mikroverk.github.io/esp32sim/>, with
nothing installed. The book publishes no images for it, but you can load your own:
`tools/fw.py s3 parts -p ch01-hello --bin ch01_hello` (or `s31`) writes the
bootloader, partition table and application into a folder beside the merged image, and
Chapter 1 walks through the page's form. The page offers esp32sim's own boards only,
so a program built for a board of the book's own (Chapters 24 and 25) runs there on
the plain carrier board. Appendix E lists its other limits.

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| `error: toolchain 'esp-1.100' is not installed` | espup installed the fork under another name: run the espup command above with `--name esp-1.100` |
| `linker 'xtensa-esp32s3-elf-gcc' not found` | the export file is not loaded in this shell: `. ~/export-esp-1.100.sh` |
| `can't find crate for 'core'` on the S31 | the target is missing: `rustup target add riscv32imafc-unknown-none-elf` |
| espflash rejects `--chip esp32s31` | espflash older than 4.5.0; check which one runs with `espflash --version` |
| `fw.py: no mask ROMs` | fetch them into `.tools/roms` or set `ESP32SIM_ROM_DIR` |
| `rustc 1.98.1-nightly is not supported by the following packages`, followed by lines such as `esp-hal@1.3.0 requires rustc 1.100.0` | the build used a fork older than 1.100.0.0: install `esp-1.100` as above, and build with `cargo +esp-1.100` or through `tools/fw.py` |
| the ROM's and the bootloader's lines printed twice | `--console all` shows both UART0 and USB-Serial-JTAG, and the emulated chips' ROM and bootloader print on both; the program prints on USB-Serial-JTAG, the console `fw.py`'s `--console usb` shows |
| a run never ends | give esp32sim `--max-seconds N` or `--exit-on TEXT`; without them it runs until you stop it |
| `failed to find tool "riscv32-unknown-elf-gcc"` | Espressif's RISC-V GCC is missing, or the build did not go through `tools/fw.py`, which names it in `CC_riscv32imafc_unknown_none_elf` |
| `undefined reference to 'lv_init'` | LVGL's archive was written by the system's `ar`; build through `tools/fw.py`, which sets `AR_<target>` |
| `ModuleNotFoundError: No module named 'png'` while building oxivgl | `python3 -m pip install pypng lz4` |
| `Package sdl2 was not found` or `'SDL2/SDL.h' file not found` in `code/desktop` | install SDL2, or set `PKG_CONFIG_PATH` (see above) |
| `No such file or directory: ~/export-esp-1.100.sh` | espup wrote its default file: `. ~/export-esp.sh` (see "Which export file" above) |
| `ModuleNotFoundError: No module named 'tomllib'` | `run_examples.py` needs Python 3.11 or newer |
| `no mask ROMs in ... or ESP32SIM_ROM_DIR` from a host test | the harness looks where fw.py does: fetch the ROMs into `.tools/roms` or set `ESP32SIM_ROM_DIR` |

## With a board

You do not need a board for any chapter. If you have one, an ESP32-S3 development
board with USB is the most useful (the book's own board runs used a Freenove ESP32-S3,
Appendix I), and any of the boards esp32sim models lets you compare the emulated run
with the real one. To build a program, flash it with the same partition table the
emulator booted, and watch the console:

```sh
tools/fw.py s3 flash -p ch01-hello --bin ch01_hello
tools/fw.py s3 flash -p ch01-hello --bin ch01_hello -- --port /dev/ttyACM0
```

`fw.py flash` runs `espflash flash --monitor` on the program it built; arguments after
`--` go to espflash. Without fw.py, the same for a program already built:

```sh
espflash flash --monitor --chip esp32s3 code/firmware/target/esp-1.100/xtensa-esp32s3-none-elf/release/ch01_hello
```

If espflash cannot reset the board into download mode, hold its BOOT button, press and
release RESET, release BOOT, and add `--before no-reset`. espflash never writes the
`otadata` partition, so on a board that has installed an update (Chapters 23 and 25), a
fresh flash is not the image that boots; erase the selection on the way with
`tools/fw.py s3 flash -p lab-monitor --bin lab_monitor -- --erase-parts otadata,marker`
(Chapter 26). On Linux, your user needs access to serial ports (usually the `dialout`
group). Chapter 26 covers flashing, the
differences to expect on silicon, and what to do when the emulator and the board
disagree. Appendix I lists the command for every program of the book, with what each
one needs on a board, and `tools/board_run.py` runs them all on a board and compares
each console with the emulator's.
