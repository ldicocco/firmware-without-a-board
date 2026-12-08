// harness: emulate chips=s3 exit-on="t7: sd done" max-seconds=10 sd-card
//! Trial T7, SD part: esp-hal's SDMMC host with the `sdio` crate's block
//! device, against esp32sim's card on the S3.

#![no_std]
#![no_main]

use core::cell::RefCell;

use aligned::{A4, Aligned};
use block_device_driver::BlockDevice as _;
use embassy_executor::Spawner;
use embassy_futures::block_on;
use embassy_time::{Delay, Instant};
use esp_backtrace as _;
use esp_hal::sdmmc::{Config, SdHostController, SlotConfig};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use sdio::BlockDevice;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t7: SD card on the {}", esp_hal::chip!());

    let host = SdHostController::new(peripherals.SDHOST, Config::default()).unwrap();
    let slot = host
        .slot::<0>(SlotConfig::default())
        .unwrap()
        .with_clk(peripherals.GPIO14)
        .with_cmd(peripherals.GPIO15)
        .with_data0(peripherals.GPIO2)
        .with_data1(peripherals.GPIO4)
        .with_data2(peripherals.GPIO12)
        .with_data3(peripherals.GPIO13)
        .into_async();
    let t0 = Instant::now();
    let mut card: BlockDevice<sdio::sd::Card, _, _, 512> =
        match BlockDevice::new_sd_card(slot, 20_000_000, Delay).await {
            Ok(card) => card,
            Err(error) => {
                println!("t7: no card: {error:?}");
                return;
            }
        };
    println!(
        "t7: card ready after {} us, {} bytes",
        t0.elapsed().as_micros(),
        card.size().await.unwrap()
    );

    let mut block = [Aligned::<A4, [u8; 512]>([0; 512])];
    card.read(0, &mut block).await.unwrap();
    println!("t7: block 0 starts {:02x?}", &block[0][..8]);
    let text = b"time_ms,celsius\n1000,21.5\n";
    block[0][..text.len()].copy_from_slice(text);
    card.write(10, &block).await.unwrap();
    let mut back = [Aligned::<A4, [u8; 512]>([0; 512])];
    card.read(10, &mut back).await.unwrap();
    println!(
        "t7: block 10 reads back {}",
        back[0][..text.len()] == text[..]
    );

    let volumes = embedded_sdmmc::VolumeManager::new(Card(RefCell::new(card)), Clock);
    match volumes.open_volume(embedded_sdmmc::VolumeIdx(0)) {
        Ok(volume) => {
            let root = volume.open_root_dir().unwrap();
            let file = root
                .open_file_in_dir(
                    "LOG.CSV",
                    embedded_sdmmc::Mode::ReadWriteCreateOrAppend,
                )
                .unwrap();
            file.write(b"time_ms,celsius\n1000,21.5\n2000,21.6\n")
                .unwrap();
            file.flush().unwrap();
            println!("t7: wrote LOG.CSV, {} bytes", file.length());
        }
        Err(error) => println!("t7: no FAT volume: {error:?}"),
    }
    println!("t7: sd done");
}

/// embedded-sdmmc's blocking `BlockDevice` over the `sdio` crate's async card,
/// one block at a time.
struct Card<D>(RefCell<D>);

impl<D> embedded_sdmmc::BlockDevice for Card<D>
where
    D: block_device_driver::BlockDevice<512, Align = A4, Error = sdio::MmcError>,
{
    type Error = sdio::MmcError;

    fn read(
        &self,
        blocks: &mut [embedded_sdmmc::Block],
        start: embedded_sdmmc::BlockIdx,
    ) -> Result<(), Self::Error> {
        let mut card = self.0.borrow_mut();
        for (address, block) in (start.0..).zip(blocks) {
            let mut buf = [Aligned::<A4, [u8; 512]>([0; 512])];
            block_on(card.read(address, &mut buf))?;
            block.contents = *buf[0];
        }
        Ok(())
    }

    fn write(
        &self,
        blocks: &[embedded_sdmmc::Block],
        start: embedded_sdmmc::BlockIdx,
    ) -> Result<(), Self::Error> {
        let mut card = self.0.borrow_mut();
        for (address, block) in (start.0..).zip(blocks) {
            block_on(card.write(address, &[Aligned(block.contents)]))?;
        }
        Ok(())
    }

    fn num_blocks(&self) -> Result<embedded_sdmmc::BlockCount, Self::Error> {
        let bytes = block_on(self.0.borrow_mut().size())?;
        Ok(embedded_sdmmc::BlockCount(
            u32::try_from(bytes / 512).unwrap_or(u32::MAX),
        ))
    }
}

struct Clock;

impl embedded_sdmmc::TimeSource for Clock {
    fn get_timestamp(&self) -> embedded_sdmmc::Timestamp {
        embedded_sdmmc::Timestamp::from_calendar(2026, 12, 8, 12, 0, 0).unwrap()
    }
}
