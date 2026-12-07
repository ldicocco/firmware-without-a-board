Part II connects the chip to the world. It starts with memory: what a firmware can
allocate statically, when a heap pays for itself, and how PSRAM changes the budget.
Then it goes bus by bus: I²C with a driver you write from a datasheet and drivers you
take from crates, SPI with DMA and a first display, PWM and LEDs, encoders and motors,
the ADC and sound over I²S.

In the middle sits testing, because from here on every chapter has logic worth
checking. You will test that logic on your computer, test drivers against mocks, and
boot whole firmware images in the emulator from `cargo test`.

The sensors and outputs of this part become the Lab Monitor's: its environment
readings, its first screen, its status lights and its alarm tone.
