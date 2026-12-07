//! Where the repository keeps the firmware, the tools and the mask ROMs, found as
//! `tools/fw.py` finds them.

use std::env;
use std::path::{Path, PathBuf};

use crate::{Chip, SimError};

/// The repository's root: three folders above this crate (`code/host/sim-harness`).
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// The firmware workspace, `code/firmware`.
pub fn firmware_dir() -> PathBuf {
    repo_root().join("code").join("firmware")
}

/// The firmware's target directory for `chip`: one per toolchain, as `tools/fw.py`
/// keeps them.
pub fn target_dir(chip: Chip) -> PathBuf {
    firmware_dir().join("target").join(chip.toolchain())
}

/// The folder of mask ROMs: `.tools/roms` in the repository, else `ESP32SIM_ROM_DIR`.
pub fn rom_dir() -> Result<PathBuf, SimError> {
    let local = repo_root().join(".tools").join("roms");
    if local.is_dir() {
        return Ok(local);
    }
    env::var_os("ESP32SIM_ROM_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .ok_or(SimError::NoRoms { looked_in: local })
}

/// The mask ROM of `chip`.
pub fn rom(chip: Chip) -> Result<PathBuf, SimError> {
    Ok(rom_dir()?.join(chip.rom_file()))
}
