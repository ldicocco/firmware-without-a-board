// harness: emulate chips=s3 exit-on="ch24_heater: done" max-seconds=40 peer=lab-heater
//! Chapter 24: a heater block held at 45 °C by an on-off thermostat. Its probe,
//! a TMP05, sends the temperature as the ratio of a pulse's high and low times
//! on GPIO 18; the program switches the heater on GPIO 5, watches the block's
//! thermal cutout on GPIO 6, and answers a bench computer's commands on UART1
//! (TX on GPIO 17, RX on GPIO 21). The block, its probe and the bench computer
//! are a program in another process, code/host's `lab-heater`, which esp32sim
//! reaches through `--board socket:` (the S3 only, of the book's chips) and
//! which keeps emulated time with the chip.
//!
//! From the repository's root, the peer first, since it listens:
//! `cargo run -q --manifest-path code/host/Cargo.toml -p lab-heater -- /tmp/heater.sock &`
//! `tools/fw.py s3 run -p ch24-board-models --bin ch24_heater -- --board
//! socket:/tmp/heater.sock --max-seconds 40 --exit-on "ch24_heater: done"`

#![no_std]
#![no_main]

use core::cell::Cell;
use core::fmt::{self, Write as _};

use ch06_sensor_pipeline_logic::Temperature;
use ch24_board_models::{heater_rig, start_rig};
use ch24_board_models_logic::heater::{Command, Status, Terminal, Thermostat, tmp05};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_time::{Duration, Instant, with_timeout};
use embedded_io_async::Write as _;
use esp_backtrace as _;
use esp_hal::Async;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::Input;
use esp_hal::timer::timg::TimerGroup;
use esp_hal::uart::Uart;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

/// How long the program holds the block at its setpoint.
const RUN: Duration = Duration::from_secs(20);
/// The probe sends a reading about every 115 ms; half a second without one is
/// a probe that has gone silent.
const SILENT: Duration = Duration::from_millis(500);

/// Readings from the probe's task to the thermostat.
static READINGS: Channel<CriticalSectionRawMutex, Temperature, 8> = Channel::new();

/// The rig's latest reading and the heater's state, for the terminal: `main`
/// writes it at every reading, the terminal reads it at every command.
static STATUS: Mutex<CriticalSectionRawMutex, Cell<Option<Status>>> =
    Mutex::new(Cell::new(None));

/// Milliseconds shown as seconds with one decimal: "12.3 s".
struct Seconds(u64);

impl fmt::Display for Seconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{} s", self.0 / 1000, self.0 % 1000 / 100)
    }
}

// ANCHOR: probe
/// Times the probe's pulses and passes the readings on: one a period, from
/// the rising edge that starts it to the next.
#[embassy_executor::task]
async fn probe(mut line: Input<'static>) {
    // The probe runs whether or not anyone listens: start at a period's start.
    line.wait_for_rising_edge().await;
    let mut rose = Instant::now();
    loop {
        line.wait_for_falling_edge().await;
        let fell = Instant::now();
        line.wait_for_rising_edge().await;
        let next = Instant::now();
        match tmp05((fell - rose).as_micros(), (next - fell).as_micros()) {
            Ok(temperature) => READINGS.send(temperature).await,
            Err(error) => println!("probe: {error}"),
        }
        rose = next;
    }
}
// ANCHOR_END: probe

// ANCHOR: terminal
/// Answers the bench computer on UART1: one line for each command line.
#[embassy_executor::task]
async fn terminal(mut uart: Uart<'static, Async>) {
    let mut terminal = Terminal::new();
    let mut received = [0; 16];
    loop {
        let count = match uart.read_async(&mut received).await {
            Ok(count) => count,
            Err(error) => {
                println!("terminal: {error}");
                continue;
            }
        };
        for command in received[..count].iter().filter_map(|&b| terminal.push(b)) {
            let mut answer = heapless::String::<64>::new();
            // 64 bytes hold every answer, so the writes cannot run out of room.
            let _ = match command {
                Ok(Command::Status) => match STATUS.lock(Cell::get) {
                    Some(status) => writeln!(answer, "{status}"),
                    None => writeln!(answer, "no reading yet"),
                },
                Err(error) => writeln!(answer, "error: {error}"),
            };
            if let Err(error) = uart.write_all(answer.as_bytes()).await {
                println!("terminal: {error}");
            }
        }
    }
}
// ANCHOR_END: terminal

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    println!("ch24_heater: on the {}", esp_hal::chip!());

    let mut rig = match start_rig(heater_rig!(peripherals)) {
        Ok(rig) => rig,
        Err(error) => panic!("heater rig: {error}"),
    };
    spawner.spawn(probe(rig.probe).expect("one probe task"));
    spawner.spawn(terminal(rig.terminal).expect("one terminal task"));

    // ANCHOR: control
    let mut thermostat =
        Thermostat::new(Temperature::from_centi(4450), Temperature::from_centi(4550))
            .expect("the limits are in order");
    let start = Instant::now();
    let mut heating_since: Option<Instant> = None;
    let mut heated = Duration::from_ticks(0);
    let mut switches = 0;
    let mut readings = 0u32;
    while start.elapsed() < RUN {
        let Ok(temperature) = with_timeout(SILENT, READINGS.receive()).await else {
            // Never heat blind. The thermostat keeps its state, so the heater
            // goes on again at the next reading if the block still needs heat.
            rig.heater.set_low();
            if let Some(since) = heating_since.take() {
                heated += Instant::now() - since;
                switches += 1;
            }
            println!("probe silent: heater off");
            continue;
        };
        if rig.cutout.is_high() {
            rig.heater.set_low();
            println!("cutout open at {temperature}: heater off");
            break;
        }
        // A heater that is off while the thermostat wants heat goes on: at the
        // first reading if the block is cold, and after a silent probe.
        let switched = thermostat
            .update(temperature)
            .or((heating_since.is_none() && thermostat.heating()).then_some(true));
        let now = Instant::now();
        let at = Seconds((now - start).as_millis());
        match switched {
            Some(true) => {
                rig.heater.set_high();
                heating_since = Some(now);
                switches += 1;
                println!("{at}: heater on at {temperature}");
            }
            Some(false) => {
                rig.heater.set_low();
                if let Some(since) = heating_since.take() {
                    heated += now - since;
                }
                switches += 1;
                println!("{at}: heater off at {temperature}");
            }
            None if readings.is_multiple_of(10) => println!("{at}: {temperature}"),
            None => {}
        }
        let heating = heating_since.is_some();
        STATUS.lock(|status| {
            status.set(Some(Status {
                temperature,
                heating,
            }))
        });
        readings += 1;
    }
    rig.heater.set_low();
    if let Some(since) = heating_since {
        heated += Instant::now() - since;
    }
    // ANCHOR_END: control
    let percent = heated.as_millis() * 100 / start.elapsed().as_millis().max(1);
    println!(
        "ch24_heater: done, {readings} readings, heater on {percent} % of the time, \
         {switches} switches"
    );
}
