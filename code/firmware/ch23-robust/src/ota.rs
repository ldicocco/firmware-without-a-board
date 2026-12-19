//! The OTA slots: which one runs, what a boot does about an update on trial,
//! and an update written into the other slot while it downloads.

use core::fmt;

use ch23_robust_logic::{
    AppInfo, AtBoot, Checked, ImageCheck, ImageError, Refusal, Running, SlotState,
    Version,
};
use embassy_net::Stack;
use embassy_net::dns::DnsSocket;
use embassy_net::tcp::client::{TcpClient, TcpClientState};
use embassy_time::Instant;
use embedded_io_async::Read;
use esp_bootloader_esp_idf::ota::OtaImageState;
use esp_bootloader_esp_idf::ota_updater::OtaUpdater;
use esp_bootloader_esp_idf::partitions::{
    self, AppPartitionSubType, AutoFlashRegion, FlashRegion, FlashStorage,
    PARTITION_TABLE_MAX_LEN, PartitionType,
};
use esp_println::println;
use reqwless::client::HttpClient;
use reqwless::request::Method;
use static_cell::StaticCell;

use crate::settings::{PATH, PORT, SERVER};

/// A flash sector: the unit of an erase, and of each write here.
const SECTOR: usize = 4096;

/// What a write to a slot is a multiple of: 16 bytes, the block of an
/// encrypted write (a plain one needs 4).
const WRITE_BLOCK: usize = 16;

// ANCHOR: error
/// Why an update, or a look at the slots, failed.
#[derive(Debug)]
pub enum OtaError {
    Flash(partitions::Error),
    Http(reqwless::Error),
    Status(u16),
    /// The server did not say how long the image is.
    NoLength,
    TooLarge {
        len: usize,
        room: usize,
    },
    Image(ImageError),
    Refused(Refusal),
    /// The slot does not read back as what was written.
    ReadBack(ImageError),
    /// The MMU maps no app partition: not started by the bootloader.
    NotBooted,
    /// The running image's descriptor holds no version.
    NoVersion,
}

impl fmt::Display for OtaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flash(error) => write!(f, "flash: {error}"),
            Self::Http(error) => write!(f, "HTTP: {error:?}"),
            Self::Status(status) => write!(f, "the server answered {status}"),
            Self::NoLength => f.write_str("no Content-Length"),
            Self::TooLarge { len, room } => {
                write!(f, "{len} bytes do not fit in a slot of {room}")
            }
            Self::Image(error) => write!(f, "refused: {error}"),
            Self::Refused(refusal) => write!(f, "{refusal}"),
            Self::ReadBack(error) => write!(f, "the slot reads back wrong: {error}"),
            Self::NotBooted => f.write_str("no app partition is running"),
            Self::NoVersion => f.write_str("the running image has no version"),
        }
    }
}

impl core::error::Error for OtaError {}

impl From<partitions::Error> for OtaError {
    fn from(error: partitions::Error) -> Self {
        Self::Flash(error)
    }
}

impl From<reqwless::Error> for OtaError {
    fn from(error: reqwless::Error) -> Self {
        Self::Http(error)
    }
}

impl From<ImageError> for OtaError {
    fn from(error: ImageError) -> Self {
        Self::Image(error)
    }
}

impl From<Refusal> for OtaError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}
// ANCHOR_END: error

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
}

impl Slots {
    /// Reads the partition table, the OTA data and the images' descriptors.
    pub fn read(flash: &mut FlashStorage<'static>) -> Result<Self, OtaError> {
        let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
        let table = partitions::read_partition_table(flash, &mut buffer)?;
        let booted = table.booted_partition()?.ok_or(OtaError::NotBooted)?;
        let PartitionType::App(running) = booted.partition_type() else {
            return Err(OtaError::NotBooted);
        };
        let info = app_info(&mut booted.as_flash_region(flash)?)?;

        let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
        let mut ota = OtaUpdater::new(flash, &mut buffer)?;
        let selected = ota.selected_partition()?;
        // No state at all is what a fresh flash has.
        let state = ota
            .current_ota_state()
            .map_or(SlotState::Undefined, slot_state);
        let at_boot = AtBoot::decide(selected == running, state);
        let rolled_back = match at_boot {
            AtBoot::RolledBack => {
                let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
                let table = partitions::read_partition_table(flash, &mut buffer)?;
                table
                    .find_partition(PartitionType::App(selected))?
                    .and_then(|entry| {
                        app_info(&mut entry.as_flash_region(flash).ok()?).ok()
                    })
            }
            _ => None,
        };
        Ok(Self {
            running,
            info,
            at_boot,
            rolled_back,
        })
    }

    /// What the update policy needs to know about the running firmware.
    pub fn running(&self) -> Result<Running<'_>, OtaError> {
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

/// The header and descriptor of the image at the start of `slot`.
fn app_info(slot: &mut FlashRegion<'_, '_>) -> Result<AppInfo, OtaError> {
    let mut start = [0; 512];
    slot.read(0, &mut start)?;
    let mut check = ImageCheck::new();
    check.feed(&start)?;
    check
        .info()
        .cloned()
        .ok_or(OtaError::Image(ImageError::NoDescriptor))
}

/// ESP-IDF's state, in the chapter's terms.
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
// ANCHOR_END: slots

// ANCHOR: mark
/// Sets the state of the selected slot, which is the running one during a
/// trial.
pub fn mark(
    flash: &mut FlashStorage<'static>,
    state: OtaImageState,
) -> Result<(), OtaError> {
    let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
    OtaUpdater::new(flash, &mut buffer)?.set_current_ota_state(state)?;
    Ok(())
}
// ANCHOR_END: mark

/// An update written, checked and selected for the next boot.
#[derive(Debug)]
pub struct Installed {
    pub version: Version,
    pub slot: AppPartitionSubType,
    pub len: u32,
    pub millis: u64,
}

// ANCHOR: download
/// Downloads the image on the update server into the other slot, checking it
/// as it arrives, reads the slot back, and selects it for the next boot as
/// `New`. Stops as soon as the image's descriptor says it is not wanted.
pub async fn install(
    stack: Stack<'static>,
    flash: &mut FlashStorage<'static>,
    running: &Running<'_>,
) -> Result<Installed, OtaError> {
    static STATE: StaticCell<TcpClientState<1, 4096, 1024>> = StaticCell::new();
    let tcp = TcpClient::new(stack, STATE.init(TcpClientState::new()));
    let dns = DnsSocket::new(stack);
    let mut client = HttpClient::new(&tcp, &dns);
    let mut url = heapless::String::<80>::new();
    fmt::write(&mut url, format_args!("http://{SERVER}:{PORT}{PATH}"))
        .expect("the URL fits");

    let started = Instant::now();
    let mut head = [0; 1024];
    let mut request = client.request(Method::GET, &url).await?;
    let response = request.send(&mut head).await?;
    if !response.status.is_successful() {
        return Err(OtaError::Status(response.status.0));
    }
    let len = response.content_length.ok_or(OtaError::NoLength)?;
    let mut body = response.body().reader();

    let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
    let mut ota = OtaUpdater::new(flash, &mut buffer)?;
    let (mut slot, which) = ota.next_partition()?;
    let room = slot.partition_size();
    if len > room {
        return Err(OtaError::TooLarge { len, room });
    }
    println!("ota: downloading {len} bytes into {which:?}");

    let mut check = ImageCheck::new();
    let mut version = None;
    let mut page = [0; SECTOR];
    let mut written = 0;
    while written < len {
        // A whole sector, or the image's last bytes.
        let wanted = (len - written).min(SECTOR);
        let mut filled = 0;
        while filled < wanted {
            match body.read(&mut page[filled..wanted]).await? {
                0 => return Err(OtaError::Image(ImageError::Truncated)),
                read => filled += read,
            }
        }
        check.feed(&page[..filled])?;
        if version.is_none()
            && let Some(info) = check.info()
        {
            let offered = running.judge(info)?;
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
        if written % (256 * 1024) == 0 {
            println!("ota: {} KiB written", written / 1024);
        }
    }
    let checked = check.finish()?;
    let version = version.ok_or(OtaError::Image(ImageError::NoDescriptor))?;
    read_back(&mut slot, &checked)?;

    ota.activate_next_partition()?;
    ota.set_current_ota_state(OtaImageState::New)?;
    Ok(Installed {
        version,
        slot: which,
        len: checked.len,
        millis: started.elapsed().as_millis(),
    })
}
// ANCHOR_END: download

// ANCHOR: read_back
/// Checks what the slot holds, not what arrived: a write that did not take
/// shows up here, before the slot is selected.
fn read_back(
    slot: &mut AutoFlashRegion<'_, '_>,
    written: &Checked,
) -> Result<(), OtaError> {
    let mut check = ImageCheck::new();
    let mut page = [0; SECTOR];
    let len = usize::try_from(written.len).unwrap_or(usize::MAX);
    for start in (0..len).step_by(SECTOR) {
        let piece = &mut page[..(len - start).min(SECTOR)];
        slot.read(offset(start), piece)?;
        check.feed(piece).map_err(OtaError::ReadBack)?;
    }
    match check.finish().map_err(OtaError::ReadBack)? {
        found if found.digest == written.digest => Ok(()),
        _ => Err(OtaError::ReadBack(ImageError::Digest)),
    }
}
// ANCHOR_END: read_back

/// A position in a slot, which is at most a few MiB.
fn offset(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}
