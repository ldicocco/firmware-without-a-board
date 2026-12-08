//! Why the chip started, in the log's terms. esp-hal names the reasons as each
//! chip's reference manual does, and the two chips name them differently: a
//! software reset is `CoreSw` on the S3 and `CpuSw` on the S31.

use ch21_storage_logic::ResetKind;
use esp_hal::rtc_cntl::SocResetReason;

// ANCHOR: reset_kind
/// The reason the chip gives for its last reset.
#[must_use]
pub fn last() -> ResetKind {
    esp_hal::system::reset_reason().map_or(ResetKind::Other, kind)
}

fn kind(reason: SocResetReason) -> ResetKind {
    use SocResetReason::*;
    match reason {
        ChipPowerOn => ResetKind::PowerOn,
        CoreSw | CpuSw => ResetKind::Software,
        SysBrownOut => ResetKind::BrownOut,
        #[cfg(feature = "s3")]
        CoreMwdt0 | CoreMwdt1 | CoreRtcWdt | CpuMwdt0 | CpuMwdt1 | CpuRtcWdt
        | SysRtcWdt | SysSuperWdt => ResetKind::Watchdog,
        #[cfg(feature = "s31")]
        CoreMwdt0 | CoreMwdt1 | CoreRwdt | CpuMwdt | CpuRwdt | SysRwdt
        | SysSuperWdt => ResetKind::Watchdog,
        _ => ResetKind::Other,
    }
}
// ANCHOR_END: reset_kind
