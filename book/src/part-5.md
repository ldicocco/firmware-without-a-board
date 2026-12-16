Part V puts everything together. It first turns from the firmware to the emulator
itself: esp32sim is a Rust library, and a board is a trait you can implement, so you
can give the Lab Monitor a board model of its own and test the firmware against it.
Then the capstone assembles the Lab Monitor from one code base for two boards on two
chips, with its tests: the product booted on its board model, its updates cut off by
power failures at every step, its recovery from a crash. The last chapter takes the
firmware from the emulator to real silicon: flashing and monitoring a board, a
checklist of what to verify there for every chapter, binary size, build time and
versions, and what to do when the emulator and the board disagree. It shows what a
first real board printed and measured, and none of it needs a board to follow.
