Part I starts where you are: a blinky, a button, a line on a serial port. It rebuilds
that firmware properly, then shows what lies under it. You will see what `no_std`
takes away and what replaces it, how the chip boots from its mask ROM into your `main`,
and why esp-hal hands you each peripheral as a value you own.

Then come the hard parts of bare-metal programming: busy waiting, interrupts and data
shared with an interrupt handler. Chapter 4 makes them hurt on purpose, so that Embassy
in Chapter 5 arrives as the answer to a problem you have felt: tasks that wait without
blocking, timers that sleep the core, and channels between tasks. The part ends with
the tools you will use for the rest of the book: logging, panics and the emulator's own
debugging aids.

Every program in this part runs on both chips, the ESP32-S3 and the ESP32-S31, in the
emulator and unchanged on a board. The one exception is a preview of a shared I²C bus
in Chapter 6, which needs sensors that only the S3's emulator can wire from the command
line.
