Part III is about screens people touch. It moves from small SPI panels to large ones:
the ESP32-S3's parallel RGB interface with a framebuffer in PSRAM, and round QSPI
AMOLEDs on both chips. Then it adds capacitive touch and gestures, and finally LVGL,
the widget library behind many commercial embedded interfaces, used from Rust.

By the end of the part the Lab Monitor has its dashboard: live values, history charts,
alarms and settings, and a round single-instrument face for the smaller panels. The
same user interface crate runs on both chips and in a window on your computer, so you
can work on a screen without building firmware at all.
