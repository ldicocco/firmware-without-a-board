//! The S3's RGB panel on the Waveshare ESP32-S3-Touch-LCD-4B: the ST7701S woken
//! through the TCA9554, LCD_CAM in DPI mode, and two ways to keep it fed.
//!
//! - [`Direct`]: the DMA reads the framebuffer in PSRAM, round and round, with no
//!   help from the CPU. An interrupt at the end of each frame counts frames.
//! - [`Scanout`]: the DMA reads two small bounce blocks in internal RAM, round and
//!   round; at the end of each block an interrupt copies the next lines of the
//!   framebuffer into it. The framebuffer can be swapped for another at a frame's
//!   start, which makes double buffering.

use core::cell::RefCell;

use ch14_large_panels_logic::{
    Bounce, ByteOrder, FrameClock, Framebuffer, RefillPlan, RgbTiming, ST7701S_INIT,
    Tca9554, ThreeWire,
};
use critical_section::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;
use esp_hal::dma::aligned::DmaAlignedMut;
use esp_hal::dma::{BurstSize, DmaDescriptor, DmaTxBuffer, Owner, Preparation};
use esp_hal::gpio::Level;
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::interrupt::{InterruptHandler, Priority};
use esp_hal::lcd_cam::lcd::dpi::{Config, Dpi, DpiTransfer, Format, FrameTiming};
use esp_hal::lcd_cam::lcd::{ClockMode, Phase, Polarity};
use esp_hal::lcd_cam::{DmaConfig, DmaExternalBurst, LcdCam};
use esp_hal::peripherals::{DMA, Interrupt};
use esp_hal::time::Rate;
use esp_hal::{Async, Blocking};

use crate::Error;
use crate::board::Lcd4bParts;

/// The panel's size and its framebuffer's.
pub const WIDTH: u16 = 480;
pub const HEIGHT: u16 = 480;
// `usize::from` is not `const`; `as` widens the `u16`s and loses nothing.
pub const LINE_BYTES: usize = WIDTH as usize * 2;
pub const FRAME_BYTES: usize = LINE_BYTES * HEIGHT as usize;
const TIMING: RgbTiming = RgbTiming::WAVESHARE_LCD4B;
/// The TCA9554's I²C address: its A0 to A2 pins are tied low on this board.
const EXPANDER: u8 = 0x20;

// ANCHOR: panel_on
/// Sends the ST7701S its init sequence over the 9-bit SPI on the TCA9554's EXIO0 to
/// EXIO2, and gives the I²C bus back (the touch controller is on it too). Returns
/// how many commands went out.
pub async fn panel_on(
    i2c: I2c<'static, Async>,
) -> Result<(I2c<'static, Async>, usize), Error> {
    let wires = ThreeWire::LCD4B;
    // Every expander pin high: chip select inactive; then the three made outputs.
    let mut expander = Tca9554::new(i2c, EXPANDER, wires.pins(), 0xff).await?;
    for command in ST7701S_INIT {
        wires.send(&mut expander, command).await?;
        if command.delay_ms > 0 {
            Timer::after(Duration::from_millis(u64::from(command.delay_ms))).await;
        }
    }
    Ok((expander.release(), ST7701S_INIT.len()))
}
// ANCHOR_END: panel_on

// ANCHOR: dpi_config
/// LCD_CAM's DPI settings for `timing`: sixteen data lines, pixels as they are in
/// memory, the sync lines idle high and data enable idle low.
fn dpi_config(timing: &RgbTiming) -> Config {
    let to_usize = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
    let (h, v) = (timing.horizontal, timing.vertical);
    Config::default()
        .with_frequency(Rate::from_hz(timing.pixel_clock_hz))
        .with_clock_mode(ClockMode {
            polarity: Polarity::IdleLow,
            phase: Phase::ShiftLow,
        })
        .with_format(Format {
            enable_2byte_mode: true,
            ..Format::default()
        })
        .with_timing(FrameTiming {
            horizontal_active_width: usize::from(h.active),
            horizontal_total_width: to_usize(h.total()),
            horizontal_blank_front_porch: to_usize(h.before_active()),
            vertical_active_height: usize::from(v.active),
            vertical_total_height: to_usize(v.total()),
            vertical_blank_front_porch: to_usize(v.before_active()),
            hsync_width: usize::from(h.sync),
            vsync_width: usize::from(v.sync),
            hsync_position: 0,
        })
        .with_vsync_idle_level(Level::High)
        .with_hsync_idle_level(Level::High)
        .with_de_idle_level(Level::Low)
        .with_disable_black_region(false)
}
// ANCHOR_END: dpi_config

/// The two halves of the board's display: the I²C bus, which wakes the panel, and
/// LCD_CAM, ready to scan out.
pub struct Lcd4b {
    pub i2c: I2c<'static, Async>,
    pub dpi: Dpi<'static, Blocking>,
}

// ANCHOR: lcd4b
/// Sets up the board's I²C bus and LCD_CAM in DPI mode on the board's pins.
pub fn lcd4b(parts: Lcd4bParts) -> Result<Lcd4b, Error> {
    let i2c = I2c::new(
        parts.i2c,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .map_err(|_| Error::Config)?
    .with_sda(parts.sda)
    .with_scl(parts.scl)
    .into_async();
    let lcd_cam = LcdCam::new(parts.lcd_cam);
    let (b0, b1, b2, b3, b4) = parts.blue;
    let (g0, g1, g2, g3, g4, g5) = parts.green;
    let (r0, r1, r2, r3, r4) = parts.red;
    let dpi = Dpi::new(lcd_cam.lcd, parts.dma, dpi_config(&TIMING))
        .map_err(|_| Error::Config)?
        .with_pclk(parts.pclk)
        .with_hsync(parts.hsync)
        .with_vsync(parts.vsync)
        .with_de(parts.de)
        .with_data0(b0)
        .with_data1(b1)
        .with_data2(b2)
        .with_data3(b3)
        .with_data4(b4)
        .with_data5(g0)
        .with_data6(g1)
        .with_data7(g2)
        .with_data8(g3)
        .with_data9(g4)
        .with_data10(g5)
        .with_data11(r0)
        .with_data12(r1)
        .with_data13(r2)
        .with_data14(r3)
        .with_data15(r4);
    Ok(Lcd4b { i2c, dpi })
}
// ANCHOR_END: lcd4b

// ANCHOR: circular
/// A ring of DMA descriptors: the last points back to the first, so the DMA never
/// runs out of pixels and LCD_CAM, told to go on to the next frame, never stops.
pub struct Circular {
    descriptors: &'static mut [DmaDescriptor],
    in_psram: bool,
    /// The largest burst every piece's start is aligned to.
    burst_align: Option<BurstSize>,
}

impl Circular {
    /// Links the descriptors over `pieces`, in order and round to the first. Each
    /// piece is a pointer, a length and whether it ends with an EOF, which raises
    /// the DMA's EOF interrupt once the piece has gone out. The pieces must stay put
    /// for as long as the DMA runs.
    fn new(
        descriptors: &'static mut [DmaDescriptor],
        pieces: impl Iterator<Item = (*mut u8, usize, bool)>,
        in_psram: bool,
    ) -> Result<Self, Error> {
        let mut used = 0;
        let mut align = u32::MAX;
        for (descriptor, (buffer, len, eof)) in descriptors.iter_mut().zip(pieces) {
            align = align.min(buffer.addr().trailing_zeros());
            descriptor.buffer = buffer;
            descriptor.set_size(len);
            descriptor.set_length(len);
            descriptor.set_suc_eof(eof);
            descriptor.set_owner(Owner::Dma);
            used += 1;
        }
        let ring = descriptors.get_mut(..used).ok_or(Error::Config)?;
        let first: *mut DmaDescriptor = ring.as_mut_ptr();
        for (index, descriptor) in ring.iter_mut().enumerate() {
            let next = (index + 1) % used;
            // SAFETY: `next` is an index into `ring`, which `first` starts.
            descriptor.next = unsafe { first.add(next) };
        }
        Ok(Self {
            descriptors: ring,
            in_psram,
            burst_align: burst_for(align),
        })
    }

    /// The addresses of the descriptors that end with an EOF, in order: what the
    /// DMA's `OUT_EOF_DES_ADDR` register holds after each.
    fn eof_addresses(&self) -> impl Iterator<Item = u32> + '_ {
        self.descriptors
            .iter()
            .filter(|descriptor| descriptor.flags.suc_eof())
            .map(|descriptor| core::ptr::from_ref(descriptor).addr())
            .filter_map(|address| u32::try_from(address).ok())
    }
}

/// The largest burst that an address with `zeros` trailing zero bits is aligned to.
fn burst_for(zeros: u32) -> Option<BurstSize> {
    match zeros {
        6.. => Some(BurstSize::Size64),
        5 => Some(BurstSize::Size32),
        4 => Some(BurstSize::Size16),
        3 => Some(BurstSize::Size8),
        2 => Some(BurstSize::Size4),
        _ => None,
    }
}

// SAFETY: the descriptors form a ring over memory that lives for the whole program,
// in internal RAM or (with `in_psram`) in PSRAM, in pieces the burst size divides.
// The DMA never writes them back (`auto_write_back` is off) and never checks their
// owner bits, so `prepare` can hand out the same ring again.
unsafe impl DmaTxBuffer for Circular {
    type View = Self;
    type Final = Self;

    fn prepare(&mut self) -> Preparation {
        Preparation {
            start: self.descriptors.as_mut_ptr(),
            accesses_psram: self.in_psram,
            burst_align: self.burst_align,
            check_owner: Some(false),
            auto_write_back: false,
        }
    }

    fn into_view(self) -> Self {
        self
    }

    fn from_view(view: Self) -> Self {
        view
    }
}
// ANCHOR_END: circular

/// The bytes one descriptor covers in a PSRAM framebuffer: under the descriptor's
/// limit of 4,095, and a whole number of 64-byte bursts.
const PSRAM_PIECE: usize = 4032;

/// Descriptors for a whole frame in PSRAM, 115 of them.
pub const FRAME_DESCRIPTORS: usize = FRAME_BYTES.div_ceil(PSRAM_PIECE);

/// LCD_CAM, started on a DMA ring.
type Running = DpiTransfer<'static, Circular, Blocking>;

/// Tells the DMA's out channel 0 to raise its interrupt at each EOF, after
/// `handler` is bound to it. The DPI driver owns the channel but takes no
/// interrupt from it, so the program may.
fn listen_for_eof(handler: InterruptHandler) {
    esp_hal::interrupt::bind_handler(Interrupt::DMA_OUT_CH0, handler);
    let channel = DMA::regs().ch(0);
    channel
        .out_int()
        .clr()
        .write(|w| w.out_eof().clear_bit_by_one());
    channel.out_int().ena().modify(|_, w| w.out_eof().set_bit());
}

/// Clears the EOF interrupt and says which descriptor raised it.
fn take_eof() -> u32 {
    let channel = DMA::regs().ch(0);
    let finished = channel.out_eof_des_addr().read().bits();
    channel
        .out_int()
        .clr()
        .write(|w| w.out_eof().clear_bit_by_one());
    finished
}

// ANCHOR: direct
/// Frames counted by the direct scanout's interrupt.
static DIRECT_FRAMES: Mutex<RefCell<FrameClock>> =
    Mutex::new(RefCell::new(FrameClock::new()));

/// The DMA has sent a whole frame: count it.
#[esp_hal::handler(priority = Priority::Priority2)]
fn frame_sent() {
    take_eof();
    let now = Instant::now().as_micros();
    critical_section::with(|cs| DIRECT_FRAMES.borrow_ref_mut(cs).tick(now));
}

/// The panel scanning a framebuffer in PSRAM, with no work for the CPU.
pub struct Direct {
    _running: Running,
}

impl Direct {
    /// Starts LCD_CAM on a ring over `frame`. The CPU wrote the frame through its
    /// data cache, and the DMA reads PSRAM itself: the frame's cache lines go back
    /// to PSRAM first, or the panel shows what PSRAM held before.
    pub fn start(
        mut dpi: Dpi<'static, Blocking>,
        descriptors: &'static mut [DmaDescriptor; FRAME_DESCRIPTORS],
        frame: &'static mut [u8],
    ) -> Result<Self, Error> {
        let frame = frame.get_mut(..FRAME_BYTES).ok_or(Error::Config)?;
        // Checks that the frame is where and how the DMA can read it, too.
        let mut aligned = DmaAlignedMut::new(frame)?;
        aligned.writeback();
        let base = aligned.into_inner().as_mut_ptr();
        let pieces = (0..FRAME_BYTES).step_by(PSRAM_PIECE).map(|offset| {
            let len = PSRAM_PIECE.min(FRAME_BYTES - offset);
            // SAFETY: `offset` is inside the frame, and so is `offset + len`.
            let start = unsafe { base.add(offset) };
            (start, len, offset + len == FRAME_BYTES)
        });
        let ring = Circular::new(descriptors, pieces, true)?;
        // PSRAM gives its best in 64-byte bursts, which every piece holds whole.
        dpi.apply_dma_config(
            &DmaConfig::default().with_external_burst(DmaExternalBurst::Size64),
        )
        .map_err(|_| Error::Config)?;
        listen_for_eof(frame_sent);
        let running = dpi.send(true, ring).map_err(|(error, _, _)| error)?;
        Ok(Self { _running: running })
    }

    /// The frames sent so far.
    pub fn frames(&self) -> FrameClock {
        critical_section::with(|cs| *DIRECT_FRAMES.borrow_ref(cs))
    }
}
// ANCHOR_END: direct

// ANCHOR: bounce_layout
/// Two blocks of sixteen lines: 30 KiB of internal RAM, one refilled every 520 µs.
pub const BOUNCE: Bounce = Bounce {
    lines: 16,
    blocks: 2,
};
pub const BLOCK_BYTES: usize = BOUNCE.block_bytes(LINE_BYTES);
/// Each block in four descriptors of four lines.
const PIECES_PER_BLOCK: usize = 4;
pub const BOUNCE_DESCRIPTORS: usize = 2 * PIECES_PER_BLOCK;

/// A bounce block, word-aligned as the DMA needs in internal RAM.
#[repr(C, align(4))]
pub struct Block(pub [u8; BLOCK_BYTES]);
// ANCHOR_END: bounce_layout

/// What the bounce scanout counted: frames, copies, and blocks it missed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanoutStats {
    pub frames: FrameClock,
    pub refills: u32,
    pub missed: u32,
    pub swaps: u32,
}

// ANCHOR: shared
/// Everything the EOF interrupt works with. It lives in a `Mutex<RefCell<..>>`, as
/// in Chapter 4: the interrupt and the program each take it inside a critical
/// section.
struct Shared {
    plan: RefillPlan,
    /// The blocks the DMA reads, as the CPU sees them.
    blocks: [&'static mut [u8]; 2],
    /// The address of each block's last descriptor.
    eof: [u32; 2],
    /// The framebuffer on the panel, the one waiting to go on it, and the one it
    /// replaced, waiting to be taken back.
    front: &'static mut [u8],
    pending: Option<&'static mut [u8]>,
    retired: Option<&'static mut [u8]>,
    stats: ScanoutStats,
}

static SHARED: Mutex<RefCell<Option<Shared>>> = Mutex::new(RefCell::new(None));
/// Raised when a pending framebuffer has gone on the panel.
static SWAPPED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
// ANCHOR_END: shared

// ANCHOR: refill_interrupt
/// The DMA has finished with a block: copy the next lines into it.
#[esp_hal::handler(priority = Priority::Priority3)]
fn block_sent() {
    let finished = take_eof();
    critical_section::with(|cs| {
        if let Some(shared) = SHARED.borrow_ref_mut(cs).as_mut() {
            shared.block_sent(finished);
        }
    });
}

impl Shared {
    fn block_sent(&mut self, finished: u32) {
        let Some(block) = self.eof.iter().position(|&address| address == finished)
        else {
            return;
        };
        let Some(refill) = u8::try_from(block).ok().and_then(|b| self.plan.done(b))
        else {
            return;
        };
        if refill.frame_start {
            self.stats.frames.tick(Instant::now().as_micros());
            if let Some(next) = self.pending.take() {
                self.retired = Some(core::mem::replace(&mut self.front, next));
                self.stats.swaps += 1;
                SWAPPED.signal(());
            }
        }
        self.stats.missed += u32::from(refill.missed);
        let start = usize::from(refill.segment) * BLOCK_BYTES;
        let lines = self.front.get(start..start + BLOCK_BYTES);
        if let (Some(lines), Some(target)) = (lines, self.blocks.get_mut(block)) {
            target.copy_from_slice(lines);
            self.stats.refills += 1;
        }
    }
}
// ANCHOR_END: refill_interrupt

// ANCHOR: scanout
/// The panel scanning through bounce blocks, from a framebuffer that
/// [`Scanout::present`] can swap for another at a frame's start.
pub struct Scanout {
    _running: Running,
}

impl Scanout {
    /// Fills the blocks with the frame's first lines, links them into a ring and
    /// starts LCD_CAM on it, with the EOF interrupt refilling the blocks.
    pub fn start(
        dpi: Dpi<'static, Blocking>,
        descriptors: &'static mut [DmaDescriptor; BOUNCE_DESCRIPTORS],
        blocks: &'static mut [Block; 2],
        front: &'static mut [u8],
    ) -> Result<Self, Error> {
        let plan = RefillPlan::new(BOUNCE, HEIGHT).ok_or(Error::Config)?;
        let [first, second] = blocks;
        let mut blocks = [first.0.as_mut_slice(), second.0.as_mut_slice()];
        for (block, segment) in plan.first_fill() {
            let start = usize::from(segment) * BLOCK_BYTES;
            let lines = front.get(start..start + BLOCK_BYTES).ok_or(Error::Config)?;
            blocks[usize::from(block)].copy_from_slice(lines);
        }
        let piece = BLOCK_BYTES / PIECES_PER_BLOCK;
        let starts = blocks.each_mut().map(|block| block.as_mut_ptr());
        let pieces = (0..BOUNCE_DESCRIPTORS).map(|index| {
            let (block, part) = (index / PIECES_PER_BLOCK, index % PIECES_PER_BLOCK);
            // SAFETY: `part * piece` is inside the block.
            let start = unsafe { starts[block].add(part * piece) };
            (start, piece, part == PIECES_PER_BLOCK - 1)
        });
        let ring = Circular::new(descriptors, pieces, false)?;
        let mut eof = [0; 2];
        for (slot, address) in eof.iter_mut().zip(ring.eof_addresses()) {
            *slot = address;
        }
        critical_section::with(|cs| {
            SHARED.replace(
                cs,
                Some(Shared {
                    plan,
                    blocks,
                    eof,
                    front,
                    pending: None,
                    retired: None,
                    stats: ScanoutStats::default(),
                }),
            )
        });
        listen_for_eof(block_sent);
        let running = dpi.send(true, ring).map_err(|(error, _, _)| error)?;
        Ok(Self { _running: running })
    }

    /// Puts `frame` on the panel at the next frame's start, and gives back the
    /// framebuffer it replaced, which nothing reads any more.
    pub async fn present(&self, frame: &'static mut [u8]) -> &'static mut [u8] {
        SWAPPED.reset();
        // `SHARED` is never `None` here: `start` fills it before a `Scanout` exists,
        // and nothing empties it.
        critical_section::with(|cs| {
            if let Some(shared) = SHARED.borrow_ref_mut(cs).as_mut() {
                shared.pending = Some(frame);
            }
        });
        loop {
            SWAPPED.wait().await;
            let retired = critical_section::with(|cs| {
                SHARED
                    .borrow_ref_mut(cs)
                    .as_mut()
                    .and_then(|shared| shared.retired.take())
            });
            if let Some(retired) = retired {
                return retired;
            }
        }
    }

    /// What the scanout has counted so far.
    pub fn stats(&self) -> ScanoutStats {
        critical_section::with(|cs| {
            SHARED
                .borrow_ref(cs)
                .as_ref()
                .map(|shared| shared.stats)
                .unwrap_or_default()
        })
    }
}
// ANCHOR_END: scanout

impl Scanout {
    // ANCHOR: write_front
    /// Copies rendered pixels into the framebuffer on the panel: `pixels` holds
    /// `area`'s rows one after the other, each pixel's bytes in `order`. Each row
    /// is copied in its own critical section, so the refill interrupt waits for one
    /// row at most. The panel may show a frame that is half old, half new: single
    /// buffering, as in Chapter 14. LVGL's strips come this way (Chapter 16).
    pub fn write_front(
        &self,
        area: Rectangle,
        pixels: &[u8],
        order: ByteOrder,
    ) -> Result<(), Error> {
        let panel =
            Rectangle::new(Point::zero(), Size::new(WIDTH.into(), HEIGHT.into()));
        let (Ok(x), Ok(y), Ok(height)) = (
            usize::try_from(area.top_left.x),
            usize::try_from(area.top_left.y),
            usize::try_from(area.size.height),
        ) else {
            return Err(Error::Area(area));
        };
        let run = Framebuffer::row_bytes(area.size);
        if panel.intersection(&area) != area || pixels.len() < run * height {
            return Err(Error::Area(area));
        }
        for (index, row) in pixels.chunks_exact(run).take(height).enumerate() {
            let start = (y + index) * LINE_BYTES + x * 2;
            critical_section::with(|cs| {
                let mut shared = SHARED.borrow_ref_mut(cs);
                let out = shared
                    .as_mut()
                    .and_then(|shared| shared.front.get_mut(start..start + run));
                if let Some(out) = out {
                    copy_little_endian(out, row, order);
                }
            });
        }
        Ok(())
    }
    // ANCHOR_END: write_front
}

/// Copies `row` into `out`, low byte first as LCD_CAM sends it.
fn copy_little_endian(out: &mut [u8], row: &[u8], order: ByteOrder) {
    match order {
        ByteOrder::Little => out.copy_from_slice(row),
        ByteOrder::Big => {
            let pairs = out.as_chunks_mut::<2>().0.iter_mut();
            for (pair, &[high, low]) in pairs.zip(row.as_chunks::<2>().0) {
                *pair = [low, high];
            }
        }
    }
}
