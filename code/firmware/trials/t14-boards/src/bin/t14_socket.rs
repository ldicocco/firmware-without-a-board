// harness: build-only
//! Trial T14, the firmware's side of a board in another process (`--board
//! socket:`): reads GPIO 6, which the peer drives low; switches GPIO 5 (a
//! heater) on and off, which the peer watches; times five periods of the
//! pulses the peer sends on GPIO 18 (a TMP05); and last, starts UART1 on GPIO
//! 17 and 18, to see whether esp-hal's driver comes out of `Uart::new`.
//! code/host's `lab-heater` is the peer. On the S31, esp32sim's bus does not
//! carry GPIO outputs or UARTs to a board yet, which the trial checks through
//! the library.

#![no_std]
#![no_main]

#[cfg(not(any(feature = "s3", feature = "s31")))]
compile_error!("choose a chip: the feature `s3` or `s31`");
#[cfg(all(feature = "s3", feature = "s31"))]
compile_error!("choose one chip only");

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use esp_hal::uart::{Config, Uart};
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t14_socket: on the {}", esp_hal::chip!());

    let mut heater =
        Output::new(peripherals.GPIO5, Level::Low, OutputConfig::default());
    let cutout = Input::new(
        peripherals.GPIO6,
        InputConfig::default().with_pull(Pull::Up),
    );
    let mut probe = Input::new(peripherals.GPIO18, InputConfig::default());

    Timer::after_millis(20).await;
    println!("gpio6 (driven by the peer): {:?}", cutout.level());
    heater.set_high();
    Timer::after_millis(10).await;
    heater.set_low();
    println!("gpio5: pulsed high for 10 ms");

    let start = Instant::now();
    let timeout = Duration::from_millis(500);
    if with_timeout(timeout, probe.wait_for_rising_edge())
        .await
        .is_err()
    {
        println!("gpio18: no edge within 500 ms");
    } else {
        let mut rose = Instant::now();
        println!(
            "gpio18: first rising edge at {} us",
            (rose - start).as_micros()
        );
        for _ in 0..5 {
            probe.wait_for_falling_edge().await;
            let fell = Instant::now();
            probe.wait_for_rising_edge().await;
            let next = Instant::now();
            println!(
                "gpio18: high {} us, low {} us",
                (fell - rose).as_micros(),
                (next - fell).as_micros()
            );
            rose = next;
        }
    }

    println!("uart1: starting");
    let uart = Uart::new(peripherals.UART1, Config::default().with_baudrate(115_200));
    println!("uart1: started: {}", uart.is_ok());
    println!("t14_socket: done");
}
