# Chapter 23 · Power, Watchdogs and Updates

> [!NOTE]
> **Sketch, 7 December 2026.** Part IV, last chapter. Builds on Chapters 2 (the boot
> chain and partition table), 5 (esp-rtos), 7 (panics), 18 and 19 (downloads), 21
> (flash and partitions) and 22 (priorities). Chips: S3 and S31, per Trial T8. Sleep is
> S3 only for now: esp-hal 1.2.3 has no sleep driver for the S31. Boards: `none`,
> `waveshare-lcd4b` (S3), `mosaico` (S31). Crates: `esp-hal` 1.2.3 (`rtc_cntl`,
> `rtc_cntl::sleep`, `timer::timg`, `system`), `esp-bootloader-esp-idf` 0.6.0
> (`ota_updater`), `esp-storage` 0.10, `esp-backtrace` 0.20.0. Plan: Sections 5.3 and 10
> ("it keeps itself safe").

A device on a wall has no one watching it. If its firmware hangs at three in the
morning, nobody presses reset. If a new version has a bug, nobody plugs in a cable to
flash the old one. If it runs from a battery, nobody notices the charge draining until
the screen goes dark. This chapter gives the Lab Monitor the habits of a device that
looks after itself: it saves power when it can, a watchdog resets it when it stops
making progress, it remembers why it reset, and it can take a new firmware over the
network and go back to the old one if the new one fails.

These are the features that are hardest to test on a desk. A watchdog that never fires
in testing tells you nothing; a rollback you have never seen happen is a rollback you
do not have. The emulator helps here, because it lets you cause the failure on purpose,
at an exact moment, as often as you like: hang a task, crash in the middle of an
update, and watch the boot that follows. It also has limits that matter more here than
anywhere else in the book. It does not model current, so it cannot tell you how much
power you saved, and some of the chips' watchdogs are modeled only partly. The chapter
is precise about which.

**In this chapter you will learn:**
- what light and deep sleep do on these chips, what wakes them, and what sleep means for
  an Embassy executor
- how the RTC and timer-group watchdogs work, and how to feed them from a task that
  proves progress
- how to read the reset reason, and keep a crash record across a reset
- what safe defaults after a panic are, and how to apply them early in boot
- how over-the-air updates work with two app partitions, the OTA data and rollback
- how to check an image before you switch to it
- which of these the emulator models, and how to test the rest

## Sleep and wake-up

Plan:
- Where the current goes: CPU, radio, RAM, peripherals. Modem sleep, light sleep (RAM
  kept, execution resumes) and deep sleep (most RAM lost, the wake is a reset). Figures
  only from data sheets, labeled as such; the emulator measures none.
- esp-hal 1.2.3: `rtc_cntl::sleep::LowPower::new(peripherals.LPWR)`, an absolute
  deadline with `set_wakeup_deadline`, then `sleep_light` or `sleep_deep` with an
  `RtcSleepConfig`. Each driver enables the wake source it owns (GPIO, timer, UART,
  Wi-Fi beacon; check the S3's list).
- Embassy and sleep: an idle executor already waits for interrupts (Chapter 5); light
  sleep is a deeper wait that stops clocks, and the time driver must survive it (check
  esp-rtos's behavior). Deep sleep ends the program, so state goes to RTC memory first.
- The Lab Monitor is mains-powered and does not sleep, so sleep has no example program
  of its own; an exercise builds a battery-powered logger variant on the S3.

> [!NOTE]
> **Changed in esp-hal 1.x:** older examples pass wake-up sources to `Rtc::sleep_deep`.
> In 1.2.3 sleep belongs to `LowPower`, the drivers arm their own sources, and the timer
> source is a deadline rather than a duration (check the version that changed it for
> Appendix C).

> [!NOTE]
> **S31:** esp-hal 1.2.3's metadata has no sleep driver for the S31, so the sleep
> section is S3 only until a release adds it.

## Watchdogs

A watchdog is a timer that resets the chip unless the firmware restarts it in time.
The hard part is not the timer but deciding who may feed it. If an idle task feeds it,
the watchdog proves only that the executor runs; if the sensor task feeds it after each
good reading, it proves that the sensors still work. The Lab Monitor feeds its
watchdog from one supervisor task that collects a heartbeat from each important task
through a channel and feeds only when all of them have reported.

Plan:
- The RTC watchdog (`Rwdt`): stages with timeouts (`set_timeout(RwdtStage, Duration)`)
  and actions (interrupt, CPU reset, system reset), `feed`. The timer-group watchdogs
  (`timer::timg::Wdt`). `esp_hal::init` disables them all; the firmware turns on the
  one it wants.
- The supervisor task and the heartbeat channel, with the logic in a host-tested crate.
- A hung task in `ch23_watchdog_recovery`: a scripted console command makes the sensor
  task spin; the watchdog resets the chip; the next boot reports why.

> [!NOTE]
> **Emulator:** on the S3, esp32sim models the RTC watchdog's reset stages, feeding and
> write protection; its interrupt status is set but not routed to the CPU, and the
> timer-group watchdogs are stubs that never fire. The chapter therefore uses the RTC
> watchdog's reset stage. On the S31 the model lists watchdog and reset controls; which
> stages fire is T8's question.

## Reset reasons and a crash record

Plan:
- `esp_hal::system::reset_reason()` (an `Option<SocResetReason>`) and `wakeup_cause()`:
  power-on, software reset, watchdog, deep-sleep wake, brown-out.
- A crash record in RTC fast memory that survives a reset but not a power cut:
  `#[esp_hal::ram(unstable(rtc_fast, persistent))]` (check the attribute form on both
  chips), with a magic number and a checksum, written by the panic path and read and
  cleared at the next boot. Logged to flash (Chapter 21) and shown on the dashboard.
- esp-backtrace's `custom-pre-backtrace` and `custom-halt` features to run the book's
  code in the panic path (check what each lets you do), then a software reset instead
  of a halt.
- In the emulator: the S3's reboot keeps SRAM, the RTC memories and the RTC-domain
  registers, as on silicon; `--reset-cause` and `--no-reboot` for tests.

## Safe defaults after a panic

Plan:
- What "safe" means for the device: the alarm output and the haptic motor off, the
  status ring showing a fault color, outputs in their reset state, no Wi-Fi
  credentials printed. Applied first in `main`, before anything that can fail.
- A boot counter: three crashes in a row within a minute means a safe mode with the
  network on and the sensors off, so an update can still arrive.

## Updates over the air

Plan:
- The layout: `otadata`, `ota_0` and `ota_1` in the partition table (Chapter 21). The
  bootloader reads `otadata` and boots the selected slot.
- `esp_bootloader_esp_idf::ota_updater::OtaUpdater`: `next_partition` to get the slot to
  write, esp-storage writes, `activate_next_partition`, then a reset. The new image
  starts in a pending state and marks itself valid with `set_current_ota_state` after a
  self-test (network up, sensors read, a minute without a panic).
- Rollback: an image that never marks itself valid is abandoned at the next reset
  (check that espflash's bootloader is built with rollback enabled; otherwise the book
  ships its own).
- Image checks before switching: the image header and its SHA-256, the app descriptor's
  version and chip, and a signature of the book's own if secure boot is not used
  (Chapter 26 points to secure boot).
- The download: HTTP or HTTPS from Chapter 19, streamed into flash a sector at a time.
- In the emulator: the update server is the harness; the real ESP-IDF bootloader picks
  the slot after `software_reset`, all in one run. A crash in the middle of the write
  must leave the old slot booting.

## The example

- `ch23_watchdog_recovery` (S3; S31 per T8): a supervisor, a planted hang, a watchdog
  reset, a crash record and safe defaults on the next boot.
- `ch23_ota` (per T8): version 1 downloads version 2 from the harness, switches, and
  marks it valid; a second run serves a version that panics at start, and the device
  rolls back. Golden files for both.

## The Lab Monitor

The supervisor and its watchdog, the crash record on the dashboard, the safe mode, and
updates over the air with rollback. Chapter 25 adds the update page to the
configuration site.

## On a board

- Measure current with a USB power meter or a shunt and the INA226 of Chapter 9: the
  emulator reports no power figures.
- Brown-outs from a weak supply look like random resets; the reset reason says so.
- Strapping pins and deep sleep: some pins must be in a known state at the wake reset.
- An update over a slow, flaky Wi-Fi link takes minutes; interrupt it on purpose.

> [!IMPORTANT]
> **Open questions.** T8 on both chips: light and deep sleep on the emulated S3 (the
> docs describe deep sleep only for the classic ESP32), the RTC watchdog's reset stages
> with esp-hal's `Rwdt`, the watchdog on the S31, reset reasons as esp-hal reads them,
> RTC fast memory across a software reset, and OTA slot switching through the real
> bootloader. Check: the `ram` attribute's form for persistent RTC data; esp-backtrace's
> hook features; whether esp-rtos's time driver survives light sleep; rollback support
> in espflash's bundled bootloader. Risk: if sleep cannot run in the emulator, the sleep
> section becomes "on a board" with a host-tested power-state machine.
