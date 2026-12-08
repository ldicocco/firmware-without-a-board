// harness: emulate chips=s3 exit-on="sd: done" max-seconds=15 sd-card
//! Readings to a CSV file on an SD card, on the S3: esp-hal's SDMMC host on
//! four data lines, the `sdio` crate's card, and embedded-sdmmc's FAT. The
//! card is an image file on your computer (`--sd-rw`), which `lab-card`
//! formats before the run and reads after it.

#![no_std]
#![no_main]

use ch21_storage::sd::{Card, FixedClock};
use ch21_storage_logic::csv;
use embassy_executor::Spawner;
use embassy_time::{Delay, Instant, Timer};
use embedded_sdmmc::{Mode, VolumeIdx, VolumeManager};
use esp_backtrace as _;
use esp_hal::sdmmc::{Config, SdHostController, SlotConfig};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use sdio::BlockDevice;
use sdio::sd::Card as SdCard;

esp_bootloader_esp_idf::esp_app_desc!();

/// The card's clock, at most: 20 MHz, the default speed of SD's bus.
const CARD_HZ: u32 = 20_000_000;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    // ANCHOR: slot
    let Ok(host) = SdHostController::new(peripherals.SDHOST, Config::default()) else {
        println!("sd: the SDMMC host did not start");
        return;
    };
    let Ok(slot) = host.slot::<0>(SlotConfig::default()) else {
        println!("sd: slot 0 is taken");
        return;
    };
    let slot = slot
        .with_clk(peripherals.GPIO14)
        .with_cmd(peripherals.GPIO15)
        .with_data0(peripherals.GPIO2)
        .with_data1(peripherals.GPIO4)
        .with_data2(peripherals.GPIO12)
        .with_data3(peripherals.GPIO13)
        .into_async();
    // ANCHOR_END: slot

    // ANCHOR: card
    let start = Instant::now();
    let card: BlockDevice<SdCard, _, _, 512> =
        match BlockDevice::new_sd_card(slot, CARD_HZ, Delay).await {
            Ok(card) => card,
            Err(error) => {
                println!("sd: no card: {error:?}");
                return;
            }
        };
    println!("sd: card ready in {} us", start.elapsed().as_micros());
    // ANCHOR_END: card

    // ANCHOR: fat
    let volumes = VolumeManager::new(Card::new(card), FixedClock);
    let volume = match volumes.open_volume(VolumeIdx(0)) {
        Ok(volume) => volume,
        Err(error) => {
            println!("sd: no FAT volume: {error:?}");
            return;
        }
    };
    let Ok(root) = volume.open_root_dir() else {
        println!("sd: no root directory");
        return;
    };
    let file =
        match root.open_file_in_dir("READINGS.CSV", Mode::ReadWriteCreateOrAppend) {
            Ok(file) => file,
            Err(error) => {
                println!("sd: cannot open READINGS.CSV: {error:?}");
                return;
            }
        };
    if file.length() == 0 && file.write(csv::HEADER.as_bytes()).is_err() {
        println!("sd: cannot write the header");
        return;
    }
    // ANCHOR_END: fat

    // ANCHOR: write
    // Ten readings a second apart, from a sensor this program pretends to
    // have: 21.50 C rising by 0.05 C, humidity falling by 0.20 %.
    for n in 0..10u16 {
        Timer::after_secs(1).await;
        let uptime = u32::try_from(Instant::now().as_millis()).unwrap_or(u32::MAX);
        let line = csv::line(uptime, 2150 + 5 * n.cast_signed(), 4520 - 20 * n);
        if let Err(error) = file.write(line.as_bytes()) {
            println!("sd: write failed: {error:?}");
            return;
        }
    }
    // ANCHOR_END: write
    // ANCHOR: close
    match file.flush() {
        Ok(()) => println!("sd: READINGS.CSV holds {} bytes", file.length()),
        Err(error) => println!("sd: flush failed: {error:?}"),
    }
    // ANCHOR_END: close
    println!("sd: done");
}
