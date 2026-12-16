//! Updates over the air (Chapter 23), with the marker that closes the window
//! between the two writes of a slot's activation: what a boot does about an
//! update, the updater that confirms a trial and installs the next image, and
//! the download itself.

use core::fmt;

use ch23_robust::ota::OtaError;
use ch23_robust::updater::SelfTest;
use ch23_robust_logic::{
    AppInfo, Checked, ImageCheck, ImageError, Running, SlotState, Version,
};
use embassy_futures::join::join;
use embassy_futures::yield_now;
use embassy_net::Stack;
use embassy_net::dns::DnsSocket;
use embassy_net::tcp::client::{TcpClient, TcpClientState};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embedded_io_async::Read;
use esp_bootloader_esp_idf::ota::OtaImageState;
use esp_bootloader_esp_idf::ota_updater::OtaUpdater;
use esp_bootloader_esp_idf::partitions::{
    self, AppPartitionSubType, AutoFlashRegion, FlashRegion, PARTITION_TABLE_MAX_LEN,
    PartitionType,
};
use esp_println::println;
use lab_core::{AtBoot, Marker};
use reqwless::client::HttpClient;
use reqwless::request::Method;
use static_cell::StaticCell;

use ch18_wifi::link::LINK;

use crate::flash::{Flash, FlashError, Shared};
use crate::settings::{PATH, PORT, SERVER};
use crate::status;

/// A flash sector: the unit of an erase, and of each write here.
const SECTOR: usize = 4096;

/// What a write to a slot is a multiple of: 16 bytes, the block of an
/// encrypted write (a plain one needs 4).
const WRITE_BLOCK: usize = 16;
/// How long a new image has to reach the network and hear from its sensors
/// before it counts as broken.
const CONFIRM_WITHIN: Duration = Duration::from_secs(20);

// ANCHOR: error
/// Why an update, or a look at the slots, failed: Chapter 23's reasons, or
/// one of the Lab Monitor's own partitions.
#[derive(Debug)]
pub enum UpdateError {
    Ota(OtaError),
    Flash(FlashError),
    /// The slot to select is not the one written.
    SlotMoved,
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ota(error) => write!(f, "{error}"),
            Self::Flash(error) => write!(f, "{error}"),
            Self::SlotMoved => f.write_str("the next slot changed during the update"),
        }
    }
}

impl core::error::Error for UpdateError {}

impl From<OtaError> for UpdateError {
    fn from(error: OtaError) -> Self {
        Self::Ota(error)
    }
}

impl From<FlashError> for UpdateError {
    fn from(error: FlashError) -> Self {
        Self::Flash(error)
    }
}

impl From<partitions::Error> for UpdateError {
    fn from(error: partitions::Error) -> Self {
        Self::Ota(OtaError::Flash(error))
    }
}

impl From<ImageError> for UpdateError {
    fn from(error: ImageError) -> Self {
        Self::Ota(OtaError::Image(error))
    }
}

impl From<reqwless::Error> for UpdateError {
    fn from(error: reqwless::Error) -> Self {
        Self::Ota(OtaError::Http(error))
    }
}
// ANCHOR_END: error

/// The marker's number for an OTA slot: 0 for `ota_0`. The subtype is a
/// `u8` enum without a `From` for its number, so `as` reads it.
fn index(slot: AppPartitionSubType) -> u8 {
    (slot as u8).wrapping_sub(AppPartitionSubType::Ota0 as u8)
}

// ANCHOR: slots
/// The slots as this boot finds them.
#[derive(Debug)]
pub struct Slots {
    /// The slot the bootloader started.
    pub running: AppPartitionSubType,
    /// What runs, as its own image says.
    pub info: AppInfo,
    pub at_boot: AtBoot,
    /// The image that failed its trial, after a rollback.
    pub rolled_back: Option<AppInfo>,
    /// The marker an update left, if any.
    pub marker: Option<Marker>,
}

impl Slots {
    /// Reads the partition table, the OTA data, the marker and the images'
    /// descriptors.
    pub fn read(flash: &mut Flash) -> Result<Self, UpdateError> {
        let marker = flash.marker()?;
        let storage = flash.storage();
        let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
        let table = partitions::read_partition_table(storage, &mut buffer)?;
        let booted = table.booted_partition()?.ok_or(OtaError::NotBooted)?;
        let PartitionType::App(running) = booted.partition_type() else {
            return Err(OtaError::NotBooted.into());
        };
        let info = app_info(&mut booted.as_flash_region(storage)?)?;

        let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
        let mut ota = OtaUpdater::new(storage, &mut buffer)?;
        let selected = ota.selected_partition()?;
        let state = ota
            .current_ota_state()
            .map_or(SlotState::Undefined, slot_state);
        let marked = marker.is_some_and(|marker| marker.slot() == index(selected));
        let at_boot = AtBoot::decide(selected == running, state, marked);
        let rolled_back = match at_boot {
            AtBoot::RolledBack => {
                let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
                let table = partitions::read_partition_table(storage, &mut buffer)?;
                table
                    .find_partition(PartitionType::App(selected))?
                    .and_then(|entry| {
                        app_info(&mut entry.as_flash_region(storage).ok()?).ok()
                    })
            }
            _ => None,
        };
        Ok(Self {
            running,
            info,
            at_boot,
            rolled_back,
            marker,
        })
    }

    /// What the update policy needs to know about the running firmware.
    pub fn running(&self) -> Result<Running<'_>, UpdateError> {
        let version = self.info.version.parse().map_err(|_| OtaError::NoVersion)?;
        let rolled_back = self
            .rolled_back
            .as_ref()
            .and_then(|info| info.version.parse::<Version>().ok());
        Ok(Running {
            project: &self.info.project,
            version,
            chip_id: self.info.chip_id,
            rolled_back,
        })
    }
}
// ANCHOR_END: slots

fn app_info(slot: &mut FlashRegion<'_, '_>) -> Result<AppInfo, UpdateError> {
    let mut start = [0; 512];
    slot.read(0, &mut start)?;
    let mut check = ImageCheck::new();
    check.feed(&start)?;
    Ok(check.info().cloned().ok_or(ImageError::NoDescriptor)?)
}

fn slot_state(state: OtaImageState) -> SlotState {
    match state {
        OtaImageState::New => SlotState::New,
        OtaImageState::PendingVerify => SlotState::PendingVerify,
        OtaImageState::Valid => SlotState::Valid,
        OtaImageState::Invalid => SlotState::Invalid,
        OtaImageState::Aborted => SlotState::Aborted,
        // Undefined, and any state a later esp-bootloader-esp-idf adds.
        _ => SlotState::Undefined,
    }
}

/// Sets the state of the selected slot.
fn mark(flash: &mut Flash, state: OtaImageState) -> Result<(), UpdateError> {
    let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
    OtaUpdater::new(flash.storage(), &mut buffer)?.set_current_ota_state(state)?;
    Ok(())
}

// ANCHOR: settle
/// What the boot does about the slots before anything else runs. A trial is
/// claimed, and its self-test run; an image that did not confirm, or an
/// update that never started, ends the boot with a restart.
pub fn settle(flash: &mut Flash, slots: &Slots, self_test: SelfTest) {
    let result = match slots.at_boot {
        AtBoot::Trial => claim(flash, slots, self_test),
        AtBoot::RollBack => {
            let _ = clear(flash, slots);
            restart_after(mark(flash, OtaImageState::Invalid))
        }
        AtBoot::NeverStarted => {
            let selected = mark(flash, OtaImageState::New);
            restart_after(selected.and_then(|()| clear(flash, slots)))
        }
        AtBoot::RolledBack | AtBoot::Settled => clear(flash, slots),
    };
    if let Err(error) = result {
        println!("ota: {error}");
    }
}

/// Claims a new image: on trial from now on, whatever happens, and the
/// marker no longer needed. Then its self-test.
fn claim(
    flash: &mut Flash,
    slots: &Slots,
    self_test: SelfTest,
) -> Result<(), UpdateError> {
    mark(flash, OtaImageState::PendingVerify)?;
    clear(flash, slots)?;
    status::set_on_trial(true);
    if let Err(failed) = self_test() {
        println!("ota: self-test failed: {failed}; rolling back");
        restart_after(mark(flash, OtaImageState::Invalid));
    }
    Ok(())
}

/// Erases the marker, if there is one.
fn clear(flash: &mut Flash, slots: &Slots) -> Result<(), UpdateError> {
    if slots.marker.is_some() {
        flash.clear_marker()?;
    }
    Ok(())
}

/// Restarts once `result` is in: the bootloader then reads the new state.
fn restart_after(result: Result<(), UpdateError>) -> ! {
    if let Err(error) = result {
        println!("ota: {error}");
    }
    esp_hal::system::software_reset()
}
// ANCHOR_END: settle

/// Raised by the lab task once the sensors have been started.
pub static SENSED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

// ANCHOR: updater
/// Confirms an image on trial once it is online and its sensors have been
/// started, rolls it back if it cannot within 20 s, then installs a newer
/// image from the update server, if there is one, and restarts into it.
#[embassy_executor::task]
pub async fn updater(flash: &'static Shared, stack: Stack<'static>, slots: Slots) {
    let mut link = LINK.receiver().expect("a free receiver");
    let ready = join(link.get_and(|state| state.is_online()), SENSED.wait());
    let ready = with_timeout(CONFIRM_WITHIN, ready).await;
    match (slots.at_boot, ready) {
        (AtBoot::Trial, Ok(_)) => {
            match mark(&mut *flash.lock().await, OtaImageState::Valid) {
                Ok(()) => {
                    status::set_on_trial(false);
                    println!(
                        "ota: online, sensors started: {} confirmed",
                        slots.info.version
                    );
                }
                Err(error) => println!("ota: {error}"),
            }
        }
        (AtBoot::Trial, Err(_)) => {
            println!(
                "ota: not ready within {} s; rolling back",
                CONFIRM_WITHIN.as_secs()
            );
            restart_after(mark(&mut *flash.lock().await, OtaImageState::Invalid));
        }
        _ => {}
    }
    // Online, even if the sensors were not started (safe mode).
    link.get_and(|state| state.is_online()).await;
    let running = match slots.running() {
        Ok(running) => running,
        Err(error) => {
            println!("ota: {error}");
            return;
        }
    };
    let installed = install(stack, &mut *flash.lock().await, &running).await;
    match installed {
        Ok(slot) => {
            println!("ota: {slot:?} selected; restarting");
            Timer::after(Duration::from_millis(100)).await;
            esp_hal::system::software_reset();
        }
        Err(error) => println!("ota: no update: {error}"),
    }
}
// ANCHOR_END: updater

// ANCHOR: download
/// Downloads the image on the update server into the other slot, checking it
/// as it arrives, and reads the slot back. Then the marker, and only then the
/// activation: two writes to the OTA data, which a power cut may separate.
async fn install(
    stack: Stack<'static>,
    flash: &mut Flash,
    running: &Running<'_>,
) -> Result<AppPartitionSubType, UpdateError> {
    static STATE: StaticCell<TcpClientState<1, 4096, 1024>> = StaticCell::new();
    let tcp = TcpClient::new(stack, STATE.init(TcpClientState::new()));
    let dns = DnsSocket::new(stack);
    let mut client = HttpClient::new(&tcp, &dns);
    let mut url = heapless::String::<80>::new();
    fmt::write(&mut url, format_args!("http://{SERVER}:{PORT}{PATH}"))
        .map_err(|_| OtaError::NoLength)?;

    let started = Instant::now();
    let mut head = [0; 1024];
    let mut request = client.request(Method::GET, &url).await?;
    let response = request.send(&mut head).await?;
    if !response.status.is_successful() {
        return Err(OtaError::Status(response.status.0).into());
    }
    let len = response.content_length.ok_or(OtaError::NoLength)?;
    let mut body = response.body().reader();

    let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
    let mut ota = OtaUpdater::new(flash.storage(), &mut buffer)?;
    let (mut slot, which) = ota.next_partition()?;
    let room = slot.partition_size();
    if len > room {
        return Err(OtaError::TooLarge { len, room }.into());
    }
    println!("ota: downloading {len} bytes into {which:?}");

    let mut check = ImageCheck::new();
    let mut version = None;
    let mut page = [0; SECTOR];
    let mut written = 0;
    while written < len {
        let wanted = (len - written).min(SECTOR);
        let mut filled = 0;
        while filled < wanted {
            match body.read(&mut page[filled..wanted]).await? {
                0 => return Err(ImageError::Truncated.into()),
                read => filled += read,
            }
        }
        check.feed(&page[..filled])?;
        if version.is_none()
            && let Some(info) = check.info()
        {
            let offered = running.judge(info).map_err(OtaError::Refused)?;
            println!("ota: {} {offered} is newer: taking it", info.project);
            version = Some(offered);
        }
        // Programming only clears bits: the sector is erased first. The last
        // piece is padded with erased bytes to a whole block.
        let padded = filled.next_multiple_of(WRITE_BLOCK);
        page[filled..padded].fill(0xff);
        let at = offset(written);
        slot.erase(at, at + offset(SECTOR))?;
        slot.write(at, &page[..padded])?;
        written += filled;
    }
    let checked = check.finish()?;
    let version = version.ok_or(ImageError::NoDescriptor)?;
    read_back(&mut slot, &checked).await?;
    println!(
        "ota: {version} written to {which:?}, {} bytes in {} ms, read back",
        checked.len,
        started.elapsed().as_millis()
    );
    activate(flash, which)?;
    Ok(which)
}
// ANCHOR_END: download

// ANCHOR: activate
/// Selects `slot` for the next boot, the marker first: from the moment the
/// OTA data names the slot, the marker says it is new, whatever state its
/// entry still holds.
fn activate(flash: &mut Flash, slot: AppPartitionSubType) -> Result<(), UpdateError> {
    flash.set_marker(Marker::new(index(slot)))?;
    let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
    let mut ota = OtaUpdater::new(flash.storage(), &mut buffer)?;
    let (_, next) = ota.next_partition()?;
    if next != slot {
        return Err(UpdateError::SlotMoved);
    }
    ota.activate_next_partition()?;
    ota.set_current_ota_state(OtaImageState::New)?;
    Ok(())
}
// ANCHOR_END: activate

/// Checks what the slot holds, not what arrived. Hashing a whole slot takes
/// the core for longer than the display may go without a heartbeat, so the
/// check lets the other tasks run after each sector.
async fn read_back(
    slot: &mut AutoFlashRegion<'_, '_>,
    written: &Checked,
) -> Result<(), UpdateError> {
    let mut check = ImageCheck::new();
    let mut page = [0; SECTOR];
    let len = usize::try_from(written.len).unwrap_or(usize::MAX);
    for start in (0..len).step_by(SECTOR) {
        let piece = &mut page[..(len - start).min(SECTOR)];
        slot.read(offset(start), piece)?;
        check.feed(piece).map_err(OtaError::ReadBack)?;
        yield_now().await;
    }
    match check.finish().map_err(OtaError::ReadBack)? {
        found if found.digest == written.digest => Ok(()),
        _ => Err(OtaError::ReadBack(ImageError::Digest).into()),
    }
}

/// A position in a slot, which is at most a few MiB.
fn offset(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}
