//! Where the repository keeps the firmware, the tools and the mask ROMs, found as
//! `tools/fw.py` finds them.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// The root of the esp32sim checkout Cargo made for the host workspace, at the
/// revision `code/host/Cargo.toml` pins: found through `cargo metadata`, as the folder
/// above `esp-soc`'s manifest.
pub fn esp32sim_dir() -> Result<PathBuf, SimError> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let manifest = repo_root().join("code").join("host").join("Cargo.toml");
    let output = Command::new(&cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--offline",
            "--manifest-path",
        ])
        .arg(&manifest)
        .output()
        .map_err(SimError::io(&manifest))?;
    let metadata = String::from_utf8_lossy(&output.stdout);
    // Each package's `"manifest_path":"…"`; esp-soc's ends in `esp-soc/Cargo.toml`.
    metadata
        .split("\"manifest_path\":\"")
        .filter_map(|rest| rest.split('"').next())
        .map(Path::new)
        .find(|path| path.ends_with("esp-soc/Cargo.toml"))
        .and_then(|path| path.ancestors().nth(2))
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            SimError::Setup(format!(
                "`cargo metadata` on {} names no esp-soc: is esp32sim fetched?",
                manifest.display()
            ))
        })
}
