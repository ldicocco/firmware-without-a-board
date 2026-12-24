// harness: emulate chips=s3 exit-on="t3: done" max-seconds=10 args="--board waveshare-lcd4b --flash-mb 16 --psram-mb 8"
//! Trial T3, RGB part: esp-hal's LCD_CAM in DPI mode driving esp32sim's model
//! of the Waveshare ESP32-S3-Touch-LCD-4B (ST7701S, 480 × 480, 16-bit RGB). The
//! panel's init commands go over a 9-bit SPI bit-banged on the TCA9554 expander's
//! EXIO0 (CS), EXIO1 (MOSI) and EXIO2 (CLK). Then two scanouts, both continuous
//! (`send(true, ..)` over a circular descriptor chain):
//!
//! 1. straight from a PSRAM framebuffer;
//! 2. from two 16-line bounce blocks in internal RAM, which the GDMA EOF interrupt
//!    refills from the PSRAM framebuffer, swapping to a second framebuffer at a
//!    frame boundary.

#![no_std]
#![no_main]

use core::cell::RefCell;

use critical_section::Mutex;
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::dma::{BurstSize, DmaDescriptor, DmaTxBuffer, Owner, Preparation};
use esp_hal::gpio::Level;
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::interrupt::Priority;
use esp_hal::lcd_cam::lcd::dpi::{Config, Dpi, Format, FrameTiming};
use esp_hal::lcd_cam::lcd::{ClockMode, Phase, Polarity};
use esp_hal::lcd_cam::{DmaConfig, DmaExternalBurst, LcdCam};
use esp_hal::peripherals::{DMA, Interrupt, LCD_CAM};
use esp_hal::psram::{Psram, PsramConfig};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use static_cell::ConstStaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

const W: usize = 480;
const H: usize = 480;
const LINE: usize = W * 2;
const FRAME_BYTES: usize = LINE * H;
const EXPANDER: u8 = 0x20;

const INIT: &[&[u8]] = &[
    &[0x11],
    &[0xff, 0x77, 0x01, 0x00, 0x00, 0x10],
    &[0xc0, 0x3b, 0x00],
    &[0x29],
];

/// A circular chain of descriptors: the DMA never runs out of data.
struct Circular {
    descriptors: &'static mut [DmaDescriptor],
    psram: bool,
    /// The largest burst every chunk's start is aligned to.
    align: Option<BurstSize>,
}

impl Circular {
    /// Links `descriptors` over `chunks` in order and back to the first; `eof` marks
    /// the descriptors that raise the EOF interrupt.
    fn new(
        descriptors: &'static mut [DmaDescriptor],
        chunks: impl Iterator<Item = (*mut u8, usize, bool)>,
        psram: bool,
    ) -> Self {
        let mut count = 0;
        let mut zeros = u32::MAX;
        for (descriptor, (buffer, len, eof)) in descriptors.iter_mut().zip(chunks) {
            zeros = zeros.min(buffer.addr().trailing_zeros());
            descriptor.buffer = buffer;
            descriptor.set_size(len);
            descriptor.set_length(len);
            descriptor.set_owner(Owner::Dma);
            descriptor.set_suc_eof(eof);
            count += 1;
        }
        let first: *mut DmaDescriptor = descriptors.as_mut_ptr();
        for (index, descriptor) in descriptors[..count].iter_mut().enumerate() {
            // SAFETY: `(index + 1) % count` is an index into `descriptors`.
            descriptor.next = unsafe { first.add((index + 1) % count) };
        }
        let align = match zeros {
            6.. => Some(BurstSize::Size64),
            5 => Some(BurstSize::Size32),
            4 => Some(BurstSize::Size16),
            3 => Some(BurstSize::Size8),
            2 => Some(BurstSize::Size4),
            _ => None,
        };
        Self {
            descriptors,
            psram,
            align,
        }
    }

    fn eof_addresses(&self) -> impl Iterator<Item = u32> + '_ {
        self.descriptors
            .iter()
            .filter(|d| d.flags.suc_eof())
            .filter_map(|d| u32::try_from(core::ptr::from_ref(d).addr()).ok())
    }
}

// SAFETY: `prepare` hands the DMA the start of a chain that `new` linked over
// buffers that stay valid while the program runs.
unsafe impl DmaTxBuffer for Circular {
    type View = Self;
    type Final = Self;

    fn prepare(&mut self) -> Preparation {
        Preparation {
            start: self.descriptors.as_mut_ptr(),
            accesses_psram: self.psram,
            burst_align: self.align,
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

static DESCRIPTORS: ConstStaticCell<[DmaDescriptor; 120]> =
    ConstStaticCell::new([DmaDescriptor::EMPTY; 120]);

const BLOCK_LINES: usize = 16;
const BLOCK_BYTES: usize = BLOCK_LINES * LINE;
const SEGMENTS: usize = H / BLOCK_LINES;
#[repr(C, align(64))]
struct Block([u8; BLOCK_BYTES]);
static BLOCKS: ConstStaticCell<[Block; 2]> =
    ConstStaticCell::new([Block([0; BLOCK_BYTES]), Block([0; BLOCK_BYTES])]);

struct Refill {
    blocks: [*mut u8; 2],
    eof: [u32; 2],
    segment: [usize; 2],
    front: *const u8,
    pending: Option<*const u8>,
    last: usize,
    refills: u32,
    late: u32,
    swaps: u32,
}
// SAFETY: the pointers lead to the bounce blocks and the PSRAM framebuffers, which
// live as long as the program; only the interrupt handler writes through them.
unsafe impl Send for Refill {}

static REFILL: Mutex<RefCell<Option<Refill>>> = Mutex::new(RefCell::new(None));

#[esp_hal::handler(priority = Priority::Priority3)]
fn scanout_eof() {
    let channel = DMA::regs().ch(0);
    let done = channel.out_eof_des_addr().read().bits();
    channel
        .out_int()
        .clr()
        .write(|w| w.out_eof().clear_bit_by_one());
    critical_section::with(|cs| {
        let mut refill = REFILL.borrow_ref_mut(cs);
        let Some(state) = refill.as_mut() else { return };
        let Some(block) = state.eof.iter().position(|&a| a == done) else {
            return;
        };
        if block == state.last {
            state.late += 1;
        }
        state.last = block;
        let next = (state.segment[block] + 2) % SEGMENTS;
        if next == 0
            && let Some(front) = state.pending.take()
        {
            state.front = front;
            state.swaps += 1;
        }
        state.segment[block] = next;
        // SAFETY: `next` is below `SEGMENTS`, so the segment lies inside the front
        // framebuffer; the block holds `BLOCK_BYTES` and does not overlap it.
        unsafe {
            core::ptr::copy_nonoverlapping(
                state.front.add(next * BLOCK_BYTES),
                state.blocks[block],
                BLOCK_BYTES,
            );
        }
        state.refills += 1;
    });
}

fn expander(i2c: &mut I2c<'_, esp_hal::Blocking>, register: u8, value: u8) {
    i2c.write(EXPANDER, &[register, value])
        .expect("expander write");
}

fn send_command(i2c: &mut I2c<'_, esp_hal::Blocking>, bytes: &[u8]) {
    const CS: u8 = 1 << 0;
    const MOSI: u8 = 1 << 1;
    const CLK: u8 = 1 << 2;
    const IDLE: u8 = 0xf0;
    expander(i2c, 1, IDLE);
    for (index, &byte) in bytes.iter().enumerate() {
        let word = (u16::from(index > 0) << 8) | u16::from(byte);
        for bit in (0..9).rev() {
            let data = if word >> bit & 1 == 1 { MOSI } else { 0 };
            expander(i2c, 1, IDLE | data);
            expander(i2c, 1, IDLE | data | CLK);
        }
    }
    expander(i2c, 1, IDLE | CS);
}

fn fill(frame: &mut [u8], shift: usize) {
    for (index, pixel) in frame.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let (x, y) = (index % W, index / W);
        let color: u16 = match ((x / 120 + shift) % 4, y / 240) {
            (0, 0) => 0xf800,
            (1, 0) => 0x07e0,
            (2, 0) => 0x001f,
            (3, 0) => 0xffff,
            (_, _) => u16::try_from(x / 15).unwrap_or(0) << 11,
        };
        *pixel = color.to_le_bytes();
    }
}

fn frames_seen() -> u32 {
    let raw = LCD_CAM::regs()
        .lc_dma_int_raw()
        .read()
        .lcd_vsync_int_raw()
        .bit();
    if raw {
        LCD_CAM::regs()
            .lc_dma_int_clr()
            .write(|w| w.lcd_vsync_int_clr().set_bit());
    }
    u32::from(raw)
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("t3: on the {}", esp_hal::chip!());

    let mut i2c = I2c::new(
        peripherals.I2C0,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .expect("I2C config")
    .with_sda(peripherals.GPIO47)
    .with_scl(peripherals.GPIO48);
    expander(&mut i2c, 1, 0xf1);
    expander(&mut i2c, 3, 0xf0);
    let started = Instant::now();
    for command in INIT {
        send_command(&mut i2c, command);
        if command[0] == 0x11 {
            Timer::after(Duration::from_millis(120)).await;
        }
    }
    println!("t3: init sent in {} ms", started.elapsed().as_millis());

    let psram = Psram::new(peripherals.PSRAM, PsramConfig::default());
    let (start, size) = psram.raw_parts();
    println!("t3: PSRAM {size} bytes at {start:p}");
    // SAFETY: the mapped PSRAM is not used by anything else in this program.
    let frames = unsafe { core::slice::from_raw_parts_mut(start, 2 * FRAME_BYTES) };
    let (first, second) = frames.split_at_mut(FRAME_BYTES);
    fill(first, 0);
    fill(second, 2);

    let lcd_cam = LcdCam::new(peripherals.LCD_CAM);
    let config = Config::default()
        .with_frequency(Rate::from_mhz(16))
        .with_clock_mode(ClockMode {
            polarity: Polarity::IdleLow,
            phase: Phase::ShiftLow,
        })
        .with_format(Format {
            enable_2byte_mode: true,
            ..Default::default()
        })
        .with_timing(FrameTiming {
            horizontal_active_width: W,
            horizontal_total_width: 520,
            horizontal_blank_front_porch: 20,
            vertical_active_height: H,
            vertical_total_height: 510,
            vertical_blank_front_porch: 20,
            hsync_width: 10,
            vsync_width: 10,
            hsync_position: 0,
        })
        .with_vsync_idle_level(Level::High)
        .with_hsync_idle_level(Level::High)
        .with_de_idle_level(Level::Low)
        .with_disable_black_region(false);
    let mut dpi = Dpi::new(lcd_cam.lcd, peripherals.DMA_CH0, config)
        .expect("DPI config")
        .with_vsync(peripherals.GPIO3)
        .with_hsync(peripherals.GPIO46)
        .with_de(peripherals.GPIO17)
        .with_pclk(peripherals.GPIO9)
        .with_data0(peripherals.GPIO40)
        .with_data1(peripherals.GPIO41)
        .with_data2(peripherals.GPIO42)
        .with_data3(peripherals.GPIO2)
        .with_data4(peripherals.GPIO1)
        .with_data5(peripherals.GPIO21)
        .with_data6(peripherals.GPIO8)
        .with_data7(peripherals.GPIO18)
        .with_data8(peripherals.GPIO45)
        .with_data9(peripherals.GPIO38)
        .with_data10(peripherals.GPIO39)
        .with_data11(peripherals.GPIO10)
        .with_data12(peripherals.GPIO11)
        .with_data13(peripherals.GPIO12)
        .with_data14(peripherals.GPIO13)
        .with_data15(peripherals.GPIO14);

    dpi.apply_dma_config(
        &DmaConfig::default().with_external_burst(DmaExternalBurst::Size64),
    )
    .expect("DMA config");

    // 1. Straight from PSRAM.
    const CHUNK: usize = 4032;
    let base = first.as_mut_ptr();
    let chunks = (0..FRAME_BYTES).step_by(CHUNK).map(|offset| {
        let len = CHUNK.min(FRAME_BYTES - offset);
        (
            // SAFETY: `offset` is below `FRAME_BYTES`, inside the first framebuffer.
            unsafe { base.add(offset) },
            len,
            offset + len == FRAME_BYTES,
        )
    });
    let direct = Circular::new(DESCRIPTORS.take(), chunks, true);
    frames_seen();
    let begun = Instant::now();
    let transfer = match dpi.send(true, direct) {
        Ok(transfer) => transfer,
        Err((error, _, _)) => panic!("send: {error:?}"),
    };
    let mut vsyncs = 0;
    while begun.elapsed() < Duration::from_millis(200) {
        Timer::after(Duration::from_millis(1)).await;
        vsyncs += frames_seen();
    }
    let (dpi, direct) = transfer.stop();
    println!("t3: direct: {vsyncs} VSYNCs in 200 ms");

    // 2. Bounce blocks.
    let blocks: [*mut u8; 2] =
        BLOCKS.take().each_mut().map(|block| block.0.as_mut_ptr());
    for (block, &pointer) in blocks.iter().enumerate() {
        // SAFETY: the first two segments of the first framebuffer, one per block.
        unsafe {
            core::ptr::copy_nonoverlapping(
                base.add(block * BLOCK_BYTES),
                pointer,
                BLOCK_BYTES,
            )
        };
    }
    const PER_BLOCK: usize = 4;
    let piece = BLOCK_BYTES / PER_BLOCK;
    let chunks = (0..2 * PER_BLOCK).map(|index| {
        let block = index / PER_BLOCK;
        let part = index % PER_BLOCK;
        (
            // SAFETY: `part * piece` is below `BLOCK_BYTES`.
            unsafe { blocks[block].add(part * piece) },
            piece,
            part == PER_BLOCK - 1,
        )
    });
    let bounce = Circular::new(direct.descriptors, chunks, false);
    let mut eof = [0_u32; 2];
    for (slot, address) in eof.iter_mut().zip(bounce.eof_addresses()) {
        *slot = address;
    }
    critical_section::with(|cs| {
        REFILL.borrow_ref_mut(cs).replace(Refill {
            blocks,
            eof,
            segment: [0, 1],
            front: base,
            pending: None,
            last: 1,
            refills: 0,
            late: 0,
            swaps: 0,
        });
    });
    esp_hal::interrupt::bind_handler(Interrupt::DMA_OUT_CH0, scanout_eof);
    frames_seen();
    let transfer = match dpi.send(true, bounce) {
        Ok(transfer) => transfer,
        Err((error, _, _)) => panic!("send: {error:?}"),
    };
    DMA::regs()
        .ch(0)
        .out_int()
        .clr()
        .write(|w| w.out_eof().clear_bit_by_one());
    DMA::regs()
        .ch(0)
        .out_int()
        .ena()
        .modify(|_, w| w.out_eof().set_bit());
    let begun = Instant::now();
    let mut vsyncs = 0;
    let mut swapped = false;
    while begun.elapsed() < Duration::from_millis(300) {
        Timer::after(Duration::from_millis(1)).await;
        vsyncs += frames_seen();
        if !swapped && begun.elapsed() > Duration::from_millis(150) {
            let back = second.as_ptr();
            critical_section::with(|cs| {
                if let Some(state) = REFILL.borrow_ref_mut(cs).as_mut() {
                    state.pending = Some(back);
                }
            });
            swapped = true;
        }
    }
    let (refills, late, swaps) = critical_section::with(|cs| {
        REFILL
            .borrow_ref(cs)
            .as_ref()
            .map_or((0, 0, 0), |s| (s.refills, s.late, s.swaps))
    });
    println!(
        "t3: bounce: {vsyncs} VSYNCs in 300 ms, {refills} refills, {late} late, {swaps} swaps"
    );
    core::mem::forget(transfer);
    println!("t3: done");
}
