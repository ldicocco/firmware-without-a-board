Part IV makes the device a networked product that can look after itself. It joins
Wi-Fi with esp-radio and embassy-net, speaks HTTP, MQTT and WebSockets, and secures
them with TLS. It offers a Bluetooth LE service on the ESP32-S3, built for a board and
tested on your computer, since the emulator cannot run esp-radio's Bluetooth controller
yet. It stores settings and logs in flash and on an SD card, spreads work across two
cores and interrupt priorities, recovers from faults with watchdogs and a crash record
that survives the reset, and updates itself over the air with a rollback when a new
image fails.

The emulator is especially useful here: its virtual access points, its network
capture and its deterministic time let you test what is hard to reproduce on a desk,
such as a lost network, a slow handshake, or a power cut in the middle of a write or
an update. Sleep is the exception: the emulated S3 wakes from a timed deep sleep, but
the power it saves is real only on silicon, and the emulator cannot measure it.
