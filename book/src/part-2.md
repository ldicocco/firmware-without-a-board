Part II connects the chip to the world. It starts with memory: what a firmware can
allocate statically, when a heap pays for itself, and how PSRAM changes the budget.
Then it goes bus by bus: I²C with a driver you write from a datasheet and drivers you
take from crates, SPI with DMA and a first display, PWM and LEDs, encoders and motors,
the ADC and sound over I²S.

In the middle sits testing, because from here on every chapter has logic worth
checking. You will test that logic on your computer, test drivers against mocks, and
boot whole firmware images in the emulator from `cargo test`.

The sensors and outputs of this part become the Lab Monitor's: its environment
readings, its first screen, its status lights and its alarm tone. Here the two chips
part ways for the first time. The ESP32-S31 follows through memory, I²C, testing and
SPI, but esp-hal 1.3 has no drivers for its PWM blocks, the emulator models neither
its ADC, its RMT nor its pulse counter, and the book's S31 programs do not yet use the
I²S driver that esp-hal 1.3 added for it. So the chapter on LEDs, encoders and
motors runs mostly on the ESP32-S3, with its own program for the S31, and the chapter on
analog and sound runs on the S3 only and explains what the S31 is waiting for.
