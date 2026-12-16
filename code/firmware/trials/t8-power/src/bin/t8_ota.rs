// harness: emulate exit-on="t8 ota: done" max-seconds=40
//! Trial T8, OTA slots through ESP-IDF's bootloader as espflash bundles it:
//! which slot a fresh image boots, the OTA data esp-bootloader-esp-idf reads
//! and writes, a copy of the running image into the other slot (a download's
//! stand-in), the switch, whether the bootloader moves a `New` image to
//! `PendingVerify` (rollback built in) or leaves it, and whether it skips a
//! slot the application marked `Invalid`.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::Instant;
use esp_backtrace as _;
use esp_bootloader_esp_idf::ota::OtaImageState;
use esp_bootloader_esp_idf::ota_updater::OtaUpdater;
use esp_bootloader_esp_idf::partitions::{
    self, FlashStorage, PARTITION_TABLE_MAX_LEN, PartitionType,
};
use esp_hal::flash::{Config, Flash};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use t8_power::Phase;

esp_bootloader_esp_idf::esp_app_desc!();

/// The length of the ESP image at the start of `slot`: header, segments,
/// padding and checksum, and the SHA-256 if the header says one follows.
fn image_len(read: &mut impl FnMut(u32, &mut [u8])) -> u32 {
    let mut header = [0; 24];
    read(0, &mut header);
    assert_eq!(header[0], 0xE9, "no image");
    let mut pos = 24;
    for _ in 0..header[1] {
        let mut segment = [0; 8];
        read(pos, &mut segment);
        pos += 8 + u32::from_le_bytes([segment[4], segment[5], segment[6], segment[7]]);
    }
    pos += 16 - pos % 16;
    if header[23] == 1 {
        pos += 32;
    }
    pos
}

fn show(flash: &mut FlashStorage<'static>) {
    let mut table = [0; PARTITION_TABLE_MAX_LEN];
    let table = partitions::read_partition_table(flash, &mut table).unwrap();
    let booted = table.booted_partition().unwrap();
    match booted {
        Some(entry) => println!(
            "t8 ota: booted {} at {:#x}",
            entry.label_as_str(),
            entry.offset()
        ),
        None => println!("t8 ota: booted partition unknown"),
    }
    let otadata = table
        .find_partition(PartitionType::Data(partitions::DataPartitionSubType::Ota))
        .unwrap()
        .unwrap();
    for slot in [0, 0x1000] {
        let mut entry = [0; 32];
        otadata
            .as_flash_region(flash)
            .unwrap()
            .read(slot, &mut entry)
            .unwrap();
        let seq = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
        let state = u32::from_le_bytes([entry[24], entry[25], entry[26], entry[27]]);
        println!("t8 ota: otadata at +{slot:#x}: seq {seq:#x}, state {state:#x}");
    }
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    let mut phase =
        Phase::new(Flash::new(peripherals.FLASH, Config::default()).unwrap());
    let now = phase.get();
    println!(
        "t8 ota: phase {now:#x} on the {}, reset {:?}, version {}",
        esp_hal::chip!(),
        esp_hal::system::reset_reason(),
        ESP_APP_DESC.version()
    );
    show(phase.flash());
    {
        let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
        let mut ota = OtaUpdater::new(phase.flash(), &mut buffer).unwrap();
        println!(
            "t8 ota: selected {:?}, state {:?}",
            ota.selected_partition(),
            ota.current_ota_state()
        );
    }

    match now {
        // Copy this image to the other slot, select it, mark it New, reset.
        u32::MAX => {
            let start = Instant::now();
            let mut table = [0; PARTITION_TABLE_MAX_LEN];
            let (from, len) = {
                let flash = phase.flash();
                let table =
                    partitions::read_partition_table(flash, &mut table).unwrap();
                let booted = table.booted_partition().unwrap().unwrap();
                let mut region = booted.as_flash_region(flash).unwrap();
                let len = image_len(&mut |at, bytes| region.read(at, bytes).unwrap());
                (booted, len)
            };
            println!("t8 ota: image of {len} bytes at {:#x}", from.offset());
            let slot = {
                let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
                let mut ota = OtaUpdater::new(phase.flash(), &mut buffer).unwrap();
                let (next, slot) = ota.next_partition().unwrap();
                println!("t8 ota: writing {slot:?}, {} bytes", next.partition_size());
                slot
            };
            let to = {
                let flash = phase.flash();
                let mut table = [0; PARTITION_TABLE_MAX_LEN];
                let table =
                    partitions::read_partition_table(flash, &mut table).unwrap();
                table
                    .find_partition(PartitionType::App(slot))
                    .unwrap()
                    .unwrap()
            };
            // Programming only clears bits: each sector is erased, then written.
            // An image's length is a multiple of 16, so of the 4 a write needs.
            let mut chunk = [0; 4096];
            let flash = phase.flash();
            let mut at = 0;
            while at < len {
                let n = (len - at).min(4096) as usize;
                from.as_flash_region(flash)
                    .unwrap()
                    .read(at, &mut chunk[..n])
                    .unwrap();
                let mut target = to.as_flash_region(flash).unwrap();
                target.erase(at, at + 4096).unwrap();
                target.write(at, &chunk[..n]).unwrap();
                at += n as u32;
            }
            {
                let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
                let mut ota = OtaUpdater::new(phase.flash(), &mut buffer).unwrap();
                ota.activate_next_partition().unwrap();
                ota.set_current_ota_state(OtaImageState::New).unwrap();
            }
            println!(
                "t8 ota: copied and activated in {} ms",
                start.elapsed().as_millis()
            );
            let flash = phase.flash();
            let mut table = [0; PARTITION_TABLE_MAX_LEN];
            let table = partitions::read_partition_table(flash, &mut table).unwrap();
            for entry in table
                .iter()
                .filter(|e| matches!(e.partition_type(), PartitionType::App(_)))
            {
                println!(
                    "t8 ota: sha256 of {}: {:?}",
                    entry.label_as_str(),
                    entry.sha256(flash).map(|d| d[0])
                );
            }
            show(phase.flash());
            phase.set(1);
            esp_hal::system::software_reset();
        }
        // The new image's first boot: leave it unconfirmed and reset.
        1 => {
            phase.set(2);
            esp_hal::system::software_reset();
        }
        // Its second boot: still here? Then mark it Invalid and reset.
        2 => {
            phase.set(3);
            let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
            let mut ota = OtaUpdater::new(phase.flash(), &mut buffer).unwrap();
            ota.set_current_ota_state(OtaImageState::Invalid).unwrap();
            println!("t8 ota: marked Invalid");
            esp_hal::system::software_reset();
        }
        _ => println!("t8 ota: done"),
    }
}
