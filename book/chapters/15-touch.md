# Chapter 15 · Touch Input

A capacitive touch panel is a grid of electrodes under the glass and a small controller
that measures how a finger changes their capacitance. The controller does the hard part:
it scans the grid many times a second, finds the contacts, filters out noise and turns
each contact into a coordinate. What reaches your firmware is an I²C device with a few
registers that say how many fingers are down and where. Many controllers also pull an
interrupt line low when they have something to report, so the firmware does not have to
keep asking.

That makes touch look like Chapter 9 again, and the drivers are short. The interesting
parts are around them. The Lab Monitor's boards carry four controllers, and each reports
points in its own register layout, with its own idea of when a report is new and when
a touch has ended. The user interface above them should not care, so this chapter puts
one trait between the drivers and everything else. Above the trait, a stream of raw
points has to become intentions: a tap, a long press, a swipe to the next page. That is
a state machine with timing rules, the kind of logic that is easy to get almost right,
so it lives in a `no_std` crate with host tests for every case the chapter could think
of, and property tests for the cases it could not.

The emulator makes touch testable in a way a finger is not. A script presses, moves and
releases at exact emulated times, and the `--web` page turns your mouse into a finger
when you want to explore. The same script gives the same gestures on every run, so the
console output can be a golden file.

**In this chapter you will learn:**

- how capacitive touch controllers report points, and how four of them differ
- how to wait for touch on an interrupt line, and when polling is the better choice
- how to map a controller's coordinates to the display, for turned and round panels
- how to hide four controllers behind one `TouchController` trait
- how to recognize taps, long presses and swipes in a host-tested state machine
- how to follow several fingers by their IDs, from a script
- how to drive touch from emulator scripts and the `--web` page, and test the results

## What runs where

Every run in this chapter is emulated, in esp32sim 0.5.0, on the board the table names.

| Program | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| `ch15_touch_trace` | `waveshare-amoled18-v2`: CST820 with an interrupt line | `mosaico`: CST9220 with an interrupt line |
| `ch15_gestures` | `waveshare-lcd4b`: GT911, polled | `mosaico`: CST9220 with an interrupt line |
| `ch15_two_fingers` | `waveshare-amoled175`: CST9217 with an interrupt line, two fingers from a script | no: esp32sim gives the Mosaico's CST9220 one finger |
| `ch15_multitouch` | `custom` with an FT5x06, three fingers from a script | no: the `custom` board is the S3's in the CLI |

Touch itself has no gap between the chips: the drivers need only an I²C bus and a GPIO
input, which esp-hal 1.3.0 has on the S31, and the panels are Chapter 14's. Only the two
programs with several fingers stay on the S3, because only S3 boards in esp32sim take a
second finger. The code is in `ch15-touch-logic`, which holds the drivers, the trait,
the transform, the gesture recognizer and what the programs draw, all tested on the
host, and in `ch15-touch`, which holds the boards' wiring, the sampler and the four
programs.

## How a touch controller talks

Every controller in this chapter works the same way at heart. It scans its electrodes
on its own schedule, typically 60 to 120 times a second, and keeps the result of the
last scan in a small block of registers: a count of the contacts, then one record per
contact with an ID and the coordinates, sometimes a size or a pressure. The host reads
that block over I²C, ideally in one transaction, so that the count and the records come
from the same scan. Coordinates are the controller's own: usually the panel's pixels,
because the controller was configured for the panel at the factory, but not always.

The differences are in the details, and they are what a driver is for. The logic
crate's common types come first: a point, and the points of one report.

```rust
/// The most contacts any of the book's controllers reports at once.
pub const MAX_POINTS: usize = 5;

/// One contact on the glass, in the controller's own coordinates. `id` follows a
/// finger from the moment it lands until it lifts, so two fingers can be told
/// apart between reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TouchPoint {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

/// The contacts of one report: empty when no finger is down.
pub type Touches = heapless::Vec<TouchPoint, MAX_POINTS>;
```

`Touches` is a `heapless::Vec` with room for five points, the most any of these
controllers reports. A report is a value: no allocation, no lifetimes, cheap to copy
into a channel.

The errors follow Chapter 9's pattern: the bus's own error inside the driver's, a
`Display` that a person can read, `core::error::Error`, and a `From` conversion so that
`?` works on bus calls. Two errors are touch-specific: something answered at the address
but is not the expected chip, and a report that breaks the controller's own rules.

```rust
/// What can go wrong between a program and its touch controller. `E` is the bus's
/// own error type, as in Chapter 9.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// The bus failed: nothing answered at the address, the bus was lost, and so on.
    Bus(E),
    /// Something answered, but not the controller the driver was made for.
    WrongChip { expected: &'static str, found: u32 },
    /// A report that breaks the controller's own rules: a missing marker, or more
    /// points than it can hold.
    BadReport,
}

impl<E: i2c::Error> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(error) => write!(f, "I²C bus: {}", error.kind()),
            Self::WrongChip { expected, found } => {
                write!(f, "expected a {expected}, found ID {found:#x}")
            }
            Self::BadReport => f.write_str("a malformed touch report"),
        }
    }
}

impl<E: i2c::Error> core::error::Error for Error<E> {}

/// Lets `?` turn the bus's error into the driver's.
impl<E> From<E> for Error<E> {
    fn from(error: E) -> Self {
        Self::Bus(error)
    }
}
```

### The GT911

Goodix's GT911 is on the Waveshare ESP32-S3-Touch-LCD-4B, and on a great many other
panels: it is perhaps the most common capacitive controller on hobby boards. Its
registers have 16-bit addresses, sent high byte first, and it answers at one of two I²C
addresses, chosen by the level of its INT pin while its reset is released:

```rust
/// The GT911 takes one of two addresses, from the level of its INT pin while its
/// reset is released. esp32sim's `waveshare-lcd4b` answers at 0x14.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Address {
    /// INT low during reset: 0x5D.
    IntLow,
    /// INT high during reset: 0x14.
    IntHigh,
}

impl From<Address> for u8 {
    fn from(address: Address) -> Self {
        match address {
            Address::IntLow => 0x5d,
            Address::IntHigh => 0x14,
        }
    }
}
```

The registers the driver uses come from Goodix's programming guide, as Linux's `goodix`
driver and esp32sim's model use them:

```rust
/// Four ASCII bytes, "911" and a zero, then the firmware version, low byte first.
const PRODUCT_ID: u16 = 0x8140;
/// The configuration block's output resolution: x then y, low byte first.
const RESOLUTION: u16 = 0x8048;
/// Bit 7: a new report is ready. Bits 3 to 0: the number of points in it.
const STATUS: u16 = 0x814e;
/// The status's "buffer ready" bit.
const READY: u8 = 0x80;
/// The second point's record, right after the first's.
const SECOND_POINT: u16 = 0x8157;
/// Each point: track ID, x (2 bytes), y (2 bytes), size (2 bytes), reserved.
const POINT_BYTES: usize = 8;
```

`new` checks the product ID, four ASCII bytes that read "911" and a zero, and reads the
resolution from the configuration block. The configuration is the controller's
description of its panel; the GT911's coordinates run from 0 to that resolution, which
is why the driver reports it instead of assuming the panel's.

```rust
/// Checks the product ID at `address` and reads the resolution from the
/// configuration block.
pub async fn new(i2c: I2C, address: Address) -> Result<Self, Error<I2C::Error>> {
    let mut gt911 = Self {
        i2c,
        address: address.into(),
        resolution: (0, 0),
        firmware: 0,
        last: Touches::new(),
    };
    let mut id = [0; 6];
    gt911.read_registers(PRODUCT_ID, &mut id).await?;
    let [b'9', b'1', b'1', 0, low, high] = id else {
        let found = u32::from_le_bytes([id[0], id[1], id[2], id[3]]);
        return Err(Error::WrongChip {
            expected: "GT911",
            found,
        });
    };
    gt911.firmware = u16::from_le_bytes([low, high]);
    let mut resolution = [0; 4];
    gt911.read_registers(RESOLUTION, &mut resolution).await?;
    let [x_low, x_high, y_low, y_high] = resolution;
    gt911.resolution = (
        u16::from_le_bytes([x_low, x_high]),
        u16::from_le_bytes([y_low, y_high]),
    );
    Ok(gt911)
}
```

The pattern `[b'9', b'1', b'1', 0, low, high]` checks the ID and takes the firmware
version apart in one step; anything else falls into the `else` branch with the bytes
it found.

The GT911's one rule that every driver must follow is in its status register. Bit 7,
"buffer ready", says that a new report is waiting; bits 3 to 0 say how many points it
holds. After reading a report, the host writes 0 to the status register. Until it does,
the GT911 keeps the report it has and writes no new one, so a driver that forgets the
write sees the first touch forever.

```rust
impl<I2C: I2c> TouchController for Gt911<I2C> {
    type BusError = I2C::Error;

    /// Reads the status and the first point in one transaction, the other points
    /// only if there are more, and then clears the status: until the host does,
    /// the GT911 keeps the report and writes no new one.
    async fn read(&mut self) -> Result<Touches, Error<I2C::Error>> {
        let mut records = [0; 1 + MAX_POINTS * POINT_BYTES];
        let (head, rest) = records.split_at_mut(1 + POINT_BYTES);
        self.read_registers(STATUS, head).await?;
        let status = head[0];
        if status & READY == 0 {
            // Nothing new since the last report: the fingers are where they were.
            return Ok(self.last.clone());
        }
        let count = usize::from(status & 0x0f);
        if count > MAX_POINTS {
            self.write_register(STATUS, 0).await?;
            return Err(Error::BadReport);
        }
        if let Some(more) = rest.get_mut(..count.saturating_sub(1) * POINT_BYTES)
            && !more.is_empty()
        {
            self.read_registers(SECOND_POINT, more).await?;
        }
        self.write_register(STATUS, 0).await?;

        let (records, _) = records[1..].as_chunks::<POINT_BYTES>();
        let points = records.iter().take(count);
        self.last =
            collect(
                points.map(|&[id, x_low, x_high, y_low, y_high, ..]| TouchPoint {
                    id,
                    x: u16::from_le_bytes([x_low, x_high]),
                    y: u16::from_le_bytes([y_low, y_high]),
                }),
            );
        Ok(self.last.clone())
    }

    fn resolution(&self) -> (u16, u16) {
        self.resolution
    }
}
```

The read takes the status and the first point in one transaction of nine bytes, and the
other points only when there are some: one finger is by far the common case. When the
buffer is not ready, nothing has changed since the last report, and the driver returns
the last one. That is the difference between "no new data" and "no finger", and it
matters: a driver that returned an empty report for "not ready" would make every finger
flicker between down and up whenever the host read faster than the controller scanned.
A count over five is a corrupted report. The driver hands the buffer back anyway, so
the next scan can land, and reports the error.

### The CST820

Hynitron's CST820 is on Waveshare's ESP32-S3-Touch-AMOLED-1.8 V2. It is a one-finger
controller of the CST816 family, with 8-bit registers and a report of five bytes
starting at register 0x02: the number of fingers, then x and y, each as a high nibble
and a low byte. Its chip ID sits at 0xA7.

```rust
/// The number of fingers down, then x and y, each as a high nibble and a low byte.
const FINGERS: u8 = 0x02;
/// Chip ID, project ID and firmware version.
const CHIP_ID: u8 = 0xa7;
/// The chip ID a CST820 reports.
pub const CST820: u8 = 0xb7;
```

```rust
impl<I2C: I2c> TouchController for Cst820<I2C> {
    type BusError = I2C::Error;

    async fn read(&mut self) -> Result<Touches, Error<I2C::Error>> {
        let mut report = [0; 5];
        self.i2c
            .write_read(ADDRESS, &[FINGERS], &mut report)
            .await?;
        let [fingers, x_high, x_low, y_high, y_low] = report;
        // Only the count says whether a finger is down: the coordinates keep the
        // last position after it lifts.
        let point = (fingers & 0x0f != 0).then(|| TouchPoint {
            // The touch ID shares a byte with y's high nibble.
            id: y_high >> 4,
            x: u16::from(x_high & 0x0f) << 8 | u16::from(x_low),
            y: u16::from(y_high & 0x0f) << 8 | u16::from(y_low),
        });
        Ok(collect(point))
    }

    fn resolution(&self) -> (u16, u16) {
        self.resolution
    }
}
```

The CST820 has no status to clear and no resolution register: it reports in the panel's
pixels, and the board says what those are, so `Cst820::new` takes the resolution as an
argument. When no finger is down, the coordinate registers still hold the last position.
The driver ignores them; only the count says whether a finger is there.

### The CST9220 and the CST9217

The ESP-Mosaico's CST9220 is a newer Hynitron part, and it shows how varied "a few
registers" can be. Its registers are 16 bits wide, written as two bytes; some two-byte
writes are commands rather than addresses; and the identity block can only be read in
an "info" mode. Its sibling, the CST9217 on Waveshare's 1.75-inch round AMOLED board,
answers the same way at the same address and differs in its chip ID, so one driver,
`Cst92xx`, serves both. The layout here is the one Espressif's
`esp_lcd_touch_cst9220` driver and SensorLib's `TouchDrvCST92xx` read, as esp32sim's
shared model documents it:

```rust
/// Commands: two bytes written on their own.
const INFO_MODE: [u8; 2] = [0xd1, 0x01];
const NORMAL_MODE: [u8; 2] = [0xd1, 0x09];
/// Project ID, chip ID (both little-endian) and a 32-bit firmware version.
const PROJECT_ID: [u8; 2] = [0xd2, 0x04];
/// The resolution: x then y, little-endian.
const RESOLUTION: [u8; 2] = [0xd1, 0xf8];
/// The report: the first record, the record count, the marker, then the other
/// records.
const REPORT: [u8; 2] = [0xd0, 0x00];
/// The host's acknowledgment: the report's address and the marker.
const ACK: [u8; 3] = [0xd0, 0x00, MARKER];
const MARKER: u8 = 0xab;
/// The low nibble of a record's first byte for a finger that is down.
const PRESSED: u8 = 0x06;
const RECORD_BYTES: usize = 5;
```

The chip ID says which member answered. A `TryFrom<u16>` turns it into one of the two
the driver knows, and gives back any other number, for the error:

```rust
/// The members of the family the driver knows, by the chip ID they report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    /// 0x9217: Waveshare's 1.75-inch round AMOLED board.
    Cst9217,
    /// 0x9220: the ESP-Mosaico.
    Cst9220,
}

impl TryFrom<u16> for Chip {
    type Error = u16;

    fn try_from(id: u16) -> Result<Self, u16> {
        match id {
            0x9217 => Ok(Self::Cst9217),
            0x9220 => Ok(Self::Cst9220),
            other => Err(other),
        }
    }
}

impl Chip {
    /// The part's name, as its data sheet writes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Cst9217 => "CST9217",
            Self::Cst9220 => "CST9220",
        }
    }
}

impl fmt::Display for Chip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
```

```rust
/// Switches to info mode, reads the chip ID and the resolution, and goes back
/// to normal mode, where the controller reports touches.
pub async fn new(mut i2c: I2C) -> Result<Self, Error<I2C::Error>> {
    i2c.write(ADDRESS, &INFO_MODE).await?;
    let mut id = [0; 8];
    i2c.write_read(ADDRESS, &PROJECT_ID, &mut id).await?;
    let [_, _, chip_low, chip_high, firmware @ ..] = id;
    let chip = Chip::try_from(u16::from_le_bytes([chip_low, chip_high])).map_err(
        |found| Error::WrongChip {
            expected: "CST9217 or CST9220",
            found: u32::from(found),
        },
    )?;
    let mut resolution = [0; 4];
    i2c.write_read(ADDRESS, &RESOLUTION, &mut resolution)
        .await?;
    let [x_low, x_high, y_low, y_high] = resolution;
    i2c.write(ADDRESS, &NORMAL_MODE).await?;
    Ok(Self {
        i2c,
        chip,
        resolution: (
            u16::from_le_bytes([x_low, x_high]),
            u16::from_le_bytes([y_low, y_high]),
        ),
        firmware: u32::from_le_bytes(firmware),
    })
}
```

`let [_, _, chip_low, chip_high, firmware @ ..] = id` binds the last four bytes as an
array of four, which `u32::from_le_bytes` takes directly.

A report is a sequence of five-byte records with a twist: the record count and a marker
byte, 0xAB, sit between the first record and the others. A record packs the finger's
status and ID into its first byte, the high eight bits of x and of y into the next two,
and both low nibbles into the fourth:

```rust
/// Decodes one record: the status and the ID in the first byte, then the high
/// eight bits of x and of y, then the low four bits of each in one byte. `None`
/// for a finger that is not down.
fn decode(
    &[status, x_high, y_high, low, _pressure]: &[u8; RECORD_BYTES],
) -> Option<TouchPoint> {
    (status & 0x0f == PRESSED).then(|| TouchPoint {
        id: status >> 4,
        x: u16::from(x_high) << 4 | u16::from(low >> 4),
        y: u16::from(y_high) << 4 | u16::from(low & 0x0f),
    })
}
```

```rust
impl<I2C: I2c> TouchController for Cst92xx<I2C> {
    type BusError = I2C::Error;

    /// Reads every record in one transaction and acknowledges the report.
    async fn read(&mut self) -> Result<Touches, Error<I2C::Error>> {
        let mut report = [0; 2 + MAX_POINTS * RECORD_BYTES];
        self.i2c.write_read(ADDRESS, &REPORT, &mut report).await?;
        self.i2c.write(ADDRESS, &ACK).await?;

        // The first record, the count and the marker, then the other records.
        let Some((first, [count, marker, others @ ..])) =
            report.split_first_chunk::<RECORD_BYTES>()
        else {
            return Err(Error::BadReport);
        };
        let count = usize::from(count & 0x7f);
        if *marker != MARKER || count > MAX_POINTS {
            return Err(Error::BadReport);
        }
        let (others, _) = others.as_chunks::<RECORD_BYTES>();
        let records = core::iter::once(first).chain(others).take(count);
        Ok(collect(records.filter_map(decode)))
    }

    fn resolution(&self) -> (u16, u16) {
        self.resolution
    }
}
```

`split_first_chunk::<5>` gives the first record as a `&[u8; 5]` and the rest as a slice,
which a slice pattern splits into the count, the marker and the other records;
`as_chunks::<5>` cuts those into arrays. The marker is the driver's check that it read
a real report: a bus glitch or a controller still starting up gives bytes without it.
After every read, the host acknowledges the report by writing its address and the
marker.

Each record carries its finger's ID in its first byte, and the CST9217 on the 1.75-inch
board reports two fingers that way: the first record, the count and the marker, then
the second record.

### The FT5x06

FocalTech's FT5x06 family is the fourth, and the one that reports up to five fingers.
None of esp32sim's boards for the book's two chips has one built in, but the `custom`
board can carry one (`--device 0:0x38:ft5x06`), and it is on many panels sold for hobby
boards. TD_STATUS at 0x02 holds the count, and five records of six bytes follow:

```rust
/// TD_STATUS: the number of points, in bits 3 to 0. The records follow.
const TD_STATUS: u8 = 0x02;
/// ID_G_CIPHER: which chip of the family.
const CHIP: u8 = 0xa3;
/// ID_G_FT5201ID: the vendor, 0x11 for FocalTech.
const VENDOR: u8 = 0xa8;
pub const FOCALTECH: u8 = 0x11;
/// Each point: event and x, x, ID and y, y, weight, area.
const RECORD_BYTES: usize = 6;
/// The event in bits 7 and 6 of a record's first byte: 1 is "lift up", 3 is "no
/// event"; 0 ("press down") and 2 ("contact") are a finger on the glass.
const LIFT_UP: u8 = 1;
const NO_EVENT: u8 = 3;
```

```rust
/// Decodes one record, or `None` for a finger that lifted or an empty slot.
fn decode(
    &[event_x, x_low, id_y, y_low, _weight, _area]: &[u8; RECORD_BYTES],
) -> Option<TouchPoint> {
    let event = event_x >> 6;
    (!matches!(event, LIFT_UP | NO_EVENT)).then(|| TouchPoint {
        id: id_y >> 4,
        x: u16::from(event_x & 0x0f) << 8 | u16::from(x_low),
        y: u16::from(id_y & 0x0f) << 8 | u16::from(y_low),
    })
}
```

The record's two top bits are an event: "press down" and "contact" mean a finger on the
glass, "lift up" means the finger just left, and "no event" marks an empty slot. The
`read` takes the count and all five records in one transaction of 31 bytes, and keeps
the records whose event is a finger.

### Four controllers side by side

| Controller | Board | Address | Report | A report ends with |
| --- | --- | --- | --- | --- |
| GT911 | `waveshare-lcd4b` | 0x14 or 0x5D | status, then 8 bytes a point, up to 5 | the host writing 0 to the status |
| CST820 | `waveshare-amoled18-v2` | 0x15 | count, then x and y, one finger | nothing |
| CST9220, CST9217 | `mosaico`, `waveshare-amoled175` | 0x5A | records of 5 bytes, count and marker after the first | the host writing an acknowledgment |
| FT5x06 | `custom` | 0x38 to 0x3E | count, then 6 bytes a point, up to 5 | nothing |

> [!NOTE]
> **Emulator:** each model answers what its driver reads, with one finger except the
> CST9217's two and the FT5x06's five. The GT911, CST820 and CST92xx models report the
> finger as it is when the firmware reads, with one exception: a tap that lifts before
> its press was read is kept, and reported once as down, at its last position, then as
> up. On the Mosaico and the 1.75-inch board, the interrupt line falls again every
> millisecond until the release has been read, so a driver that reads once per falling
> edge gets both reports. (Until pull request #458, merged on 8 December 2026, the
> CST9220's model kept no such tap: one that lifted between two reads was never seen.)
> The FT5x06 model holds five slots, and the `custom` board passes it the script's
> touches, contacts 0 to 4, and the page's pointer as contact 0. Its identity reads 0x55
> (FT5x06) from FocalTech (0x11).

### Testing the drivers on a mock bus

The drivers are generic over `embedded-hal-async`'s `I2c`, so Chapter 10's mock bus
checks them on the host, byte for byte. The answers in these tests are the bytes
esp32sim's models give, which keeps the host tests and the emulated runs honest with
each other. The GT911's status rule, tested:

```rust
#[test]
fn the_gt911_reads_a_point_and_clears_the_status() {
    let mut expected = gt911_identity().to_vec();
    expected.extend([
        // Ready, one point: track 0 at (0x0167, 0x01bf), size 20.
        Transaction::write_read(
            GT911,
            vec![0x81, 0x4e],
            vec![0x81, 0, 0x67, 0x01, 0xbf, 0x01, 20, 0, 0],
        ),
        // The host hands the buffer back.
        Transaction::write(GT911, vec![0x81, 0x4e, 0x00]),
        // Not ready: nothing new, and nothing to clear.
        Transaction::write_read(GT911, vec![0x81, 0x4e], vec![0x00; 9]),
    ]);
    let mut gt911 = block_on(Gt911::new(Mock::new(&expected), gt911::Address::IntHigh))
        .expect("a GT911");
    assert_eq!((gt911.resolution(), gt911.firmware()), ((480, 480), 0x1060));

    let first = block_on(gt911.read()).expect("a report");
    assert_eq!(first.as_slice(), [point(0, 0x167, 0x1bf)]);
    // The last report stands until a new one is ready.
    let second = block_on(gt911.read()).expect("no new report");
    assert_eq!(second, first);
    gt911.release().done();
}
```

The mock fails the test if the driver skips the write that clears the status, or makes
it when the buffer was not ready. The CST9220's test checks the packed nibbles with a
point whose x and y differ in every nibble, (300, 123), and the acknowledgment after
each report; the CST9217's and the FT5x06's check two fingers in one report:

```rust
#[test]
fn the_cst9217_reports_two_contacts_by_their_numbers() {
    let expected = [
        Transaction::write(0x5a, vec![0xd1, 0x01]),
        Transaction::write_read(
            0x5a,
            vec![0xd2, 0x04],
            vec![0x54, 0x68, 0x17, 0x92, 1, 0, 0, 0],
        ),
        Transaction::write_read(0x5a, vec![0xd1, 0xf8], vec![0xd2, 1, 0xd2, 1]),
        Transaction::write(0x5a, vec![0xd1, 0x09]),
        // Contact 0 at (365, 165) first, then the count and the marker, then
        // contact 1 at (100, 300): its ID, 1, is in the high nibble of 0x16.
        Transaction::write_read(0x5a, vec![0xd0, 0x00], {
            let mut report = vec![0x06, 0x16, 0x0a, 0xd5, 0, 2, 0xab];
            report.extend([0x16, 0x06, 0x12, 0x4c, 0]);
            report.resize(27, 0);
            report
        }),
        Transaction::write(0x5a, vec![0xd0, 0x00, 0xab]),
    ];
    let mut cst9217 = block_on(Cst92xx::new(Mock::new(&expected))).expect("a CST9217");
    assert_eq!(cst9217.chip(), Chip::Cst9217);
    assert_eq!(cst9217.resolution(), (466, 466));
    let both = block_on(cst9217.read()).expect("two fingers");
    assert_eq!(both.as_slice(), [point(0, 365, 165), point(1, 100, 300)]);
    cst9217.release().done();
}
```

The file has ten tests in all, run with `cargo test -p ch15-touch-logic`.

## One trait for four controllers

The programs above the drivers need one thing from a controller: the points down now.
That is the trait:

```rust
/// A touch controller: something that reports where the fingers are now.
///
/// `read` asks the controller for its latest report. A controller with an
/// interrupt line says when a report is worth reading; one without is polled. Either
/// way the caller decides when to call `read`, so the trait says nothing about
/// waiting.
// The futures need not be `Send`: Embassy runs each task on one executor, and the
// book's tasks never move between cores. `embedded-hal-async` allows the same lint.
#[allow(async_fn_in_trait)]
pub trait TouchController {
    /// The bus's own error, inside the driver's [`Error`].
    type BusError: i2c::Error;

    /// The contacts down now, in the controller's coordinates.
    async fn read(&mut self) -> Result<Touches, Error<Self::BusError>>;

    /// The range of the controller's coordinates: `x` from 0 to `width - 1`, `y`
    /// from 0 to `height - 1`.
    fn resolution(&self) -> (u16, u16);
}
```

`read` is an `async fn` in a trait, which Rust has allowed since 1.75. The compiler
warns about it in a public trait (the `async_fn_in_trait` lint) because the futures it
returns cannot be required to be `Send`, so a caller cannot move them to another thread.
Embassy runs each task on one executor and never moves its futures, so that does not
matter here; `embedded-hal-async` allows the same lint for the same reason.

The associated type `BusError` keeps the bus's own error in the driver's error, as
Chapter 9 did, without a `Box<dyn Error>` the chip has no heap for. `resolution`
gives the range of the controller's coordinates, which the next sections need to map
them onto the display.

Notice what the trait leaves out. It says nothing about waiting for a touch, because
waiting depends on the board: whether the controller's interrupt line is wired, to
which pin, and what the line does. It says nothing about the display either. Keeping
the trait to "what is down now" lets the four drivers stay small, under 180 lines each
with their comments, and keeps the board's wiring out of them.

## Interrupt or poll

When should the firmware read the controller? There are two answers. If the
controller's interrupt line is wired to a GPIO, the firmware can sleep until the line
says there is something to read. If it is not, the firmware reads on a timer and asks
the controller each time whether anything changed. The chapter's sampler does both, the
same way for every board:

```rust
/// How often a finger on the glass is sampled: about 66 times a second, a little
/// faster than the panels redraw.
pub const SAMPLE_PERIOD: Duration = Duration::from_millis(15);
```

```rust
/// How the sampler learns that a report is worth reading.
pub enum Wake {
    /// The controller holds this line low while a finger is down.
    Interrupt(Input<'static>),
    /// No line: read every [`SAMPLE_PERIOD`].
    Poll(Ticker),
}

impl Wake {
    /// Polling, on a ticker that starts now.
    pub fn poll() -> Self {
        Wake::Poll(Ticker::every(SAMPLE_PERIOD))
    }
}
```

```rust
/// A touch controller, how to wait for it, and where its points go.
pub struct Sampler<C> {
    controller: C,
    wake: Wake,
    transform: Transform,
    /// On a round panel, the glass: points outside it are dropped.
    round: Option<Round>,
    touching: bool,
}

impl<C: TouchController> Sampler<C> {
    pub fn new(controller: C, wake: Wake, transform: Transform) -> Self {
        Self {
            controller,
            wake,
            transform,
            round: None,
            touching: false,
        }
    }

    /// Drops the points outside `round`.
    #[must_use]
    pub fn on_round_glass(mut self, round: Round) -> Self {
        self.round = Some(round);
        self
    }

    /// Waits until a report is worth reading, then reads it.
    pub async fn next(&mut self) -> Result<Report, Error<C::BusError>> {
        self.wait().await;
        self.read().await
    }

    /// Waits until a report is worth reading: on the line while no finger is
    /// down, a sample period while one is. Dropping the future is harmless, so a
    /// caller can put a timeout on this part.
    pub async fn wait(&mut self) {
        match &mut self.wake {
            Wake::Interrupt(line) if !self.touching => {
                // Some controllers keep the line low a moment after a finger
                // lifts, so that the host reads the release: wait for it to end
                // before waiting for the next touch.
                line.wait_for_high().await;
                line.wait_for_low().await;
            }
            Wake::Interrupt(_) => Timer::after(SAMPLE_PERIOD).await,
            Wake::Poll(ticker) => ticker.next().await,
        }
    }

    /// Reads the controller's report now.
    pub async fn read(&mut self) -> Result<Report, Error<C::BusError>> {
        let touches = self.controller.read().await?;
        self.touching = !touches.is_empty();
        Ok(Report {
            at_ms: Instant::now().as_millis(),
            points: self.place(&touches),
        })
    }

    /// Whether a finger was down at the last report.
    pub fn is_touching(&self) -> bool {
        self.touching
    }
```

With an interrupt line, the sampler sleeps on it while no finger is down. When one
lands, the controller pulls the line low, `wait_for_low` returns (Chapter 5's async
GPIO: the task sleeps, and the GPIO interrupt wakes it), and the sampler reads. While
the finger stays down, the sampler reads every 15 ms on a timer, because the line stays
low and has nothing more to say. When a read finds no finger, the sampler goes back to
the line.

The `wait_for_high` before `wait_for_low` handles a detail of the Mosaico's controller.
Its line is low while a finger is down and for a millisecond after it lifts, so that the
host is sure to read the release. If the sampler waited for "low" right after reading
the release, it would find the line still low and read again, for a millisecond's worth
of pointless reads. Waiting for "high" first skips that. On the 1.8-inch AMOLED board,
whose line rises as soon as the finger lifts, `wait_for_high` returns at once.

The waiting and the reading are two methods for a reason. A program that wants to stop
after a while without touches puts a timeout on the wait, as the next sections do with
`with_timeout`. Canceling a wait is harmless: the GPIO driver stops listening and that
is all. Canceling a read halfway through an I²C transaction would leave the bus driver
in the middle of a transfer. With the two apart, a timeout can only ever cut a wait.

The boards wire it like this:

```rust
/// Starts the panel, then the CST820, which reports in the panel's pixels.
pub async fn start(parts: Parts) -> Result<Board, Error> {
    let screen = AmoledScreen::new(amoled(parts.display).await?);
    let size = screen.size();
    let resolution = (
        u16::try_from(size.width).map_err(|_| Error::Config)?,
        u16::try_from(size.height).map_err(|_| Error::Config)?,
    );
    let i2c = I2c::new(
        parts.i2c,
        Config::default().with_frequency(Rate::from_khz(400)),
    )
    .map_err(|_| Error::Config)?
    .with_sda(parts.sda)
    .with_scl(parts.scl)
    .into_async();
    let cst820 = Cst820::new(i2c, resolution).await?;
    let about = About {
        chip: "CST820",
        firmware: u32::from(cst820.firmware()),
        resolution: cst820.resolution(),
        wake: "interrupt on GPIO 21",
    };
    // The controller only pulls the line low: the pin's pull-up holds it high.
    let line = Input::new(parts.interrupt, InputConfig::default().with_pull(Pull::Up));
    let transform = Transform::new(cst820.resolution(), size);
    let touch = Sampler::new(cst820, Wake::Interrupt(line), transform);
    Ok(Board {
        screen,
        touch,
        about,
    })
}
```

```rust
/// Powers and starts the panel, then the CST9220. The glass is round: points
/// outside the circle are dropped.
pub async fn start(parts: Parts) -> Result<Board, Error> {
    let screen = AmoledScreen::new(amoled(parts.display).await?);
    let size = screen.size();
    let i2c = I2c::new(
        parts.i2c,
        Config::default().with_frequency(Rate::from_khz(400)),
    )
    .map_err(|_| Error::Config)?
    .with_sda(parts.sda)
    .with_scl(parts.scl)
    .into_async();
    let cst9220 = Cst92xx::new(i2c).await?;
    let about = About {
        chip: cst9220.chip().name(),
        firmware: cst9220.firmware(),
        resolution: cst9220.resolution(),
        wake: "interrupt on GPIO 6",
    };
    let line = Input::new(parts.interrupt, InputConfig::default().with_pull(Pull::Up));
    let transform = Transform::new(cst9220.resolution(), size);
    let touch = Sampler::new(cst9220, Wake::Interrupt(line), transform)
        .on_round_glass(Round::inscribed(size));
    Ok(Board {
        screen,
        touch,
        about,
    })
}
```

The pin is configured with a pull-up, because many touch controllers only ever drive
their interrupt line low and leave it floating otherwise (the emulator drives the level
either way).

> [!NOTE]
> **Emulator:** `waveshare-amoled18-v2` drives GPIO 21 low while the CST820's finger
> is down and high when it lifts. `mosaico` drives GPIO 6 low while touched, pulses it
> high and low again for each new position, and lets it rise a millisecond after a
> release. `waveshare-lcd4b`'s board model gives the GT911 no interrupt line, so it is
> polled.

### Polling the GT911

The 4-inch board's GT911 is polled every 15 ms, on a `Ticker` so that the rate does not
drift with the time each read takes. The GT911 is a good controller to poll: its
"buffer ready" bit says whether a scan produced something new, so most polls are one
nine-byte read and no parsing.

Polling costs something the interrupt does not: 66 I²C transactions a second even when
nobody touches the panel, and a CPU that wakes 66 times a second to make them. On a
wall panel that is always powered, that is nothing. On a battery device it keeps the
chip from sleeping, which matters in Chapter 23. The interrupt costs nothing while the
glass is untouched.

### What the sampling period costs

The two ways differ in latency too, and the chapter's golden files show it. The gesture
program runs the same swipes on the S3's polled GT911 and on the S31's CST9220 with its
interrupt line. The script moves the finger from (360, 240) to (120, 240) in 200 ms, a
new position every 10 ms. The second swipe, as each chip saw it:

```text
gesture: swipe left from (348, 240) to (120, 240)     # S3, GT911, polled
gesture: swipe left from (360, 240) to (132, 240)     # S31, CST9220, interrupt
```

The polled GT911 missed where the finger landed: its polls fall every 15 ms whatever
the finger does, the first one after the landing came up to 15 ms later, and by then
the finger had moved one step. The interrupt caught the landing at once. At the other
end it is the other way round. Once a finger is down, the interrupt-driven sampler
sleeps 15 ms after each read, so each of its periods is 15 ms plus the read and
whatever else ran in between, and its samples drift against the script's 10 ms steps.
The finger lifted before the sample that would have seen its last position, so the
last 10 ms of the swipe were never seen. The GT911's fixed grid happened to put a poll
in that last step; on the other swipes the grid falls elsewhere, and the golden file
below has swipes where the GT911 saw both ends.

Neither loss matters for a swipe, and that is the point: a gesture recognizer must work
with samples that start a little late and end a little early. A recognizer that needed
the exact first and last points would work in a test of its own and fail on every real
board.

### Sharing the bus

On the 4-inch board, the GT911 shares I2C0 with the TCA9554 expander that woke the RGB
panel in Chapter 14, and with the board's audio codecs. Two tasks that both
use one bus need an arbiter, and Chapter 6 showed the usual one: a mutex around the bus,
with `embassy-embedded-hal`'s `I2cDevice` taking it for each transaction. It works, but
it costs a lock per transaction, and a task that holds the lock across an `.await` that
waits for something else blocks every other device on the bus.

This chapter's programs need no arbiter, because their two users of the bus never
overlap. The expander is used once, at start-up, to send the panel its init sequence;
after that, only the touch controller talks on the bus. So the board's `start` hands
the bus over: `panel_on` gives it back when the panel is awake, and `Gt911::new` takes
it.

```rust
/// Wakes the panel through the expander, starts the scanout, and hands the I²C
/// bus on to the GT911: from then on the touch controller is the bus's only user.
/// Call it once: its buffers are static.
pub async fn start(parts: Parts) -> Result<Board, Error> {
    let display = rgb::lcd4b(parts.display)?;
    let (i2c, _commands) = rgb::panel_on(display.i2c).await?;

    let psram = Psram::new(parts.psram, PsramConfig::default());
    esp_alloc::psram_allocator!(&psram);
    let front = framebuffer();
    let scanout =
        Scanout::start(display.dpi, DESCRIPTORS.take(), BLOCKS.take(), front)?;
    let screen = RgbScreen {
        scanout,
        back: framebuffer(),
    };

    let gt911 = Gt911::new(i2c, Address::IntHigh).await?;
    let about = About {
        chip: "GT911",
        firmware: u32::from(gt911.firmware()),
        resolution: gt911.resolution(),
        wake: "polled every 15 ms",
    };
    let transform = Transform::new(gt911.resolution(), screen.size());
    let touch = Sampler::new(gt911, Wake::poll(), transform);
    Ok(Board {
        screen,
        touch,
        about,
    })
}
```

From then on, the touch task owns the GT911 and with it the bus, and Rust's ownership
says so: nothing else can reach the bus without the driver's `release`. When the Lab
Monitor later reads the codec or sensors on the same bus, they will come to this task
with their requests, or the bus will move behind a mutex. Chapter 25, where the codec
and the sensors join the touch controller, chooses the mutex.

## Coordinates, rotation and offsets

A controller's coordinates are not always the display's. The controller may report in
a different resolution (some report 0 to 4095 whatever the panel), the panel may be
mounted turned relative to the controller's axes, or the program may draw its picture
turned on the panel, a portrait user interface on a landscape panel, say. Each case is
a scale, a swap of the axes, and a mirror of either axis. The logic crate holds them in
one value, set once per board:

```rust
/// How the program's picture is turned on the panel, clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    /// The picture's top edge along the panel's top edge.
    #[default]
    Deg0,
    /// A quarter turn: the picture's top edge runs down the panel's right side.
    Deg90,
    /// Upside down.
    Deg180,
    /// Three quarters: the picture's top edge runs up the panel's left side.
    Deg270,
}
```

```rust
/// Maps a controller's points onto the display: first scaled from the
/// controller's resolution to the panel's, then the axes swapped, then each
/// mirrored, in the display's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transform {
    /// The controller's resolution, as it reports it.
    pub controller: (u16, u16),
    /// The display's size: the panel's, or the panel's turned by a quarter.
    pub display: Size,
    pub swap_xy: bool,
    pub mirror_x: bool,
    pub mirror_y: bool,
}

impl Transform {
    /// A controller whose axes are the display's, up to a scale.
    pub const fn new(controller: (u16, u16), display: Size) -> Self {
        Self {
            controller,
            display,
            swap_xy: false,
            mirror_x: false,
            mirror_y: false,
        }
    }

    /// A controller whose axes are the panel's, under a picture turned by
    /// `rotation`: the display's size is the panel's, swapped for a quarter turn.
    pub const fn rotated(
        controller: (u16, u16),
        panel: Size,
        rotation: Rotation,
    ) -> Self {
        let (swap_xy, mirror_x, mirror_y) = match rotation {
            Rotation::Deg0 => (false, false, false),
            Rotation::Deg90 => (true, false, true),
            Rotation::Deg180 => (false, true, true),
            Rotation::Deg270 => (true, true, false),
        };
        let display = if swap_xy {
            Size::new(panel.height, panel.width)
        } else {
            panel
        };
        Self {
            controller,
            display,
            swap_xy,
            mirror_x,
            mirror_y,
        }
    }

    /// Where `point` is on the display, or `None` if it is outside the
    /// controller's range.
    pub fn apply(&self, point: TouchPoint) -> Option<Point> {
        let (width, height) = self.controller;
        if point.x >= width || point.y >= height {
            return None;
        }
        // The panel's axes, before any swap.
        let (across, down) = if self.swap_xy {
            (self.display.height, self.display.width)
        } else {
            (self.display.width, self.display.height)
        };
        let scale =
            |value: u16, from: u16, to: u32| u32::from(value) * to / u32::from(from);
        let x = scale(point.x, width, across);
        let y = scale(point.y, height, down);
        let (mut x, mut y) = if self.swap_xy { (y, x) } else { (x, y) };
        if self.mirror_x {
            x = self.display.width - 1 - x;
        }
        if self.mirror_y {
            y = self.display.height - 1 - y;
        }
        Some(Point::new(i32::try_from(x).ok()?, i32::try_from(y).ok()?))
    }
}
```

The order matters. The scale comes first, in the panel's own axes, because that is the
space the controller reports in. The swap comes next, and the mirrors last, in the
display's size: after a quarter turn the display is as wide as the panel is tall.
Getting the order wrong works for square panels and fails for every other, which is why
the host test uses a 480 × 272 panel and checks the four corners for each rotation:

```rust
/// A 480 × 272 panel whose controller reports in its own pixels, and the
/// display corners its four corners land on: top left, top right, bottom
/// right, bottom left of the panel.
fn corners(rotation: Rotation) -> [Option<Point>; 4] {
    let panel = Size::new(480, 272);
    let transform = Transform::rotated((480, 272), panel, rotation);
    [at(0, 0), at(479, 0), at(479, 271), at(0, 271)].map(|p| transform.apply(p))
}

#[test]
fn the_four_corners_land_where_the_picture_is_turned() {
    let p = |x, y| Some(Point::new(x, y));
    assert_eq!(
        corners(Rotation::Deg0),
        [p(0, 0), p(479, 0), p(479, 271), p(0, 271)]
    );
    // A quarter turn: the panel's top right is the picture's top left.
    assert_eq!(
        corners(Rotation::Deg90),
        [p(0, 479), p(0, 0), p(271, 0), p(271, 479)]
    );
    assert_eq!(
        corners(Rotation::Deg180),
        [p(479, 271), p(0, 271), p(0, 0), p(479, 0)]
    );
    assert_eq!(
        corners(Rotation::Deg270),
        [p(271, 0), p(271, 479), p(0, 479), p(0, 0)]
    );
}
```

A quarter turn clockwise puts the picture's top edge down the panel's right side, so
the panel's top-right corner is the picture's top-left, (0, 0). Four corners and four
rotations pin the whole transform: any swapped flag moves at least one corner.

The chapter's boards need no turn but one: the 1.75-inch AMOLED board's sensor sits half
a turn from its panel, which the two-finger program below undoes with
`Rotation::Deg180`. The other controllers report in the panel's pixels, so each of those
boards' transforms is `Transform::new` from the controller's resolution to the panel's
size, which here is a check more than a change: if a GT911's configuration said
800 × 480 on a 480 × 480 panel, the scale would fix it. Exercise 1 turns the gesture
pages a quarter.

### Round panels

The Mosaico's panel is round: a 480 × 480 controller under a circle of glass. Points
outside the circle cannot come from a finger, and a program that treats the panel as a
dial wants points as an angle and a distance from the center rather than x and y.

```rust
/// A round panel's glass: the largest circle in its square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Round {
    pub center: Point,
    pub radius: u32,
}

/// A point as seen from the center of a round panel: how far out, and at which
/// angle, in degrees clockwise from 12 o'clock, as a dial counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Polar {
    pub distance: u32,
    pub degrees: u16,
}

impl Round {
    /// The circle inscribed in a panel of `size`.
    pub fn inscribed(size: Size) -> Self {
        let half = |side: u32| i32::try_from(side / 2).unwrap_or(i32::MAX);
        Self {
            center: Point::new(half(size.width), half(size.height)),
            radius: size.width.min(size.height) / 2,
        }
    }

    /// Whether `point` is on the glass.
    pub fn contains(&self, point: Point) -> bool {
        let offset = point - self.center;
        let squared = |v: i32| i64::from(v) * i64::from(v);
        squared(offset.x) + squared(offset.y) <= i64::from(self.radius).pow(2)
    }

    /// `point` in polar coordinates around the center.
    pub fn polar(&self, point: Point) -> Polar {
        // Pixel offsets are far below 2^24, so `f32` holds them exactly.
        let dx = (point.x - self.center.x) as f32;
        let dy = (point.y - self.center.y) as f32;
        let distance = libm::sqrtf(dx * dx + dy * dy);
        // atan2 counts from 3 o'clock, counter-clockwise, with y up; swapping its
        // arguments and turning y down gives 12 o'clock, clockwise.
        let degrees = libm::atan2f(dx, -dy).to_degrees();
        let degrees = if degrees < 0.0 {
            degrees + 360.0
        } else {
            degrees
        };
        Polar {
            // `as` from a float saturates, and both values are in range.
            distance: libm::roundf(distance) as u32,
            degrees: libm::roundf(degrees) as u16 % 360,
        }
    }
}
```

`atan2` counts from 3 o'clock, counter-clockwise, with y pointing up. A dial counts from
12 o'clock, clockwise, with y pointing down, the screen's way. Calling `atan2f(dx, -dy)`
instead of `atan2f(dy, dx)` turns one convention into the other. The Mosaico's sampler
drops points off the glass with `on_round_glass`, and Exercise 2 builds a dial from
`polar`.

> [!NOTE]
> **Emulator:** the `--web` page can show a panel turned (the panel header's selector,
> or `?rotate=` in the address). It maps the pointer back to panel coordinates before
> the touch reaches the model, so the firmware sees the same points as from a script,
> whatever the page shows.

## From points to gestures

A gesture recognizer sees a sequence of samples (time, and where the finger is if it is
down) and decides, as early as it safely can, what the user meant. A tap is a short
contact that did not move far. A long press is a contact that stayed still past a time
limit, and it must fire while the finger is still down, or the user lifts it wondering
whether anything happened. A swipe moved far enough, fast enough, mostly along one
axis. Each rule has a threshold, and the hard cases sit between them: a tap with a
little drift, a slow swipe, a long press that starts to move. A state machine with
explicit states makes each case a transition you can name and test.

```rust
/// One look at the glass: when, and where the finger is, or `None` if no finger
/// is down. Only one finger counts; a second one is ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub at_ms: u64,
    pub point: Option<Point>,
}

/// Which way a swipe went, in display coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// What the user meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    /// A short touch that stayed in place, reported when the finger lifts.
    Tap(Point),
    /// A touch that stayed in place for long enough, reported while the finger is
    /// still down.
    LongPress(Point),
    /// A quick stroke, mostly along one axis, reported when the finger lifts.
    Swipe {
        direction: Direction,
        from: Point,
        to: Point,
    },
}
```

The sample carries its time. The recognizer never reads a clock, so a test decides
exactly when everything happens, and the firmware passes the time it read the report
at. The thresholds are data:

```rust
/// The rules' numbers. Pixels are display pixels: on a denser panel, raise the
/// distances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
    /// How far a finger may drift and still be "in place".
    pub slop: u32,
    /// How long a touch in place lasts before it is a long press.
    pub long_press_ms: u64,
    /// How far a swipe must go along its axis.
    pub swipe_distance: u32,
    /// How long a swipe may take, from landing to lifting.
    pub swipe_ms: u64,
}

impl Thresholds {
    /// Starting values for the book's panels: tune them on the board.
    pub const DEFAULT: Self = Self {
        slop: 12,
        long_press_ms: 600,
        swipe_distance: 80,
        swipe_ms: 500,
    };
}

impl Default for Thresholds {
    fn default() -> Self {
        Self::DEFAULT
    }
}
```

Twelve pixels of slop is 1 to 2 mm on the book's panels, enough for the tremor of a
finger held still. 600 ms is on the slow side for a long press, so that a deliberate tap
is never taken for one. A swipe must cover 80 pixels in half a second. These are
starting points: tune them on the real panel, with real users.

The states:

```rust
/// Where the recognizer is between samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// No finger down.
    Idle,
    /// A finger down since `since_ms`, still within `slop` of where it landed.
    Pressed { since_ms: u64, origin: Point },
    /// A long press was reported; nothing more until the finger lifts.
    Held,
    /// A finger that left the slop circle: a swipe or a drag, decided on lifting.
    Moving {
        since_ms: u64,
        origin: Point,
        last: Point,
    },
}
```

And the transitions, all in one `match` on the state and whether a finger is down:

```rust
/// Takes the next sample, and returns a gesture if this sample completes one.
pub fn update(&mut self, sample: Sample) -> Option<Gesture> {
    let Thresholds {
        slop,
        long_press_ms,
        ..
    } = self.thresholds;
    let (next, gesture) = match (self.state, sample.point) {
        (State::Idle, None) => (State::Idle, None),
        (State::Idle, Some(origin)) => (
            State::Pressed {
                since_ms: sample.at_ms,
                origin,
            },
            None,
        ),
        (State::Pressed { since_ms, origin }, Some(point)) => {
            if distance_squared(origin, point) > u64::from(slop).pow(2) {
                let moving = State::Moving {
                    since_ms,
                    origin,
                    last: point,
                };
                (moving, None)
            } else if sample.at_ms.saturating_sub(since_ms) >= long_press_ms {
                (State::Held, Some(Gesture::LongPress(origin)))
            } else {
                (self.state, None)
            }
        }
        (State::Pressed { since_ms, origin }, None) => {
            // A finger held in place for long, whose samples were lost before
            // the recognizer saw the time pass: late, but a long press.
            let gesture = if sample.at_ms.saturating_sub(since_ms) >= long_press_ms
            {
                Gesture::LongPress(origin)
            } else {
                Gesture::Tap(origin)
            };
            (State::Idle, Some(gesture))
        }
        (State::Held, Some(_)) => (State::Held, None),
        (State::Held, None) => (State::Idle, None),
        (
            State::Moving {
                since_ms, origin, ..
            },
            Some(last),
        ) => (
            State::Moving {
                since_ms,
                origin,
                last,
            },
            None,
        ),
        (
            State::Moving {
                since_ms,
                origin,
                last,
            },
            None,
        ) => {
            let duration = sample.at_ms.saturating_sub(since_ms);
            (State::Idle, self.swipe(origin, last, duration))
        }
    };
    self.state = next;
    gesture
}
```

Read it as a table. From `Idle`, a finger makes `Pressed`, remembering when and where.
In `Pressed`, a finger that leaves the slop circle makes `Moving`; one that stays past
the long-press time fires `LongPress` and makes `Held`; a lift fires `Tap`. `Held`
ignores everything until the lift, so a long press that then drifts is still only a
long press. `Moving` follows the finger and decides at the lift.

Two transitions deserve a second look. A lift from `Pressed` after the long-press time
has passed can happen when samples are lost: the finger was held long enough, but the
recognizer never saw a sample that said so. It reports a late long press rather than a
tap, because the user held the finger still for long, and that is what they meant. The
other is the time arithmetic: `saturating_sub` instead of `-`, so a sample that comes
with an earlier time than the one before (a clock adjusted, a bug elsewhere) cannot
make the recognizer panic.

The decision at the lift:

```rust
/// A stroke from `from` to `to` in `duration_ms` is a swipe if it went far
/// enough, fast enough, and at least twice as far along one axis as along the
/// other. Anything else is a drag, which is no gesture.
fn swipe(&self, from: Point, to: Point, duration_ms: u64) -> Option<Gesture> {
    let delta = to - from;
    let (horizontal, vertical) = (delta.x.unsigned_abs(), delta.y.unsigned_abs());
    let (major, minor) = (horizontal.max(vertical), horizontal.min(vertical));
    if major < self.thresholds.swipe_distance
        || duration_ms > self.thresholds.swipe_ms
        || major < 2 * minor
    {
        return None;
    }
    let direction = match (horizontal > vertical, delta.x < 0, delta.y < 0) {
        (true, true, _) => Direction::Left,
        (true, false, _) => Direction::Right,
        (false, _, true) => Direction::Up,
        (false, _, false) => Direction::Down,
    };
    Some(Gesture::Swipe {
        direction,
        from,
        to,
    })
}
```

"At least twice as far along one axis as along the other" keeps diagonal strokes out:
a stroke up to about 26° from an axis counts, one at 30° does not. A stroke that fails
any test is a drag: the recognizer reports nothing, which is the right answer for a
recognizer of discrete gestures. Dragging a slider is a different job, done with the
raw points, and in Chapter 16 by LVGL.

### Testing the recognizer

The tests build whole contacts from points and a sampling period:

```rust
/// Samples every `step_ms` along `points`, from time `start_ms`, then one with
/// no finger: a whole contact, as a touch task would see it.
fn contact(start_ms: u64, step_ms: u64, points: &[Point]) -> Vec<Sample> {
    let times = (0..).map(|index| start_ms + index * step_ms);
    let places = points.iter().map(|&point| Some(point)).chain([None]);
    times
        .zip(places)
        .map(|(at_ms, point)| Sample { at_ms, point })
        .collect()
}

/// Every gesture the samples complete, in order.
fn gestures(samples: &[Sample]) -> Vec<Gesture> {
    let mut recognizer = Recognizer::default();
    samples
        .iter()
        .filter_map(|&sample| recognizer.update(sample))
        .collect()
}

/// `count` points from `from` to `to`, evenly spaced.
fn line(from: Point, to: Point, count: i32) -> Vec<Point> {
    (0..count)
        .map(|i| from + (to - from) * i / (count - 1).max(1))
        .collect()
}
```

Then each rule gets a case, written as a sentence:

```rust
#[test]
fn a_short_touch_in_place_is_a_tap() {
    let p = Point::new(100, 100);
    let samples = contact(0, 15, &[p, p + Point::new(3, -2), p]);
    assert_eq!(gestures(&samples), [Gesture::Tap(p)]);
}

#[test]
fn a_long_press_fires_while_the_finger_is_still_down() {
    let p = Point::new(50, 60);
    let mut recognizer = Recognizer::default();
    let mut at = |at_ms, point| recognizer.update(Sample { at_ms, point });
    assert_eq!(at(0, Some(p)), None);
    assert_eq!(at(585, Some(p)), None);
    assert_eq!(at(600, Some(p)), Some(Gesture::LongPress(p)));
    // Nothing more: not while it stays, not when it lifts.
    assert_eq!(at(900, Some(p + Point::new(40, 0))), None);
    assert_eq!(at(915, None), None);
}

#[test]
fn a_quick_stroke_is_a_swipe_and_a_slow_one_is_not() {
    let (from, to) = (Point::new(400, 240), Point::new(160, 240));
    let quick = contact(0, 15, &line(from, to, 16));
    let left = Gesture::Swipe {
        direction: Direction::Left,
        from,
        to,
    };
    assert_eq!(gestures(&quick), [left]);
    // The same path over 1.5 s is a drag.
    let slow = contact(0, 100, &line(from, to, 16));
    assert_eq!(gestures(&slow), []);
}

#[test]
fn a_diagonal_stroke_is_no_swipe() {
    let samples = contact(0, 15, &line(Point::new(0, 0), Point::new(150, 120), 10));
    assert_eq!(gestures(&samples), []);
}

#[test]
fn a_release_after_a_long_press_that_moved_is_nothing() {
    let p = Point::new(200, 200);
    let mut points = vec![p; 45];
    points.extend(line(p, Point::new(400, 200), 5));
    assert_eq!(gestures(&contact(0, 15, &points)), [Gesture::LongPress(p)]);
}

#[test]
fn a_long_touch_whose_samples_were_lost_is_a_late_long_press() {
    let p = Point::new(10, 10);
    let samples = [
        Sample {
            at_ms: 0,
            point: Some(p),
        },
        Sample {
            at_ms: 700,
            point: None,
        },
    ];
    assert_eq!(gestures(&samples), [Gesture::LongPress(p)]);
}
```

Cases check the examples someone thought of. Properties check the rules over examples
nobody thought of. Chapter 10's `proptest` generates hundreds of contacts per property:
any short touch that trembles within the slop is exactly one tap at the place it landed;
any quick straight stroke of 80 to 100 pixels with a little tremor along its way is a
swipe in its direction; and no contact, however random, is more than one gesture.

```rust
/// A point within `slop` of the origin, as a finger's tremor moves it.
fn jitter(slop: i32) -> impl Strategy<Value = Point> {
    (-slop..=slop, -slop..=slop)
        .prop_filter("inside the circle", move |(x, y)| {
            x * x + y * y <= slop * slop
        })
        .prop_map(|(x, y)| Point::new(x, y))
}

proptest! {
    #[test]
    fn any_short_trembling_touch_is_one_tap(
        origin in (0..480, 0..480).prop_map(|(x, y)| Point::new(x, y)),
        tremor in prop::collection::vec(jitter(12), 1..30),
        step_ms in 5_u64..20,
    ) {
        // The finger lands at `origin` and trembles around it.
        let trembles = tremor.iter().map(|&t| origin + t);
        let points: Vec<Point> = std::iter::once(origin).chain(trembles).collect();
        let samples = contact(0, step_ms, &points);
        // Short: the finger lifts before a long press could fire.
        prop_assume!(samples.last().is_some_and(|lift| lift.at_ms < 600));
        prop_assert_eq!(gestures(&samples), vec![Gesture::Tap(origin)]);
    }

    #[test]
    fn a_quick_straight_stroke_swipes_its_way(
        from in (100..380, 100..380).prop_map(|(x, y)| Point::new(x, y)),
        length in 80_i32..100,
        axis in 0_usize..4,
        tremor in prop::collection::vec(jitter(4), 12),
    ) {
        let (direction, delta) = [
            (Direction::Left, Point::new(-length, 0)),
            (Direction::Right, Point::new(length, 0)),
            (Direction::Up, Point::new(0, -length)),
            (Direction::Down, Point::new(0, length)),
        ][axis];
        let mut points = line(from, from + delta, 12);
        for (point, &t) in points.iter_mut().zip(&tremor).skip(1) {
            *point += t;
        }
        let last = points[points.len() - 1];
        let travel = last - from;
        prop_assume!(travel.x.unsigned_abs().max(travel.y.unsigned_abs()) >= 80);
        let found = gestures(&contact(0, 15, &points));
        prop_assert_eq!(found, vec![Gesture::Swipe { direction, from, to: last }]);
    }

    #[test]
    fn one_contact_is_at_most_one_gesture(
        points in prop::collection::vec(
            (0..480, 0..480).prop_map(|(x, y)| Point::new(x, y)), 1..60),
        step_ms in 1_u64..50,
    ) {
        prop_assert!(gestures(&contact(0, step_ms, &points)).len() <= 1);
    }
}
```

`jitter` is a strategy for points inside a circle: it draws a square and filters out
the corners. `prop_assume!` throws away generated cases that do not fit the property's
premise (a "short" touch that happens to last over 600 ms), so the property states only
what it means to.

The third property is the most useful of the three, because it states something about
the design rather than a case: no path through the `match` produces two gestures
between a landing and a lift. If a later change made a long press followed by a swipe
report both, this property would find a contact that shows it.

## The touch trace

The first program shows what the controller sees: every finger's path drawn on the
panel as it moves, each stroke in a color of its own. It is an annotation pad, a way to
mark a spot on the Lab Monitor's screen, and the best tool there is for checking a
board's touch: a mirrored axis or a dead strip of electrodes shows at once.

The logic crate's tracer decides what to draw from each report. It follows each finger
by its ID, gives each new stroke the next color, and reports the strokes that ended:

```rust
/// Each new stroke takes the next of these colors.
pub const STROKE_COLORS: [Rgb565; 6] = [
    Rgb565::CSS_GOLD,
    Rgb565::CSS_DEEP_SKY_BLUE,
    Rgb565::CSS_LIME_GREEN,
    Rgb565::CSS_ORANGE_RED,
    Rgb565::CSS_VIOLET,
    Rgb565::CSS_WHITE,
];

/// A piece of line to draw: from the finger's last place to its new one, or a
/// dot (`from == to`) where a finger landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub from: Point,
    pub to: Point,
    pub color: Rgb565,
}

/// A stroke: one finger's path from landing to lifting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stroke {
    /// Counted from 1, in the order the fingers landed.
    pub number: u32,
    /// The finger's ID, as the controller reported it.
    id: u8,
    pub color: Rgb565,
    pub first: Point,
    pub last: Point,
    /// How many reports the finger was in.
    pub points: u32,
}
```

```rust
/// Follows each finger by its ID from report to report.
#[derive(Clone, Debug, Default)]
pub struct Tracer {
    active: heapless::Vec<Stroke, MAX_POINTS>,
    started: u32,
}

impl Tracer {
    pub const fn new() -> Self {
        Self {
            active: heapless::Vec::new(),
            started: 0,
        }
    }

    /// How many strokes have started so far.
    pub fn strokes(&self) -> u32 {
        self.started
    }

    /// Takes the fingers of one report, as `(id, point)` pairs in display
    /// coordinates, and returns what to draw and which strokes ended.
    pub fn update(&mut self, touches: &[(u8, Point)]) -> Update {
        let mut update = Update::default();
        // A stroke whose finger is gone ended with the previous report.
        let (gone, kept): (heapless::Vec<Stroke, MAX_POINTS>, _) = self
            .active
            .iter()
            .partition(|stroke| touches.iter().all(|&(id, _)| id != stroke.id));
        update.ended = gone;
        self.active = kept;

        for &(id, point) in touches {
            let segment = if let Some(stroke) =
                self.active.iter_mut().find(|stroke| stroke.id == id)
            {
                let from = core::mem::replace(&mut stroke.last, point);
                stroke.points += 1;
                Segment {
                    from,
                    to: point,
                    color: stroke.color,
                }
            } else {
                let turn = usize::try_from(self.started).unwrap_or_default();
                let color = STROKE_COLORS[turn % STROKE_COLORS.len()];
                self.started += 1;
                let stroke = Stroke {
                    number: self.started,
                    id,
                    color,
                    first: point,
                    last: point,
                    points: 1,
                };
                // At most MAX_POINTS fingers come in, and none of them is twice
                // in `active`, so there is room.
                let _ = self.active.push(stroke);
                Segment {
                    from: point,
                    to: point,
                    color,
                }
            };
            let _ = update.segments.push(segment);
        }
        update
    }
}
```

`partition` splits the active strokes in one pass: those whose finger is still in the
report, and those whose finger is gone. A finger that lands gets a segment of zero
length, a dot, so a tap shows.

Each segment becomes ink: a line as wide as the pen, with a round end so that segments
join without gaps.

```rust
/// A segment as ink on the panel: a line `width` pixels wide with a round end, so
/// that segments join without gaps and a lone dot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ink {
    pub segment: Segment,
    pub width: u32,
}

impl Ink {
    /// The area the ink covers on a panel of `size`, widened to even columns and
    /// rows (a CO5300 takes windows only on even boundaries), or `None` if none of
    /// it is on the panel.
    pub fn area(&self, size: Size) -> Option<Rectangle> {
        let Segment { from, to, .. } = self.segment;
        let half = i32::try_from(self.width / 2 + 1).ok()?;
        let low = from.component_min(to) - Point::new_equal(half);
        let high = from.component_max(to) + Point::new_equal(half);
        let even_down = |v: i32| v & !1;
        let even_up = |v: i32| (v + 1) & !1;
        let low = Point::new(even_down(low.x), even_down(low.y));
        let high = Point::new(even_up(high.x + 1), even_up(high.y + 1));
        let area = Rectangle::with_corners(low, high - Point::new(1, 1));
        let area = area.intersection(&Rectangle::new(Point::zero(), size));
        (!area.is_zero_sized()).then_some(area)
    }
}

impl Drawable for Ink {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let Segment { from, to, color } = self.segment;
        if from != to {
            Line::new(from, to)
                .into_styled(PrimitiveStyle::with_stroke(color, self.width))
                .draw(target)?;
        }
        Circle::with_center(to, self.width)
            .into_styled(PrimitiveStyle::with_fill(color))
            .draw(target)
    }
}
```

`area` widens the ink's bounding box to even columns and rows. Vendor examples for
these AMOLED controllers round every area they send the same way, start down to an even
column and row and end up to an odd one, with an LVGL "rounder" callback. The emulator's
model accepts any window, so nothing here would fail without the rounding; the book
rounds as the vendors do, so that the code is right on the board too.

### A canvas, because the panel cannot be read

A first version of this program drew each segment straight to the panel with Chapter
14's `flush`, which draws a scene strip by strip into the DMA buffer. Every area came
out with fragments of older pixels around the ink. `flush` draws the scene over
whatever the strip buffer last held, and ink covers only part of its area; the rest
went out as leftovers of the previous strip. Painting the area's background first would
erase the parts of earlier strokes that share the area.

The fix is to keep the picture on the chip's side. The panel's memory cannot practically
be read back over this bus, so the program keeps its own copy, a canvas in PSRAM, in the
panel's byte order:

```rust
// The canvas: the whole picture, in the panel's byte order, in PSRAM. The
// panel cannot be read back, so the program keeps its own copy of what it shows.
let psram = Psram::new(peripherals.PSRAM, psram_config());
esp_alloc::psram_allocator!(&psram);
let bytes = Framebuffer::bytes_for(size, Framebuffer::row_bytes(size));
let mut memory: Vec<u8, _> = Vec::with_capacity_in(bytes, ExternalMemory);
memory.resize(bytes, 0);
let mut canvas = Framebuffer::packed(size, ByteOrder::Big, &mut memory)
    .expect("the canvas fits");
let Ok(()) = blank.draw(&mut canvas);
```

Each piece of ink is drawn into the canvas, and then the area it changed is sent from
the canvas. A `Region` is that area as something `flush` can draw: it fills the area
with the canvas's pixels, in place.

```rust
/// An area of a framebuffer as something to draw: its pixels, in place. The trace
/// keeps its picture in a canvas and sends the panel only the areas that changed.
pub struct Region<'f, 'b> {
    pub frame: &'f Framebuffer<'b>,
    pub area: Rectangle,
}

impl Drawable for Region<'_, '_> {
    type Color = Rgb565;
    type Output = ();

    fn draw<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Rgb565>,
    {
        let pixels = self.area.points().map(|point| {
            // Outside the frame there is nothing drawn: black.
            self.frame.pixel(point).unwrap_or_default()
        });
        target.fill_contiguous(&self.area, pixels)
    }
}
```

`fill_contiguous` takes the area's pixels row by row, which is the order
`Rectangle::points` produces them in. A target that writes a window in one run, as many
display drivers do, can take them as they come; `Framebuffer` does not override it, so
in `flush` each pixel still goes through its `draw_iter`, one bounds check each. A
segment's area is a few hundred to a few thousand pixels, so the copy costs little; the
gain is that every pixel of every area sent is right.

### Putting it together: `ch15_touch_trace`

One source file serves both chips. The only `cfg`s pick the board module and its macro:

```rust
#[cfg(feature = "s3")]
use ch15_touch::{amoled18 as board, amoled18_board as board_parts};
#[cfg(feature = "s31")]
use ch15_touch::{mosaico as board, mosaico_board as board_parts};
```

The loop waits, with a timeout so that the pad stops after five seconds without a touch,
reads, and draws:

```rust
let mut tracer = Tracer::new();
let (mut reports, mut errors) = (0_u32, 0_u32);
loop {
    // Waiting is the only part that may be cut short: a read is never
    // interrupted halfway.
    if with_timeout(IDLE_END, touch.wait()).await.is_err() {
        if tracer.strokes() > 0 {
            break;
        }
        continue;
    }
    let report = match touch.read().await {
        Ok(report) => report,
        Err(error) => {
            errors += 1;
            println!("touch: {error}");
            continue;
        }
    };
    reports += 1;
    let update = tracer.update(&report.points);
    for segment in update.segments {
        let ink = Ink {
            segment,
            width: INK_WIDTH,
        };
        let Ok(()) = ink.draw(&mut canvas);
        if let Some(area) = ink.area(size) {
            let region = Region {
                frame: &canvas,
                area,
            };
            if let Err(error) = screen.draw_area(area, &region).await {
                println!("display: {error}");
            }
        }
    }
    for stroke in update.ended {
        println!("{stroke}");
    }
}
```

The script (the next section shows how it is made) draws an annotation: a circle round
a spot, an arrow pointing at it in two strokes, and a tap on the spot. On the S3, with
Waveshare's 1.8-inch AMOLED board:

```text
ch15_touch_trace: on the esp32s3
touch: CST820 (firmware 0x2), 368 × 448, interrupt on GPIO 21
ready: draw on the panel
stroke 1: 28 points from (224, 134) to (224, 134)
stroke 2: 14 points from (84, 324) to (174, 234)
stroke 3: 12 points from (144, 234) to (174, 264)
stroke 4: 4 points from (224, 184) to (224, 184)
trace: 4 strokes from 62 reports, 0 errors
ch15_touch_trace: done
```

On the S31, with the Mosaico:

```text
ch15_touch_trace: on the esp32s31
touch: CST9220 (firmware 0x1), 480 × 480, interrupt on GPIO 6
ready: draw on the panel
stroke 1: 25 points from (280, 150) to (280, 150)
stroke 2: 12 points from (140, 340) to (225, 255)
stroke 3: 11 points from (200, 250) to (230, 280)
stroke 4: 4 points from (280, 200) to (280, 200)
trace: 4 strokes from 56 reports, 0 errors
ch15_touch_trace: done
```

The circle has 41 points in the script, ten milliseconds apart; the program sampled it
every 15 ms and a little more and saw 28 of them on the S3 and 25 on the S31. The
arrow's shaft ends at (174, 234) on the S3, exactly where the script ends it, and at
(225, 255) on the S31, one script step short of (230, 250). Both boards wake on their
interrupt line and then sample 15 ms after each read and each piece of drawing, and
on the S31 those rounds took longer: it saw 12 points of the shaft to the S3's 14, and
its last sample came before the shaft's last step, as in the swipes above. The tap is
four points on both: the finger was down for 60 ms.

![The ESP-Mosaico's round 480 × 480 AMOLED after ch15_touch_trace on the ESP32-S31: on black, a gold circle round a small orange-red dot in the upper right of the middle, and an arrow pointing at the circle from the lower left, its shaft in sky blue and its head in green.](../images/screens/ch15-touch-trace-s31.png)

![The same annotation on the 368 × 448 AMOLED of Waveshare's 1.8-inch board, from ch15_touch_trace on the ESP32-S3.](../images/screens/ch15-touch-trace-s3.png)

## Gestures through a channel: `ch15_gestures`

The second program is the shape a touch user interface takes in this book: a touch task
that owns the controller and turns its reports into gestures, and a user-interface task
that owns the display and turns gestures into changes. Between them is a channel, as in
Chapter 6:

```rust
/// Gestures, from the touch task to the user interface. Four is plenty: a person
/// makes a few gestures a second, and the interface takes each in milliseconds.
static GESTURES: Channel<CriticalSectionRawMutex, Gesture, 4> = Channel::new();
```

```rust
/// Samples the controller and turns its reports into gestures. The task owns the
/// controller, and with it the I²C bus: nothing else needs either.
#[embassy_executor::task]
async fn touch_task(
    mut touch: board::Touch,
    gestures: Sender<'static, CriticalSectionRawMutex, Gesture, 4>,
) {
    let mut recognizer = Recognizer::default();
    loop {
        match touch.next().await {
            Ok(report) => {
                if let Some(gesture) = recognizer.update(report.sample()) {
                    println!("gesture: {gesture}");
                    gestures.send(gesture).await;
                }
            }
            Err(error) => println!("touch: {error}"),
        }
    }
}
```

An Embassy task cannot be generic, so it takes `board::Touch`, a type alias that each
board module defines: `Sampler<Gt911<I2c<'static, Async>>>` on the 4-inch board,
`Sampler<Cst92xx<I2c<'static, Async>>>` on the Mosaico. The task's code is the same for
both.

What the user interface changes is three of the Lab Monitor's pages, in the logic crate
so that tests can check them:

```rust
/// The pages' state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pages {
    index: usize,
    locked: bool,
    mark: Option<Point>,
}

impl Pages {
    pub const fn new() -> Self {
        Self {
            index: 0,
            locked: false,
            mark: None,
        }
    }

    pub fn page(&self) -> Page {
        Page::ALL[self.index]
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Applies a gesture. A swipe to the left shows the next page, as on a phone:
    /// the finger pushes the page out to the left.
    pub fn apply(&mut self, gesture: Gesture) -> Response {
        match gesture {
            Gesture::Swipe { .. } if self.locked => Response::Stayed("locked"),
            Gesture::Swipe { direction, .. } => {
                let next = match direction {
                    Direction::Left => self.index.checked_add(1),
                    Direction::Right => self.index.checked_sub(1),
                    Direction::Up | Direction::Down => {
                        return Response::Stayed("no pages up or down");
                    }
                };
                match next.filter(|&index| index < Page::ALL.len()) {
                    Some(index) => {
                        self.index = index;
                        self.mark = None;
                        Response::Turned(self.page())
                    }
                    None => Response::Stayed("no more pages that way"),
                }
            }
            Gesture::LongPress(_) => {
                self.locked = !self.locked;
                Response::Locked(self.locked)
            }
            Gesture::Tap(point) => {
                self.mark = Some(point);
                Response::Marked(point)
            }
        }
    }

    /// The pages drawn on a display of `size`.
    pub fn view(&self, size: Size) -> PagesView {
        PagesView { pages: *self, size }
    }
}
```

A swipe to the left shows the next page, as on a phone: the finger pushes the page out
to the left. A long press locks the pages, so that a sleeve brushing a wall panel does
not turn them; another unlocks them. A tap leaves a ring where it landed; from Chapter
16 on, taps go to LVGL's buttons, switches and tabs. `apply` returns what happened as a
value with a `Display`, which the program prints:

```rust
/// What a gesture did to the pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    /// A swipe turned to this page.
    Turned(Page),
    /// A swipe that could not turn: past the first or the last page, along the
    /// wrong axis, or while the pages are locked.
    Stayed(&'static str),
    /// A long press locked or unlocked the pages.
    Locked(bool),
    /// A tap left its mark.
    Marked(Point),
}
```

The main task starts the board, spawns the touch task, and redraws the pages after each
gesture:

```rust
let board::Board {
    mut screen,
    touch,
    about,
} = board::start(board_parts!(peripherals))
    .await
    .expect("the board starts");
println!("touch: {about}");
let size = screen.size();
let mut pages = Pages::new();
screen
    .show(&pages.view(size))
    .await
    .expect("the first page");
spawner.spawn(touch_task(touch, GESTURES.sender()).expect("one touch task"));
println!("ready: {}", pages.page().title());

let mut count = 0_u32;
loop {
    let Ok(gesture) = with_timeout(IDLE_END, GESTURES.receive()).await else {
        if count > 0 {
            break;
        }
        continue;
    };
    count += 1;
    println!("pages: {}", pages.apply(gesture));
    if let Err(error) = screen.show(&pages.view(size)).await {
        println!("display: {error}");
    }
}
```

Both boards' screens have a `show` that draws a whole picture: on the Mosaico it is the
CO5300's `flush` in step with TE, and on the 4-inch board it draws into the back
framebuffer and presents it, with Chapter 14's bounce-buffer scanout:

```rust
/// The RGB panel with two framebuffers: pictures are drawn into the back one and
/// presented at a frame's start.
pub struct RgbScreen {
    scanout: Scanout,
    back: &'static mut [u8],
}

impl RgbScreen {
    pub fn size(&self) -> Size {
        Size::new(u32::from(rgb::WIDTH), u32::from(rgb::HEIGHT))
    }

    /// Draws `scene` into the back framebuffer and presents it.
    pub async fn show<S>(&mut self, scene: &S) -> Result<(), Error>
    where
        S: Drawable<Color = Rgb565>,
    {
        let back = core::mem::take(&mut self.back);
        if let Err(error) = draw_into(&mut *back, self.size(), scene) {
            self.back = back;
            return Err(error);
        }
        self.back = self.scanout.present(back).await;
        Ok(())
    }
}

/// Draws `scene` into a framebuffer of the panel's, low byte first as LCD_CAM
/// sends it.
fn draw_into<S>(frame: &mut [u8], size: Size, scene: &S) -> Result<(), Error>
where
    S: Drawable<Color = Rgb565>,
{
    let mut target = Framebuffer::packed(size, ByteOrder::Little, frame)
        .map_err(|_| Error::Config)?;
    let Ok(_) = scene.draw(&mut target);
    Ok(())
}
```

The picture, `PagesView`, takes the display's size as a value instead of asking its
target for one. On the Mosaico, `flush` draws the scene once per strip into a target
translated to the strip, and such a target's bounding box is the strip's, not the
panel's; a scene that centered itself on its target would end up centered on every
strip.

The script swipes left three times (the third has no page to go to), right once, holds
for 900 ms, swipes left (the lock stops it), holds again, taps, and finally drags slowly
across the bottom. On the S3, with the 4-inch board's GT911:

```text
ch15_gestures: on the esp32s3
touch: GT911 (firmware 0x1060), 480 × 480, polled every 15 ms
ready: Climate
gesture: swipe left from (360, 240) to (120, 240)
pages: page 2 of 3: Bench supply
gesture: swipe left from (348, 240) to (120, 240)
pages: page 3 of 3: Alarms
gesture: swipe left from (360, 240) to (120, 240)
pages: page stays: no more pages that way
gesture: swipe right from (120, 240) to (360, 240)
pages: page 2 of 3: Bench supply
gesture: long press at (240, 330)
pages: pages locked
gesture: swipe left from (348, 240) to (120, 240)
pages: page stays: locked
gesture: long press at (240, 330)
pages: pages unlocked
gesture: tap at (330, 150)
pages: mark at (330, 150)
gestures: 8, showing Bench supply
ch15_gestures: done
```

On the S31 the console has the same lines, except for the swipes' first and last points
(as discussed under "What the sampling period costs") and the first lines. The slow
drag at the end is in neither: it took 1.2 s, more than a swipe may, so it is no
gesture. The pages end on the second page, unlocked, with the tap's ring:

![The gesture pages on the 480 × 480 RGB panel of the Waveshare ESP32-S3-Touch-LCD-4B after ch15_gestures: on black, the title Bench supply in steel blue in the middle, voltage, current in gray under it, three dots for the pages with the middle one filled white, and a green ring up and to the right where the last tap landed.](../images/screens/ch15-gestures-s3.png)

The Mosaico shows the same picture pixel for pixel, and the round glass leaves it whole:
the text and the dots stay within 120 pixels of the center.

## Several fingers

IDs matter only when there are several fingers. A finger keeps its ID from landing to
lifting, whatever the other fingers do, and that is how the tracer keeps each stroke
apart. Two of the four controllers report more than one: the CST9217 two, the FT5x06
up to five. Both have a program here, and both take their fingers from a script, one
contact number for each.

### From a script: `ch15_two_fingers`

Waveshare's ESP32-S3-Touch-AMOLED-1.75 has a 466 × 466 round CO5300 panel and a CST9217
on I2C0, with its interrupt line on GPIO 11 and its reset on GPIO 40. esp32sim models
the board as `waveshare-amoled175`, and its CST9217 takes two contacts from a script.
The board's `start` releases the controller from reset, starts the shared CST92xx
driver, and points its reports at the panel. The sensor sits half a turn from the
panel, so the transform is `Transform::rotated` with `Rotation::Deg180`; a sensor at
(0, 0) is the panel's bottom-right corner:

```rust
/// Releases the CST9217 from reset, starts it, and points its reports at the
/// panel: half a turn, and only inside the round glass.
pub async fn start(parts: Parts) -> Result<Board, Error> {
    // Reset is active low; the controller needs a moment after it is released.
    let mut reset = Output::new(parts.reset, Level::Low, OutputConfig::default());
    Timer::after_millis(10).await;
    reset.set_high();
    Timer::after_millis(50).await;
    let i2c = I2c::new(
        parts.i2c,
        Config::default().with_frequency(Rate::from_khz(400)),
    )
    .map_err(|_| Error::Config)?
    .with_sda(parts.sda)
    .with_scl(parts.scl)
    .into_async();
    let cst9217 = Cst92xx::new(i2c).await?;
    let about = About {
        chip: cst9217.chip().name(),
        firmware: cst9217.firmware(),
        resolution: cst9217.resolution(),
        wake: "interrupt on GPIO 11",
    };
    let line = Input::new(parts.interrupt, InputConfig::default().with_pull(Pull::Up));
    let transform = Transform::rotated(cst9217.resolution(), PANEL, Rotation::Deg180);
    let touch = Sampler::new(cst9217, Wake::Interrupt(line), transform)
        .on_round_glass(Round::inscribed(PANEL));
    Ok(Board {
        touch,
        about,
        _reset: reset,
    })
}
```

The program follows the glass for three seconds. It wakes on the interrupt line, prints
the fingers whenever one lands or lifts, and prints each stroke when its finger lifts.
Between touches the sampler sleeps on the line, so the deadline ends the wait itself
rather than a check between reports:

```rust
let mut tracer = Tracer::new();
let mut last = Report::default();
let mut reports = 0_u32;
let deadline = Instant::now() + RUN_TIME;
// Between touches the sampler sleeps on the interrupt line, so the deadline
// ends the wait, not a check between reports.
while with_deadline(deadline, board.touch.wait()).await.is_ok() {
    let report = match board.touch.read().await {
        Ok(report) => report,
        Err(error) => {
            println!("touch: {error}");
            continue;
        }
    };
    reports += 1;
    // A finger landed or lifted: the IDs changed, not only the places.
    if !report.ids().eq(last.ids()) {
        println!("fingers: {report}");
    }
    for stroke in tracer.update(&report.points).ended {
        println!("{stroke}");
    }
    last = report;
}
```

The comparison is on the IDs, not on the reports: two fingers moving apart change their
places in every report, and printing each would bury the moments that matter. The
script lands two fingers on either side of the panel's center, spreads them apart with
the second one faster, lifts the second, and lifts the first a tenth of a second later:

```sh
$ tools/fw.py s3 run -p ch15-touch --bin ch15_two_fingers -- \
    --board waveshare-amoled175 --flash-mb 16 --psram-mb 8 \
    --script code/firmware/ch15-touch/scripts/two-fingers.txt \
    --exit-on "ch15_two_fingers: done" --max-seconds 10
```

```text
ch15_two_fingers: on the esp32s3
touch: CST9217 (firmware 0x1), 466 × 466, interrupt on GPIO 11
ready: 3 s
fingers: #0 (213, 233), #1 (253, 233)
fingers: #0 (144, 233)
stroke 2: 13 points from (253, 233) to (353, 233)
fingers: none
stroke 1: 19 points from (213, 233) to (116, 233)
two fingers: 20 reports, 2 strokes
ch15_two_fingers: done
```

The second finger's stroke ends first and keeps its number: the tracer numbers strokes
in the order the fingers landed and follows them by ID, not by their place in the
report. The board needs `--flash-mb 16 --psram-mb 8`, the module's real memory. The
harness's `Board::WaveshareAmoled175` passes them itself; on the command line, give
them as above.

> [!NOTE]
> **Emulator:** the second finger is a number after a `touch` line's 1 or 0:
> `touch <x> <y> 1 1` puts contact 1 down or moves it, and `touch <x> <y> 0 1` lifts it.
> Without the number the line drives contact 0, so the one-finger scripts are unchanged.
> With `--web` on this board, the page takes two pointers on a touch screen, and with a
> mouse, Alt-drag adds contact 1 opposite the pointer through the panel's center, for a
> pinch. One other board takes more than one finger from a script: `custom`, for an
> FT5x06 on its bus, as the next program shows. Every other board takes contact 0 only,
> the Mosaico's CST9220 included, which is why the program does not run on the S31.

### Three fingers: `ch15_multitouch`

No S3 or S31 board in esp32sim has an FT5x06 built in, but the `custom` board carries
one where `--device` puts it, and passes the script's contacts on to it. The fourth
program polls an FT5x06 at 0x38 for three seconds with the same loop. Its script lands
three fingers in a row across the top of a 320 × 480 panel and slides them down
together, each its own distance, and the generator of the next section writes it:

```rust
/// Three fingers land in a row across the top of a 320 × 480 panel and slide
/// down together, the middle one farthest: the right one lifts first, then the
/// left, then the middle.
fn three_fingers_script() -> TouchScript {
    let at = seconds(THREE_FINGERS_START);
    let mut script = TouchScript::new();
    script
        .stroke_with(Contact(0), at, &line((80, 120), (80, 320), 20))
        .stroke_with(Contact(1), at, &line((160, 120), (160, 360), 24))
        .stroke_with(Contact(2), at, &line((240, 120), (240, 280), 16));
    script
}
```

```sh
$ tools/fw.py s3 run -p ch15-touch --bin ch15_multitouch -- --board custom \
    --device 0:0x38:ft5x06 --script code/firmware/ch15-touch/scripts/three-fingers.txt \
    --exit-on "ch15_multitouch: done" --max-seconds 10
```

```text
ch15_multitouch: on the esp32s3
touch: FT5x06 family, chip 0x55, polled
ready: 3 s
fingers: #0 (80, 120), #1 (160, 120), #2 (240, 120)
fingers: #0 (80, 299), #1 (160, 297)
stroke 3: 11 points from (240, 120) to (240, 280)
fingers: #1 (160, 329)
stroke 1: 13 points from (80, 120) to (80, 309)
fingers: none
stroke 2: 16 points from (160, 120) to (160, 360)
multitouch: 200 reports, 3 strokes
ch15_multitouch: done
```

The right finger has the shortest way and lifts first, and its stroke is the third:
strokes keep the numbers of the order their fingers landed in, here all at once. The
left finger lifts next, seen last at y = 309 rather than at its end, 320: a poll
every 15 ms can miss a stroke's last point, as "What the sampling period costs"
showed. The test runs the same script on the same board, through the harness's
`Board::custom`, and checks the lines in order with `golden::first_missing`, which
returns the first wanted line it could not find after the ones before it:

```rust
#[test]
fn three_fingers_on_the_ft5x06_keep_their_numbers() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch15-touch", "ch15_multitouch")?;
    let mut sim = Sim::builder(&firmware)
        .board(Board::custom(["0:0x38:ft5x06"]))
        .script(three_fingers_script().text())
        .boot()?;
    let ready = sim.run_until_console("ready", Duration::from_secs(5))?;
    assert!(
        ready < seconds(THREE_FINGERS_START - 0.5),
        "ready at {ready:?}"
    );
    sim.run_until_console("ch15_multitouch: done", Duration::from_secs(10))?;

    // The right finger lifts first, then the left, then the middle, and each
    // stroke keeps the number its finger landed with.
    let lines = sim.program_lines();
    let wanted = [
        "fingers: #0 (80, 120), #1 (160, 120), #2 (240, 120)",
        "stroke 3: 11 points from (240, 120) to (240, 280)",
        "stroke 1: 13 points from (80, 120) to (80, 309)",
        "fingers: none",
        "stroke 2: 16 points from (160, 120) to (160, 360)",
    ];
    assert_eq!(golden::first_missing(&lines, wanted), None, "{lines:#?}");
    golden::check(
        &golden::firmware_file("ch15-touch", "ch15_multitouch", Chip::S3),
        &lines,
    )?;
    Ok(())
}
```

> [!NOTE]
> **Emulator:** the `custom` board's FT5x06 takes contacts 0 to 4 since revision
> `dbd421ae`. Before it, the board passed no touches to the device, and the program
> saw nothing from the command line; the book's test made its own FT5x06 model, kept
> the handle to its fingers, and connected it to the bus in place of the board's
> (Chapter 10's `SharedDevice`). The book sent the change upstream as
> [#482](https://github.com/mikroverk/esp32sim/pull/482), merged on 9 December 2026.
> `SharedDevice` is still the path for a part that esp32sim models but no board
> drives: the script reaches the board, the test reaches the device.

## Driving touch from scripts and the page

esp32sim's scripts (Appendix E) have one touch action: `<seconds> touch <x> <y> 1`
puts a finger at (x, y), or moves it there if it is already down, and `touch <x> <y> 0`
lifts it. An optional number after the 1 or 0 picks the contact, for a controller that
reports more than one; without it the line drives contact 0. A swipe is a run of
`touch ... 1` lines at new positions a few milliseconds apart, then a release. Writing
those by hand is tedious and error-prone, so the harness has a small generator:

```rust
/// A script of touches, in esp32sim's `--script` format: `<seconds> touch <x> <y>
/// <1|0>`, one line per change, with the contact's number after it for any finger
/// but the first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TouchScript {
    lines: Vec<(Duration, String)>,
}

/// Which finger a gesture is made with: 0, the first, unless a board's controller
/// reports more than one (`waveshare-amoled175`'s reports two, an FT5x06 on the
/// `custom` board five).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contact(pub u8);

impl Contact {
    /// The `touch` line for this finger at (x, y), down or lifted.
    fn action(self, (x, y): (u16, u16), down: bool) -> String {
        let down = u8::from(down);
        match self {
            Contact(0) => format!("touch {x} {y} {down}"),
            Contact(number) => format!("touch {x} {y} {down} {number}"),
        }
    }
}

impl TouchScript {
    /// How often a moving finger is reported: every 10 ms, faster than any
    /// firmware in the book samples.
    pub const STEP: Duration = Duration::from_millis(10);

    pub fn new() -> Self {
        Self::default()
    }

    /// A finger that lands on the first point of `path` at `at`, moves to each next
    /// point [`Self::STEP`] later, and lifts one step after the last.
    pub fn stroke(&mut self, at: Duration, path: &[(u16, u16)]) -> &mut Self {
        self.stroke_with(Contact::default(), at, path)
    }

    /// [`Self::stroke`] with the finger `contact`. Lines at the same time keep the
    /// order they were added in, so two strokes made one after the other in the
    /// script move their fingers together.
    pub fn stroke_with(
        &mut self,
        contact: Contact,
        at: Duration,
        path: &[(u16, u16)],
    ) -> &mut Self {
        let mut time = at;
        for &point in path {
            self.line(time, contact.action(point, true));
            time += Self::STEP;
        }
        if let Some(&point) = path.last() {
            self.line(time, contact.action(point, false));
        }
        self
    }

    /// A finger held still at `point` from `at` for `hold`: a tap when short, a
    /// long press when long.
    pub fn press(
        &mut self,
        at: Duration,
        point: (u16, u16),
        hold: Duration,
    ) -> &mut Self {
        let first = Contact::default();
        self.line(at, first.action(point, true));
        self.line(at + hold, first.action(point, false));
        self
    }

    /// A straight stroke from `from` to `to` that takes `duration`.
    pub fn swipe(
        &mut self,
        at: Duration,
        from: (u16, u16),
        to: (u16, u16),
        duration: Duration,
    ) -> &mut Self {
        let steps = (duration.as_millis() / Self::STEP.as_millis()).max(1);
        let points = usize::try_from(steps).unwrap_or(usize::MAX);
        self.stroke(at, &line(from, to, points + 1))
    }

    /// When the last touch ends.
    pub fn end(&self) -> Duration {
        self.lines
            .iter()
            .map(|&(at, _)| at)
            .max()
            .unwrap_or_default()
    }

    /// The script's text, in time order.
    pub fn text(&self) -> String {
        let mut lines = self.lines.clone();
        // A stable sort: lines at the same time keep their order.
        lines.sort_by_key(|&(at, _)| at);
        lines
            .iter()
            .map(|(at, action)| format!("{:.3} {action}\n", at.as_secs_f64()))
            .collect()
    }

    fn line(&mut self, at: Duration, action: String) {
        self.lines.push((at, action));
    }
}
```

The module also has `line`, `circle` and `polyline`, which produce the paths. The trace
program's annotation is then a few lines of Rust:

```rust
/// An annotation: a circle round a spot, an arrow pointing at it, and a dot on
/// the spot, one stroke a second.
fn trace_script(chip: Chip) -> TouchScript {
    let c = trace_center(chip);
    let spot = at(c, 40, -40);
    let mut script = TouchScript::new();
    script
        .stroke(seconds(TRACE_START), &circle(spot, 50, 40))
        .stroke(
            seconds(TRACE_START + 1.0),
            &line(at(c, -100, 100), at(c, -10, 10), 20),
        )
        .stroke(
            seconds(TRACE_START + 2.0),
            &polyline(&[at(c, -40, 10), at(c, -10, 10), at(c, -10, 40)], 8),
        )
        .press(seconds(TRACE_START + 3.0), spot, Duration::from_millis(60));
    script
}
```

And the gestures:

```rust
/// Swipes through the pages and past the last, back one, a long press that locks
/// the pages, a swipe that the lock stops, a long press that unlocks them, a tap,
/// and a slow drag that is no gesture.
fn gestures_script() -> TouchScript {
    let (left, right) = ((360, 240), (120, 240));
    let quick = Duration::from_millis(200);
    let hold = Duration::from_millis(900);
    let t = |offset: f64| seconds(GESTURES_START + offset);
    let mut script = TouchScript::new();
    script
        .swipe(t(0.0), left, right, quick)
        .swipe(t(1.0), left, right, quick)
        .swipe(t(2.0), left, right, quick)
        .swipe(t(3.0), right, left, quick)
        .press(t(4.0), (240, 330), hold)
        .swipe(t(5.5), left, right, quick)
        .press(t(6.5), (240, 330), hold)
        .press(t(8.0), (330, 150), Duration::from_millis(80))
        .swipe(t(9.0), (100, 400), (380, 400), Duration::from_millis(1200));
    script
}
```

`stroke` drives contact 0. `stroke_with` takes a `Contact` first, and the generator
writes its number only when it is not 0, so one-finger scripts keep the plain form. Two
strokes given the same start time run side by side, their lines interleaved by time:

```rust
/// Two fingers land on either side of the round panel's center and spread apart,
/// the second faster; it lifts first, and the first lifts a tenth of a second
/// later.
fn two_fingers_script() -> TouchScript {
    let at = seconds(TWO_FINGERS_START);
    let mut script = TouchScript::new();
    script
        .stroke_with(Contact(0), at, &line((213, 233), (113, 233), 30))
        .stroke_with(Contact(1), at, &line((253, 233), (353, 233), 20));
    script
}
```

The command line needs files, and `tools/run_examples.py` runs the programs from their
harness lines, so the scripts are also saved in `code/firmware/ch15-touch/scripts/`:
`trace-s3.txt`, `trace-s31.txt`, `gestures.txt`, `two-fingers.txt` and
`three-fingers.txt`. A test compares the files with what the generator writes, and
`SIM_BLESS=1` rewrites them, the same mechanism as the golden files. A change to a
gesture in the test that is not saved to the files fails the test, so the two cannot
drift apart. The beginning of `gestures.txt`:

```text
# Chapter 15's gestures script, written by
# code/host/firmware-tests/tests/ch15_touch.rs (SIM_BLESS=1).
3.000 touch 360 240 1
3.010 touch 348 240 1
3.020 touch 336 240 1
```

To run a program with its script, from the repository's root:

```sh
$ tools/fw.py s31 run -p ch15-touch --bin ch15_gestures -- --board mosaico \
    --script code/firmware/ch15-touch/scripts/gestures.txt \
    --exit-on "ch15_gestures: done" --max-seconds 25
```

And to be the finger yourself, replace the script with the page:

```sh
$ tools/fw.py s31 run -p ch15-touch --bin ch15_touch_trace -- --board mosaico \
    --web 8080 --web-dir ../esp32sim/web
```

`--web-dir` names the page's files in your esp32sim checkout, as in Chapter 7. Open
`http://127.0.0.1:8080/` and draw on the panel with the mouse. The page runs the
emulator in real time, so a stroke takes as long as you take to draw it. The pad stops
five seconds after your last stroke; raise `IDLE_END` to keep drawing.

### The emulated tests

The tests boot each program with its script, as the command line does, and check the
console against the program's golden file and the screen against what the program was
told to draw. The trace's test looks at one pixel of each stroke, in its stroke's color,
and one inside the circle that must be untouched:

```rust
#[test]
fn the_pad_draws_the_annotation_on_both_chips() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch15-touch", "ch15_touch_trace")?;
        let mut sim = Sim::builder(&firmware)
            .board(trace_board(chip))
            .script(trace_script(chip).text())
            .boot()?;
        let ready = sim.run_until_console("ready: draw", Duration::from_secs(5))?;
        assert!(
            ready < seconds(TRACE_START - 0.5),
            "{chip}: ready at {ready:?}"
        );
        sim.run_until_console("ch15_touch_trace: done", Duration::from_secs(15))?;

        let frame = sim.frame()?;
        let c = trace_center(chip);
        let p = |(x, y): (u16, u16)| Point::new(x.into(), y.into());
        // The circle's top, the arrow's tail, the head's corner, the dot: each in
        // its stroke's color.
        assert_eq!(pixel(&frame, p(at(c, 40, -90))), Some(STROKE_COLORS[0]));
        assert_eq!(pixel(&frame, p(at(c, -100, 100))), Some(STROKE_COLORS[1]));
        assert_eq!(pixel(&frame, p(at(c, -40, 10))), Some(STROKE_COLORS[2]));
        assert_eq!(pixel(&frame, p(at(c, 40, -40))), Some(STROKE_COLORS[3]));
        // Inside the circle, away from the dot: nothing drawn.
        assert_eq!(pixel(&frame, p(at(c, 70, -40))), Some(palette::BACKGROUND));

        golden::check(
            &golden::firmware_file("ch15-touch", "ch15_touch_trace", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
```

Each test also checks that the program was ready well before the script's first touch.
A script runs on emulated time from power-on, not from the program's readiness, so a
board that starts more slowly in a later version of esp32sim would lose the first
gesture. The assertion turns that into a clear failure instead of a puzzling golden
mismatch.

The gestures' test checks the page dots and the ring, with the positions from
`PagesView` itself:

```rust
#[test]
fn gestures_turn_and_lock_the_pages_on_both_chips() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch15-touch", "ch15_gestures")?;
        let mut sim = Sim::builder(&firmware)
            .board(gestures_board(chip))
            .script(gestures_script().text())
            .boot()?;
        let ready = sim.run_until_console("ready: Climate", Duration::from_secs(5))?;
        assert!(
            ready < seconds(GESTURES_START - 0.5),
            "{chip}: ready at {ready:?}"
        );
        sim.run_until_console("ch15_gestures: done", Duration::from_secs(20))?;

        let lines = sim.program_lines();
        assert!(
            lines
                .iter()
                .any(|l| l == "gestures: 8, showing Bench supply")
        );
        // The slow drag at the end was no gesture.
        assert!(
            !lines
                .iter()
                .any(|l| l.starts_with("gesture: swipe right from (100"))
        );

        // The second page's dot is filled, the pages are not locked, and the tap
        // left its ring.
        let frame = sim.frame()?;
        let view: PagesView = Pages::new().view(Size::new(480, 480));
        assert_eq!(pixel(&frame, view.dot(1)), Some(palette::TEXT));
        assert_ne!(pixel(&frame, view.dot(0)), Some(palette::TEXT));
        let ring = Point::new(330, 150 - 19);
        assert_eq!(pixel(&frame, ring), Some(palette::OK));
        assert_eq!(Page::ALL[1], Page::Bench);

        golden::check(
            &golden::firmware_file("ch15-touch", "ch15_gestures", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
```

The two fingers' test checks the lines that matter in order, then the golden file:

```rust
#[test]
fn two_fingers_from_a_script_keep_their_numbers() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch15-touch", "ch15_two_fingers")?;
    let mut sim = Sim::builder(&firmware)
        .board(Board::WaveshareAmoled175)
        .script(two_fingers_script().text())
        .boot()?;
    let ready = sim.run_until_console("ready", Duration::from_secs(5))?;
    assert!(
        ready < seconds(TWO_FINGERS_START - 0.5),
        "ready at {ready:?}"
    );
    sim.run_until_console("ch15_two_fingers: done", Duration::from_secs(10))?;

    // The second finger's stroke ends first and keeps its number.
    let lines = sim.program_lines();
    let wanted = [
        "fingers: #0 (213, 233), #1 (253, 233)",
        "fingers: #0",
        "stroke 2:",
        "fingers: none",
        "stroke 1:",
    ];
    let mut rest = lines.iter();
    for start in wanted {
        assert!(
            rest.any(|line| line.starts_with(start)),
            "{start:?} in {lines:#?}"
        );
    }
    golden::check(
        &golden::firmware_file("ch15-touch", "ch15_two_fingers", Chip::S3),
        &lines,
    )?;
    Ok(())
}
```

`cargo test -p firmware-tests --test ch15_touch` runs the five tests, both chips each
where the program runs on both, in well under a minute.

## The Lab Monitor

The Lab Monitor's touch layer is now in place: a driver per controller behind
`TouchController`, a sampler per board that knows its interrupt line, a transform per
board, and a gesture recognizer whose events travel through a channel to the task that
owns the display. Chapter 16 hands the same sampler's points to LVGL as a pointer input
device; LVGL does its own gesture recognition for its widgets, and the recognizer here
stays for what LVGL does not know about, such as locking the pages. The touch task
owns the bus only while it is the bus's one user: when the board's sensors join the
touch controller on I2C0 in Chapter 25, the bus moves behind a mutex, with an
`I2cDevice` for each driver.

## On a board

- **The GT911's address.** The GT911 picks 0x5D or 0x14 from INT's level while its
  reset is released, so a board that controls both pins chooses the address at
  start-up: drive INT, release reset, wait, then let INT go. On the author's 5-inch S3
  board the GT911's reset is on a CH422G expander, and the bring-up holds INT low to get
  0x5D. If the GT911 answers at neither address, the sequence is wrong.
- **The GT911's configuration.** Its configuration block (from 0x8047, with a checksum)
  is set at the factory for the panel, and it varies between batches of the same board.
  Read it; do not write it unless the coordinates are wrong and you know the values
  that are right, since a bad configuration can leave the panel unresponsive until it
  is rewritten.
- **Polling and the panel.** The author's S3 project polls its GT911 every 15 ms from
  the one task that owns the I²C bus, because a shared-bus wrapper that disabled
  interrupts for each transaction disturbed its RGB panel's scanout. A bus owned by one
  task needs no such wrapper.
- **Noise.** Capacitive sensing is sensitive to a noisy supply and to a missing ground
  plane under the glass. Ghost touches that come and go with a charger plugged in are a
  supply problem, not a driver problem. The controller's filters handle some; the slop
  in the recognizer handles the rest.
- **Interrupt lines.** Touch controllers drive INT low and many leave it floating
  otherwise: enable the pull-up, or check the board has one. A floating line wakes the
  sampler at random.
- **Even windows.** Send the CO5300 windows on even boundaries, as vendor examples do;
  the trace's `Ink::area` rounds them. Other panels have their own rules.
- **Thresholds.** The slop and the swipe distance are in pixels, so they depend on the
  panel's density. Try them with several people's fingers, and on the round panel near
  its edge, where fingers land at an angle.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with no panel
> or touch controller, each of the four programs stopped at its bring-up with a panic
> that names the device that did not answer, such as "no FT5x06: I²C bus: The device did
> not acknowledge its address". That is the failure the first item above describes, met
> without any controller at all; the rest waits for the boards.

## Common pitfalls

- **The GT911's status never cleared.** One report, forever. The mock-bus test catches
  it.
- **"Not ready" taken for "no finger".** Fingers flicker between down and up whenever
  the host reads faster than the controller scans.
- **Coordinates read without the count.** The CST820 keeps the last position in its
  registers after the finger lifts.
- **Axes swapped or mirrored.** Test the four corners on the host, not by tapping the
  middle of the panel, which is where every wrong transform is right.
- **The transform's steps in the wrong order.** Square panels hide it; a 480 × 272 test
  does not.
- **A release after a drag taken for a tap.** The recognizer's `Moving` state exists so
  that it is not.
- **Holding the bus across an `.await` that waits for the panel.** Another task that
  needs the bus waits for the panel too. Keep a bus's lock, or its owner's attention, to
  the transaction.
- **Canceling a read.** A timeout belongs on the wait, not on the I²C transfer.
- **A scene that asks its target for its size.** Under `flush`, the target is a strip.
- **Drawing over stale strips.** `flush` writes every pixel of its area; draw everything
  in the area, or send it from a canvas.
- **A script that starts before the program is ready.** Times count from power-on.

## Summary

- A capacitive controller scans its glass by itself and keeps the last scan in a few
  registers: a count and a record per finger. Read them in one transaction.
- The four controllers differ in addresses, register widths, record layouts and what
  ends a report: the GT911's status must be cleared, the CST92xx's report acknowledged,
  the CST820 and FT5x06 need nothing. One CST92xx driver serves the CST9220 and the
  CST9217, told apart by the chip ID.
- One `TouchController` trait with an async `read` and the controller's resolution hides
  the four drivers; waiting and mapping stay outside it, with the board.
- An interrupt line lets the firmware sleep until a finger lands and then sample on a
  timer while it stays; without one, poll on a ticker. Polling costs transactions and
  wake-ups when idle, and both lose up to a sampling period at a stroke's ends.
- A bus whose users never overlap needs no arbiter: hand it from one owner to the next.
- A transform scales, swaps and mirrors, in that order; four corners and four rotations
  test it. Round panels drop points off the glass and give dials polar coordinates.
- A gesture recognizer is a state machine over timed samples: taps and swipes at the
  lift, long presses while the finger is down, drags as nothing. Cases and properties
  test it on the host.
- A finger's ID lasts from landing to lifting; strokes follow IDs, not places in the
  report. A script's contact number gives the emulated CST9217 its second finger and
  the `custom` board's FT5x06 up to five.
- Touch scripts give exact, repeatable input; a generator writes them, the same text
  drives the command line and the tests, and the `--web` page lets you be the finger.

## Exercises

1. **A quarter turn.** Run `ch15_gestures` with its pages turned a quarter clockwise:
   draw `PagesView` into the screen through a target that maps the turned picture onto
   the panel, and give the sampler `Transform::rotated` with `Rotation::Deg90`. Does a
   swipe to the picture's left still turn to the next page?
   *Hint:* embedded-graphics has no rotating target; write one that wraps the screen's
   target and maps each pixel with the inverse of the touch transform, and check the
   four corners on the host as the transform's test does.

2. **A dial on the round panel.** Turn a finger moving round the Mosaico's edge into a
   value from 0 to 100, as a set-point knob for the Lab Monitor's alarm, and print it
   as it changes.
   *Hint:* `Round::polar` gives the angle; follow the difference between successive
   angles, not the angle itself, so that crossing 12 o'clock does not jump from 359
   to 0.

3. **Double taps.** Add `Gesture::DoubleTap` for two taps within 300 ms and 20 pixels of
   each other. What happens to the first tap: is it reported at once, or held back until
   the double tap is ruled out?
   *Hint:* both designs exist, and each has a cost: a delay on every tap, or a tap
   that a double tap must undo. Write the case tests first, including a tap followed
   by a swipe, and extend the property that a contact is at most one gesture to two
   contacts.

4. **Interrupt and poll, in numbers.** Count the I²C transactions each sampler makes in
   ten seconds without a touch and in ten seconds of a finger held down, on the 4-inch
   board and on the Mosaico.
   *Hint:* a wrapper around the bus that counts transactions, like Chapter 11's
   `CountingDevice`, works for any `I2c`; with the trait, the driver does not notice.

5. **Pinch.** Recognize a two-finger pinch on the AMOLED-1.75's CST9217: report the
   ratio of the fingers' distance at the end to their distance at the start, and drive
   it from a script made with `stroke_with`, as `ch15_two_fingers`'s is. Then run the
   same recognizer on the `custom` board's FT5x06, with a script of its own.
   *Hint:* the recognizer takes one finger; write a second one that takes the first two
   points of each report by ID, and ignore pinches where either finger moved less than
   the slop.
