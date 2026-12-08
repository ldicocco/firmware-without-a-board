//! The ST7701S's init sequence, and the way it reaches the panel on the Waveshare
//! ESP32-S3-Touch-LCD-4B: a 9-bit SPI whose three wires are outputs of a TCA9554 I/O
//! expander on I²C.

use embedded_hal_async::i2c::I2c;

// ANCHOR: command
/// One command for a panel controller: an opcode, its parameters, and how long the
/// controller needs before the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub op: u8,
    pub params: &'static [u8],
    pub delay_ms: u16,
}

impl Command {
    const fn new(op: u8, params: &'static [u8]) -> Self {
        Self {
            op,
            params,
            delay_ms: 0,
        }
    }

    const fn then_wait(self, delay_ms: u16) -> Self {
        Self { delay_ms, ..self }
    }

    /// The command as 9-bit words: a first bit that is 0 for the opcode and 1 for
    /// each parameter, then the byte.
    pub fn words(&self) -> impl Iterator<Item = u16> + '_ {
        let op = core::iter::once(u16::from(self.op));
        op.chain(self.params.iter().map(|&byte| 0x100 | u16::from(byte)))
    }
}
// ANCHOR_END: command

// ANCHOR: init
/// The ST7701S's init sequence on this board, as a firmware that runs on it sends it
/// (read back from its run in esp32sim). Most of it is the panel maker's tuning:
/// voltages, gamma curves and gate timing, in register banks that 0xFF selects.
/// The commands a datasheet explains are sleep out (0x11), memory access (0x36),
/// pixel format (0x3A), inversion on (0x21) and display on (0x29).
pub const ST7701S_INIT: &[Command] = &[
    Command::new(0x11, &[]).then_wait(120),
    Command::new(0xff, &[0x77, 0x01, 0x00, 0x00, 0x10]),
    Command::new(0xc0, &[0x3b, 0x00]),
    Command::new(0xc1, &[0x0d, 0x02]),
    Command::new(0xc2, &[0x21, 0x08]),
    Command::new(0xcd, &[0x08]),
    Command::new(
        0xb0,
        &[
            0x00, 0x11, 0x18, 0x0e, 0x11, 0x06, 0x07, 0x08, 0x07, 0x22, 0x04, 0x12,
            0x0f, 0xaa, 0x31, 0x18,
        ],
    ),
    Command::new(
        0xb1,
        &[
            0x00, 0x11, 0x19, 0x0e, 0x12, 0x07, 0x08, 0x08, 0x08, 0x22, 0x04, 0x11,
            0x11, 0xa9, 0x32, 0x18,
        ],
    ),
    Command::new(0xff, &[0x77, 0x01, 0x00, 0x00, 0x11]),
    Command::new(0xb0, &[0x60]),
    Command::new(0xb1, &[0x30]),
    Command::new(0xb2, &[0x87]),
    Command::new(0xb3, &[0x80]),
    Command::new(0xb5, &[0x49]),
    Command::new(0xb7, &[0x85]),
    Command::new(0xb8, &[0x21]),
    Command::new(0xc1, &[0x78]),
    Command::new(0xc2, &[0x78]),
    Command::new(0xe0, &[0x00, 0x1b, 0x02]),
    Command::new(
        0xe1,
        &[
            0x08, 0xa0, 0x00, 0x00, 0x07, 0xa0, 0x00, 0x00, 0x00, 0x44, 0x44,
        ],
    ),
    Command::new(
        0xe2,
        &[
            0x11, 0x11, 0x44, 0x44, 0xed, 0xa0, 0x00, 0x00, 0xec, 0xa0, 0x00, 0x00,
        ],
    ),
    Command::new(0xe3, &[0x00, 0x00, 0x11, 0x11]),
    Command::new(0xe4, &[0x44, 0x44]),
    Command::new(
        0xe5,
        &[
            0x0a, 0xe9, 0xd8, 0xa0, 0x0c, 0xeb, 0xd8, 0xa0, 0x0e, 0xed, 0xd8, 0xa0,
            0x10, 0xef, 0xd8, 0xa0,
        ],
    ),
    Command::new(0xe6, &[0x00, 0x00, 0x11, 0x11]),
    Command::new(0xe7, &[0x44, 0x44]),
    Command::new(
        0xe8,
        &[
            0x09, 0xe8, 0xd8, 0xa0, 0x0b, 0xea, 0xd8, 0xa0, 0x0d, 0xec, 0xd8, 0xa0,
            0x0f, 0xee, 0xd8, 0xa0,
        ],
    ),
    Command::new(0xeb, &[0x02, 0x00, 0xe4, 0xe4, 0x88, 0x00, 0x40]),
    Command::new(0xec, &[0x3c, 0x00]),
    Command::new(
        0xed,
        &[
            0xab, 0x89, 0x76, 0x54, 0x02, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x20,
            0x45, 0x67, 0x98, 0xba,
        ],
    ),
    Command::new(0xff, &[0x77, 0x01, 0x00, 0x00, 0x00]),
    Command::new(0x36, &[0x00]),
    Command::new(0x3a, &[0x66]),
    Command::new(0x21, &[]),
    Command::new(0x29, &[]).then_wait(20),
];
// ANCHOR_END: init

// ANCHOR: tca9554
/// A TCA9554: eight I/O pins behind four registers on I²C. It remembers what it last
/// wrote to the output register, so one pin can change without touching the others.
pub struct Tca9554<I> {
    i2c: I,
    address: u8,
    outputs: u8,
}

impl<I: I2c> Tca9554<I> {
    const OUTPUT: u8 = 1;
    const CONFIG: u8 = 3;

    /// Sets the output register to `outputs`, then makes the pins in `output_pins`
    /// outputs (a 0 bit in the configuration register) and leaves the rest inputs.
    /// The order matters: a pin becomes an output already at its first level.
    pub async fn new(
        mut i2c: I,
        address: u8,
        output_pins: u8,
        outputs: u8,
    ) -> Result<Self, I::Error> {
        i2c.write(address, &[Self::OUTPUT, outputs]).await?;
        i2c.write(address, &[Self::CONFIG, !output_pins]).await?;
        Ok(Self {
            i2c,
            address,
            outputs,
        })
    }

    /// Drives the output pins to `outputs`, one I²C write.
    pub async fn set(&mut self, outputs: u8) -> Result<(), I::Error> {
        self.i2c
            .write(self.address, &[Self::OUTPUT, outputs])
            .await?;
        self.outputs = outputs;
        Ok(())
    }

    /// What the output register holds.
    pub fn outputs(&self) -> u8 {
        self.outputs
    }

    /// Gives the bus back.
    pub fn release(self) -> I {
        self.i2c
    }
}
// ANCHOR_END: tca9554

// ANCHOR: three_wire
/// A 9-bit SPI bit-banged on three expander pins, as masks of the output register:
/// chip select (active low), clock (the panel samples on its rising edge) and data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreeWire {
    pub cs: u8,
    pub clk: u8,
    pub mosi: u8,
}

impl ThreeWire {
    /// EXIO0 is CS, EXIO1 is MOSI and EXIO2 is CLK on the ESP32-S3-Touch-LCD-4B.
    pub const LCD4B: Self = Self {
        cs: 1 << 0,
        mosi: 1 << 1,
        clk: 1 << 2,
    };

    /// All three pins: the expander pins to make outputs.
    pub const fn pins(&self) -> u8 {
        self.cs | self.clk | self.mosi
    }

    /// Sends `command`: chip select low, each word's nine bits most significant first,
    /// each bit set up with the clock low and taken on the clock's rise, then chip
    /// select high. Two I²C writes a bit: 307 writes for one of the 17-word gamma
    /// commands, chip select included.
    pub async fn send<I: I2c>(
        &self,
        expander: &mut Tca9554<I>,
        command: &Command,
    ) -> Result<(), I::Error> {
        let idle = expander.outputs() & !self.pins();
        for word in command.words() {
            for bit in (0..9).rev() {
                let data = if word >> bit & 1 == 1 { self.mosi } else { 0 };
                expander.set(idle | data).await?;
                expander.set(idle | data | self.clk).await?;
            }
        }
        expander.set(idle | self.cs).await
    }
}
// ANCHOR_END: three_wire

#[cfg(test)]
mod tests {
    use super::*;
    use core::convert::Infallible;
    use embassy_futures::block_on;
    use embedded_hal_async::i2c::{ErrorType, Operation};

    /// The panel side of the wires, decoded as esp32sim's model of the board does:
    /// a bit on each rising clock edge while chip select is low.
    #[derive(Default)]
    struct Panel {
        output: u8,
        config: u8,
        shift: u16,
        bits: u8,
        commands: Vec<(u8, Vec<u8>)>,
        writes: usize,
    }

    impl Panel {
        fn output(&mut self, new: u8) {
            let wires = ThreeWire::LCD4B;
            let rising = new & wires.clk != 0 && self.output & wires.clk == 0;
            self.output = new;
            if new & wires.cs != 0 {
                (self.shift, self.bits) = (0, 0);
            } else if rising {
                self.shift = self.shift << 1 | u16::from(new & wires.mosi != 0);
                self.bits += 1;
                if self.bits == 9 {
                    let byte = self.shift.to_le_bytes()[0];
                    if self.shift & 0x100 == 0 {
                        self.commands.push((byte, Vec::new()));
                    } else if let Some((_, params)) = self.commands.last_mut() {
                        params.push(byte);
                    }
                    (self.shift, self.bits) = (0, 0);
                }
            }
        }
    }

    impl ErrorType for Panel {
        type Error = Infallible;
    }

    impl I2c for Panel {
        async fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            assert_eq!(address, 0x20);
            for operation in operations {
                if let Operation::Write([register, value]) = operation {
                    self.writes += 1;
                    match register {
                        1 => self.output(*value),
                        3 => self.config = *value,
                        _ => panic!("register {register}"),
                    }
                }
            }
            Ok(())
        }
    }

    #[test]
    fn the_panel_decodes_the_whole_init_sequence() {
        let wires = ThreeWire::LCD4B;
        let panel = block_on(async {
            let mut expander = Tca9554::new(Panel::default(), 0x20, wires.pins(), 0xf1)
                .await
                .expect("infallible");
            for command in ST7701S_INIT {
                wires
                    .send(&mut expander, command)
                    .await
                    .expect("infallible");
            }
            expander.release()
        });
        // EXIO0 to EXIO2 are outputs, the rest stay inputs.
        assert_eq!(panel.config, 0xf8);
        let expected: Vec<(u8, Vec<u8>)> = ST7701S_INIT
            .iter()
            .map(|command| (command.op, command.params.to_vec()))
            .collect();
        assert_eq!(panel.commands, expected);
        let words: usize = ST7701S_INIT.iter().map(|c| c.words().count()).sum();
        assert_eq!(words, 195);
        // Two writes to set the expander up, two a bit, and one to raise chip select
        // after each command.
        assert_eq!(panel.writes, 2 + words * 9 * 2 + ST7701S_INIT.len());
    }

    #[test]
    fn the_other_expander_pins_keep_their_level() {
        let wires = ThreeWire::LCD4B;
        let panel = block_on(async {
            let mut expander = Tca9554::new(Panel::default(), 0x20, wires.pins(), 0xf1)
                .await
                .expect("infallible");
            wires
                .send(&mut expander, &ST7701S_INIT[0])
                .await
                .expect("infallible");
            expander.release()
        });
        assert_eq!(panel.output, 0xf1);
    }

    #[test]
    fn parameters_have_their_first_bit_set() {
        let command = Command::new(0x3a, &[0x66]);
        assert_eq!(command.words().collect::<Vec<_>>(), [0x03a, 0x166]);
    }
}
