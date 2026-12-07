// harness: emulate exit-on="ch11_first_screen: done" max-seconds=10 screen=ch11-first-screen args-s3="--board custom --device 12:11:10:9:ili9341" args-s31="--board mosaico"
//! Chapter 11: the Lab Monitor's first screen. A sampler task runs Chapter 6's
//! simulated heater through the filter and the alarm threshold and publishes what the
//! screen shows in a watch; the display task owns the panel, draws the title once,
//! and redraws only the tiles a new value changes, each through a canvas sent in one
//! window. It stops after 4.5 seconds, with the alarm raised.
//!
//! From the repository's root, on the S3 with an ILI9341 on SPI2's default pins:
//! `tools/fw.py s3 run -p ch11-spi-dma-display --bin ch11_first_screen -- --board
//! custom --device 12:11:10:9:ili9341 --tft-png first-screen.png`
//! and on the S31, with the Mosaico's round AMOLED:
//! `tools/fw.py s31 run -p ch11-spi-dma-display --bin ch11_first_screen -- --board
//! mosaico --tft-png first-screen.png`

#![no_std]
#![no_main]

use ch06_sensor_pipeline_logic::{
    Alarm, HEATER_PROFILE, MovingAverage, Reading, SimulatedSensor, Temperature,
    Threshold,
};
use ch11_spi_dma_display::{Panel, PanelParts};
use ch11_spi_dma_display_logic::{
    Layout, Tile, TileView, Title, Traffic, Values, changed_tiles, palette,
};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::{self, Watch};
use embassy_time::{Duration, Instant, Ticker, with_deadline};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the screen updates before the program prints its counts.
const RUN_TIME: Duration = Duration::from_millis(4_500);

/// Chapter 6's alarm, sensor and sampling period.
const RAISE_ABOVE: Temperature = Temperature::from_centi(2800);
const CLEAR_BELOW: Temperature = Temperature::from_centi(2700);
const SENSOR_NOISE: i32 = 30;
const SENSOR_SEED: u32 = 6;
const PERIOD_MS: u32 = 100;

// ANCHOR: watch
/// What the screen shows: only the latest matters, so a display that falls behind
/// skips values instead of queueing them.
static SHOWN: Watch<CriticalSectionRawMutex, Values, 1> = Watch::new();
type ValuesSender = watch::Sender<'static, CriticalSectionRawMutex, Values, 1>;
// ANCHOR_END: watch

// ANCHOR: sampler
/// Samples, smooths and checks ten times a second, and publishes what the screen
/// should show.
#[embassy_executor::task]
async fn sampler(
    mut sensor: SimulatedSensor,
    mut threshold: Threshold,
    shown: ValuesSender,
) {
    let mut average = MovingAverage::<4>::new();
    let mut highest = Temperature::from_centi(i32::MIN);
    let mut ticker = Ticker::every(Duration::from_millis(u64::from(PERIOD_MS)));
    let mut at_ms = 0;
    loop {
        ticker.next().await;
        at_ms += PERIOD_MS;
        let value = average.push(sensor.read(at_ms));
        let reading = Reading { at_ms, value };
        if let Some(transition) = threshold.update(value) {
            println!(
                "sampler: {}",
                Alarm {
                    transition,
                    reading
                }
            );
        }
        highest = highest.max(value);
        shown.send(Values {
            reading,
            highest,
            alarm: threshold.is_raised(),
        });
    }
}
// ANCHOR_END: sampler

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // ANCHOR: parts
    #[cfg(feature = "s3")]
    let parts = PanelParts {
        spi: peripherals.SPI2,
        dma: peripherals.DMA_CH0,
        sclk: peripherals.GPIO12,
        mosi: peripherals.GPIO11,
        cs: peripherals.GPIO10,
        dc: peripherals.GPIO9,
    };
    #[cfg(feature = "s31")]
    let parts = PanelParts {
        spi: peripherals.SPI2,
        dma: peripherals.DMA_AXI_CH0,
        sclk: peripherals.GPIO42,
        cs: peripherals.GPIO50,
        sio0: peripherals.GPIO36,
        sio1: peripherals.GPIO51,
        sio2: peripherals.GPIO35,
        sio3: peripherals.GPIO9,
        reset: peripherals.GPIO44,
        power: peripherals.GPIO60,
    };
    let mut panel = Panel::new(parts).await.expect("the panel starts");
    // ANCHOR_END: parts
    let layout = Layout::new(panel.size()).expect("the column fits the panel");
    println!(
        "ch11_first_screen: on the {}, a {} × {} panel",
        esp_hal::chip!(),
        panel.size().width,
        panel.size().height
    );

    let mut shown = SHOWN.receiver().expect("one receiver: the display");
    let threshold = Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
    let sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
    spawner.spawn(sampler(sensor, threshold, SHOWN.sender()).expect("one sampler"));

    panel.clear(palette::BACKGROUND).await.expect("clear");
    panel
        .draw(layout.title(), &Title)
        .await
        .expect("the title fits the canvas");
    let start_up = panel.traffic();
    println!("display: cleared, title drawn, {start_up}");

    // ANCHOR: display
    let deadline = Instant::now() + RUN_TIME;
    let mut last: Option<Values> = None;
    let mut redraws = [0_u32; Tile::ALL.len()];
    while let Ok(values) = with_deadline(deadline, shown.changed()).await {
        for tile in changed_tiles(last.as_ref(), &values) {
            let drawn = panel
                .draw(layout.tile(tile), &TileView { tile, values })
                .await;
            match drawn {
                Ok(()) => redraws[tile.row()] += 1,
                Err(error) => println!("display: {tile:?} not drawn: {error}"),
            }
        }
        last = Some(values);
    }
    // ANCHOR_END: display

    let [temperature, highest, alarm] = redraws;
    let updates: Traffic = panel.traffic() - start_up;
    println!(
        "display: redrawn temperature {temperature}, highest {highest}, alarm {alarm}: {updates}"
    );
    if let Some(values) = last {
        println!(
            "display: showing {}, alarm {}",
            values.reading, values.alarm
        );
    }
    println!("ch11_first_screen: done");
}
