//! A firmware program as the chip boots it: the merged flash image `tools/fw.py image`
//! writes, and the ELF beside it for symbols.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use crate::{Chip, SimError, paths};

/// Builds run one at a time: tests run in parallel, and two builds of one program would
/// write the same image.
static BUILDS: Mutex<()> = Mutex::new(());

/// One program of the firmware workspace, built for one chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Firmware {
    pub chip: Chip,
    /// The program's name, its `[[bin]]`.
    pub name: String,
    /// The merged flash image: bootloader, partition table and application.
    pub image: PathBuf,
    /// The application's ELF, whose symbols name the code in esp32sim's reports.
    pub elf: PathBuf,
}

impl Firmware {
    /// Builds `bin` of the crate `package` for `chip` and writes its image, through
    /// `tools/fw.py` (so the toolchain rules live in one place). Cargo builds again
    /// only what changed. The S3's build needs the Xtensa GCC on `PATH` (`.
    /// ~/export-esp-1.98.sh`).
    pub fn build(chip: Chip, package: &str, bin: &str) -> Result<Self, SimError> {
        let fw = paths::repo_root().join("tools").join("fw.py");
        let mut command = Command::new("python3");
        command
            .arg(&fw)
            .args([chip.name(), "image", "-p", package, "--bin", bin]);
        let shown = format!("tools/fw.py {chip} image -p {package} --bin {bin}");
        let output = {
            let _one_at_a_time = BUILDS.lock().unwrap_or_else(PoisonError::into_inner);
            command.output().map_err(SimError::io(&fw))?
        };
        if !output.status.success() {
            let text = String::from_utf8_lossy(&output.stderr);
            return Err(SimError::Build {
                command: shown,
                output: crate::error::tail(&text),
            });
        }
        Self::built(chip, bin)
    }

    /// `bin` for `chip` as `tools/fw.py image` last wrote it, without building.
    pub fn built(chip: Chip, bin: &str) -> Result<Self, SimError> {
        let target = paths::target_dir(chip);
        let firmware = Firmware {
            chip,
            name: bin.to_owned(),
            image: target.join("images").join(format!("{bin}-{chip}.bin")),
            elf: target.join(chip.target()).join("release").join(bin),
        };
        if let Some(missing) = [&firmware.image, &firmware.elf]
            .into_iter()
            .find(|p| !p.exists())
        {
            return Err(SimError::Setup(format!(
                "{} is missing: run `tools/fw.py {chip} image -p <crate> --bin {bin}`",
                missing.display()
            )));
        }
        Ok(firmware)
    }
}
