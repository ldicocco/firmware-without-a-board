Part III is about screens people touch. It moves on from Chapter 11's small SPI panel
to large ones: the ESP32-S3's parallel RGB interface with a framebuffer in PSRAM, and
round QSPI AMOLEDs on both chips. Then it adds capacitive touch and gestures, and
finally LVGL, the widget library behind many commercial embedded interfaces, used from
Rust.

By the end of the part the Lab Monitor has its dashboard: live values, history charts,
alarms and settings, and a single-instrument face for the small AMOLED panels. The
same user interface crate runs on both chips and in a window on your computer, so you
can work on a screen without building firmware at all.

Most of the part runs on both chips. The emulator does not model the ESP32-S31's
LCD_CAM, which esp-hal 1.3 drives, and the ESP-Mosaico has no RGB panel, so the
parallel panel is the S3's; the AMOLEDs, touch and LVGL run on both. The tabbed
dashboard stays on the S3's square panel by choice, because a round panel cuts off its
corners, and the instrument face runs on both chips.
