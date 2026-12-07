Part V puts everything together. It first turns from the firmware to the emulator
itself: esp32sim is a Rust library, and a board is a trait you can implement, so you
can give the Lab Monitor a board model of its own and test the firmware against it.
Then the capstone assembles the Lab Monitor from one code base for two boards on two
chips. The last chapter takes the firmware from the emulator to real silicon, and
explains what to do when the two disagree.
