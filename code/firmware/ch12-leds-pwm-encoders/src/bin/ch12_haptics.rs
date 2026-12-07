// harness: emulate chips=s31 exit-on="ch12_haptics: done" max-seconds=10 args="--board mosaico --script code/firmware/ch12-leds-pwm-encoders/scripts/haptics.txt"
//! Chapter 12: the Lab Monitor's haptic alarm on the ESP-Mosaico (ESP32-S31). The
//! vibration motor on GPIO 8 plays a pattern for each event: a tick when the AI button
//! is pressed, three long pulses when Chapter 6's heater raises the alarm, two short
//! ones when it clears. esp-hal 1.2.3 has no LEDC driver for the S31, so the motor is
//! a plain output: on or off. The status ring's colors go out too, as a WS2812 bit
//! stream on SPI2's MOSI, since esp32sim does not model the S31's RMT.
//!
//! From the repository's root:
//! `tools/fw.py s31 run -p ch12-leds-pwm-encoders --bin ch12_haptics -- --board
//! mosaico --script code/firmware/ch12-leds-pwm-encoders/scripts/haptics.txt
//! --max-seconds 10`

#![no_std]
#![no_main]

use ch06_sensor_pipeline_logic::{
    Alarm, HEATER_PROFILE, MovingAverage, Reading, SimulatedSensor, Temperature,
    Threshold,
};
use ch12_leds_pwm_encoders_logic::spi_ws2812::{self, encoded_len};
use ch12_leds_pwm_encoders_logic::{Event, Lightness, Page, RING_LEDS, Status, ring};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{self, Channel};
use embassy_time::{Duration, Instant, Ticker, Timer};
use esp_backtrace as _;
use esp_hal::Async;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config, Spi, SpiDma};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the program runs: past the alarm's clearing at 6.3 s.
const RUN_TIME: Duration = Duration::from_millis(7_500);

/// Chapter 6's alarm, sensor and sampling period.
const RAISE_ABOVE: Temperature = Temperature::from_centi(2800);
const CLEAR_BELOW: Temperature = Temperature::from_centi(2700);
const SENSOR_NOISE: i32 = 30;
const SENSOR_SEED: u32 = 6;
const PERIOD_MS: u32 = 100;
const DEBOUNCE: Duration = Duration::from_millis(30);

type Shared = CriticalSectionRawMutex;

/// Events for the motor, in order: none may be lost.
static EVENTS: Channel<Shared, Event, 4> = Channel::new();
type EventSender = channel::Sender<'static, Shared, Event, 4>;
type EventReceiver = channel::Receiver<'static, Shared, Event, 4>;

/// Status changes for the LED stream.
static STATUS: Channel<Shared, Status, 4> = Channel::new();
type StatusSender = channel::Sender<'static, Shared, Status, 4>;
type StatusReceiver = channel::Receiver<'static, Shared, Status, 4>;

// ANCHOR: motor
/// Plays each event's pattern on the motor, one after the other.
#[embassy_executor::task]
async fn motor(mut pin: Output<'static>, events: EventReceiver) {
    loop {
        let event = events.receive().await;
        let start = Instant::now();
        for buzz in event.pattern() {
            pin.set_high();
            Timer::after(Duration::from_millis(u64::from(buzz.on_ms))).await;
            pin.set_low();
            Timer::after(Duration::from_millis(u64::from(buzz.off_ms))).await;
        }
        println!(
            "motor: {event:?} played in {} ms",
            start.elapsed().as_millis()
        );
    }
}
// ANCHOR_END: motor

/// A tick for every press of the AI button (active low).
#[embassy_executor::task]
async fn ai_button(mut button: Input<'static>, events: EventSender) {
    loop {
        button.wait_for_falling_edge().await;
        println!("button: pressed at {} ms", Instant::now().as_millis());
        events.send(Event::Tap).await;
        Timer::after(DEBOUNCE).await;
        button.wait_for_high().await;
    }
}

/// Chapter 6's heater through the filter and the threshold: alarm transitions go to
/// the motor, status changes to the LEDs.
#[embassy_executor::task]
async fn sampler(
    mut sensor: SimulatedSensor,
    mut threshold: Threshold,
    events: EventSender,
    statuses: StatusSender,
) {
    let mut average = MovingAverage::<4>::new();
    let mut shown = Status::Normal;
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
            events.send(Event::from(transition)).await;
        }
        let status = Status::of(value, &threshold);
        if status != shown {
            shown = status;
            statuses.send(status).await;
        }
    }
}

// ANCHOR: pixels
/// Sends the status ring's colors as a WS2812 bit stream on SPI2's MOSI, at each
/// status change: four SPI bits per LED bit at 3.2 MHz, with DMA.
#[embassy_executor::task]
async fn pixels(mut spi: SpiDma<'static, Async>, statuses: StatusReceiver) {
    let mut frame = [0_u8; encoded_len(RING_LEDS)];
    let mut status = Status::Normal;
    loop {
        let colors = ring(Page::Readings, status, Lightness::FULL);
        let Some(len) = spi_ws2812::encode(&colors, &mut frame) else {
            println!("pixels: the frame buffer is too small");
            return;
        };
        let start = Instant::now();
        match spi.write_async(&frame[..len]).await {
            Ok(()) => println!(
                "pixels: {status}, {len} bytes in {} us",
                start.elapsed().as_micros()
            ),
            Err(error) => println!("pixels: not sent: {error:?}"),
        }
        status = statuses.receive().await;
    }
}
// ANCHOR_END: pixels

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("ch12_haptics: on the {}", esp_hal::chip!());

    // ANCHOR: gpio
    // The motor's driver has a pull-down on its gate: low is off.
    let motor_pin = Output::new(peripherals.GPIO8, Level::Low, OutputConfig::default());
    let button = Input::new(
        peripherals.GPIO7,
        InputConfig::default().with_pull(Pull::Up),
    );
    // ANCHOR_END: gpio

    // ANCHOR: spi
    let config = Config::default()
        .with_frequency(Rate::from_hz(spi_ws2812::SPI_HZ))
        .with_mode(Mode::_0);
    let spi = Spi::new(peripherals.SPI2, config)
        .expect("3.2 MHz is a valid frequency")
        .with_mosi(peripherals.GPIO20)
        .with_dma(peripherals.DMA_AXI_CH0)
        .into_async();
    // ANCHOR_END: spi

    let threshold = Threshold::new(RAISE_ABOVE, CLEAR_BELOW).expect("ordered limits");
    let sensor = SimulatedSensor::new(&HEATER_PROFILE, SENSOR_NOISE, SENSOR_SEED);
    spawner.spawn(motor(motor_pin, EVENTS.receiver()).expect("one motor"));
    spawner.spawn(ai_button(button, EVENTS.sender()).expect("one button"));
    spawner.spawn(pixels(spi, STATUS.receiver()).expect("one LED stream"));
    spawner.spawn(
        sampler(sensor, threshold, EVENTS.sender(), STATUS.sender())
            .expect("one sampler"),
    );

    Timer::after(RUN_TIME).await;
    println!("ch12_haptics: done");
}
