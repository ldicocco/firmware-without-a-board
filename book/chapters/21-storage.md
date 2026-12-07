# Chapter 21 · Storage: Flash, Settings and SD Cards

> [!NOTE]
> **Sketch, 7 December 2026.** Part IV, fourth chapter. Builds on Chapters 2 (the image
> and the partition table), 8 (memory) and 10 (the harness), and stores what Chapters
> 18 and 19 configure. Chips: flash on both, per Trial T7 (esp-storage reads flash on the
> emulated S31 since esp32sim #452, as cube-exploration showed); SD cards on the S3 only,
> per T7. Boards: `none`, `waveshare-lcd4b` (S3), `mosaico` (S31). Crates: `esp-storage`
> 0.10, `esp-bootloader-esp-idf` 0.6.0 (the partition table), `embedded-storage`,
> `sequential-storage` (to pin in T7), `postcard`, esp-hal's `sdmmc`. Plan: Sections 6,
> 7 (logs in `heapless` ring buffers), 9 and 10; open decision 3.

Everything the Lab Monitor has learned so far is lost when the power goes: the Wi-Fi
network you typed in, the alarm thresholds, the calibration of the current sensor, the
last hour of readings. A device on a wall must come back from a power cut as it was.
The place it keeps those things is the same flash chip that holds its program, in a
region of its own.

Flash is not RAM, and this chapter is mostly about the difference. You can read it
byte by byte, but you can only turn ones into zeros when you write; to get the ones
back you erase a whole sector of 4 KiB at a time, and each sector survives only a
limited number of erases. Write the same settings to the same place every minute and
you will wear that sector out within a few months. The answer is a layout that spreads
writes over many sectors and can tell, after a power cut in the middle of a write,
which record is the last good one. `sequential-storage` gives the Lab Monitor exactly
that, as a key-value map for settings and a queue for an event log.

SD cards come at the end. They are large, removable and readable on a laptop, which
makes them right for long logs and wrong for settings. In the emulator, a card is a
file on your disk that the firmware sees as a card, so you can write a log in a run and
open it afterwards.

**In this chapter you will learn:**
- how NOR flash works: reads, programming, erasing sectors, and wear
- how the partition table divides the flash, and how to add a data partition of your own
- how to read and write flash through esp-storage and the `embedded-storage` traits
- how `sequential-storage` keeps key-value settings and an append-only log safely
- how to make settings survive a reset, and test it in the emulator
- how to use an SD card on the S3 through esp-hal's SDMMC driver, if the emulator and
  the driver meet

## How flash behaves

Plan:
- NOR flash: reads anywhere, programming flips ones to zeros, erase sets a sector back
  to ones. Sector, page, block sizes. Erase cycles per sector (check the module's data
  sheet), and what wear means for a write per minute.
- The flash holds the bootloader, the partition table and the app; the CPU executes the
  app from it through the cache (Chapter 2). Writing flash pauses that cache, so the
  other core must not fetch from flash meanwhile: by default esp-storage fails a write
  while the second core runs, and `multicore_auto_park()` parks it (Chapter 22).
- Power loss in the middle of a write: a half-programmed record must be detectable.

## The partition table

Plan:
- The ESP-IDF table at 0x8000: name, type, subtype, offset, size. A CSV of the book's
  own with a `settings` and a `log` partition (data type), handed to espflash's
  `--partition-table` when the image is written.
- Finding a partition at run time by its label: `esp_bootloader_esp_idf::partitions::
  read_partition_table` and `find_partition` (as cube-exploration's D-92 does), instead
  of a hard-coded offset that the tools would not know about.
- In the emulator: `--flash-image` boots the merged image; `--flash-at OFFSET=FILE`
  writes a prepared partition into flash before the run.

## esp-storage and `embedded-storage`

Plan:
- `FlashStorage::new(peripherals.FLASH)`; it implements `ReadNorFlash`, `NorFlash` and
  `MultiwriteNorFlash`, so any crate written against those traits works.
- Offsets: a region type of the book's own that clamps an `embedded-storage` device to
  one partition, so a bug cannot erase the app.
- Blocking versus async: esp-storage is blocking; the storage task owns it and serves
  requests over a channel, so no other task waits on an erase.

> [!NOTE]
> **S31:** esp-storage reads through the mask ROM's flash routines. On the emulated
> S31 those send a 0xBB read with a 28-bit address phase, which esp32sim refused until
> #452 (filed by the author, on `main` since 5 December 2026); at `v0.4.0` a read
> returns stale bytes. The book's pinned revision has the fix.

## Settings with `sequential-storage`

Plan:
- The map: keys and values in a flash range, new values appended, old ones superseded,
  sectors erased only when full and compacted (check the API names in the pinned
  version, and its async interface over a blocking flash).
- Values encoded with `postcard` (Chapter 19): a `Settings` struct with a version field,
  and what happens when a newer firmware reads an older record.
- Defaults when nothing is stored, and validation before use: a corrupt or out-of-range
  value is replaced by its default and logged, never trusted.
- The settings task: loads at start, publishes through a `Watch`, saves on change with
  a short delay so that a slider dragged across the configuration page is one write,
  not fifty.

## An event log

Plan:
- `sequential-storage`'s queue as an append-only log of events: alarms, reconnects,
  resets with their reasons (Chapter 23), firmware updates. Oldest dropped when full.
- In RAM, the last hour of readings stays in a `heapless` ring buffer (plan Section 7);
  only events go to flash, which keeps wear low.
- Reading the log back over HTTP (Chapter 19's page) and on the console.

## Surviving a reset in the emulator

Plan:
- Within one run: the firmware saves a setting, calls `esp_hal::system::software_reset`,
  and the reboot reads it back. esp32sim reboots from the mask ROM and keeps the flash.
- Across runs: the CLI writes no flash file at the end of a run (check), so the harness
  reads the flash back through esp32sim's library and boots the next run from it. A
  golden test of "settings survive a power cycle".
- A power cut in the middle of a write: the harness stops the machine at a chosen
  instruction count during an erase or a write, then boots again and checks that the
  map recovers (if the library allows stopping there; check).

## SD cards on the S3

Plan:
- SD in brief: SDMMC versus SPI mode, card initialization, 512-byte blocks.
- esp-hal 1.2.3's `sdmmc` driver: `SdHostController::new` with a `Config`, a slot with a
  `SlotConfig` and its pins, `into_async` (check the API; it implements the `sdio`
  crate's `MmcBus`). A FAT file system on top (check `embedded-sdmmc`'s block-device
  trait against it, or the `sdio` crate's stack).
- In the emulator: `--sd card.img` is copy-on-write (the file never changes), `--sd-rw
  card.img` writes through, so the log can be opened on the host after the run. The S3
  answers on whichever slot's clock the firmware routes to a pin. DMA reaches internal
  SRAM only, and commands take no bus time on the S3.
- If T7 fails, this section becomes a hardware section (open decision 3).

> [!NOTE]
> **S31:** esp-hal 1.2.3 has an SDMMC driver for the S31, but esp32sim models SD cards
> only on the S3 and the P4, so on the S31 this section is board only.

## The example

- `ch21_settings` (S3, S31): loads settings, prints them, changes one from a scripted
  console line, resets itself and prints them again; the harness also checks them after
  a fresh boot from the saved flash.
- `ch21_event_log` (S3, S31): appends events to the flash log and lists them; on the S3
  a second mode writes a CSV of readings to an SD card image with `--sd-rw`.

## The Lab Monitor

The settings store (network, thresholds, calibration, display preferences) and the
event log, behind one storage task. Chapter 19's configuration page writes through it,
and Chapter 23's crash record and update state sit in partitions next to it.

## On a board

- Erase times are real (tens of milliseconds per sector; check the data sheet), and the
  emulator's are not modeled the same way; measure a compaction on silicon.
- Cards differ: test the cheapest card you can find, and pull it out during a write.
- Brown-outs during writes are the real-world power cut; the recovery test above is
  the emulated stand-in.

> [!IMPORTANT]
> **Open questions.** T7: does `sequential-storage` (version to pin) run over esp-storage
> in the emulator on both chips; does esp-storage write and erase correctly on the
> emulated S31 (cube-exploration only read); can the harness keep a run's flash for the
> next run and stop a run in the middle of an erase; does esp-hal's SDMMC driver meet
> esp32sim's `--sd-rw` model on the S3, and which FAT crate fits on top. Check that
> esp32sim models esp-storage's parking of the other core. Risk: if SDMMC fails, the SD
> section moves to hardware (open decision 3).
