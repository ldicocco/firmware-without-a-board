Part IV makes the device a networked product that can look after itself. It joins
Wi-Fi with esp-radio and embassy-net, speaks HTTP, MQTT and WebSockets, secures them
with TLS, and on the ESP32-S3 offers a Bluetooth LE service. It stores settings and
logs in flash, spreads work across two cores and interrupt priorities, saves power,
recovers from faults with watchdogs, and updates itself over the air.

The emulator is especially useful here: its virtual access points, its network
capture and its deterministic time let you test what is hard to reproduce on a desk,
such as a lost network, a slow handshake or a crash in the middle of an update.
