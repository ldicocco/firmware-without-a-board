//! A firmware program as the chip boots it: the merged flash image `tools/fw.py image`
//! writes, and the ELF beside it for symbols; or one of esp32sim's own demo programs,
//! whose images its repository ships without an ELF.

use std::fs;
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
    /// The application's ELF, whose symbols name the code in esp32sim's reports, if
    /// there is one.
    pub elf: Option<PathBuf>,
}

impl Firmware {
    /// Builds `bin` of the crate `package` for `chip` and writes its image, through
    /// `tools/fw.py` (so the toolchain rules live in one place). Cargo builds again
    /// only what changed. The S3's build needs the Xtensa GCC on `PATH`
    /// (`. ~/export-esp-1.100.sh`, or `. ~/export-esp.sh` if espup wrote its default
    /// file; Appendix A).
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
        let image = target.join("images").join(format!("{bin}-{chip}.bin"));
        let elf = target.join(chip.target()).join("release").join(bin);
        if let Some(missing) = [&image, &elf].into_iter().find(|p| !p.exists()) {
            return Err(SimError::Setup(format!(
                "{} is missing: run `tools/fw.py {chip} image -p <crate> --bin {bin}`",
                missing.display()
            )));
        }
        Ok(Firmware {
            chip,
            name: bin.to_owned(),
            image,
            elf: Some(elf),
        })
    }

    // ANCHOR: demo
    /// One of the demo programs esp32sim's repository ships for its browser page, such
    /// as `s31-mosaico-demo`: its bootloader, partition table and application, from
    /// `web/wasm/fw/public` in the checkout Cargo made of the revision the book pins,
    /// merged into one image as `tools/fw.py image` merges the book's own.
    pub fn esp32sim_demo(chip: Chip, name: &str) -> Result<Self, SimError> {
        let public = paths::esp32sim_dir()?
            .join("web")
            .join("wasm")
            .join("fw")
            .join("public");
        let parts = [
            (chip.bootloader_offset(), format!("{name}-bootloader.bin")),
            (PARTITION_TABLE, format!("{name}-ptable.bin")),
            (APPLICATION, format!("{name}.bin")),
        ];
        let mut image = Vec::new();
        for (offset, file) in parts {
            let path = public.join(file);
            if image.len() > offset {
                return Err(SimError::Setup(format!(
                    "{}: the part before it runs past {offset:#x}",
                    path.display()
                )));
            }
            let bytes = fs::read(&path).map_err(SimError::io(&path))?;
            // Erased flash between the parts, as on a chip.
            image.resize(offset, 0xff);
            image.extend_from_slice(&bytes);
        }
        let images = paths::target_dir(chip).join("images");
        fs::create_dir_all(&images).map_err(SimError::io(&images))?;
        let path = images.join(format!("{name}.bin"));
        fs::write(&path, image).map_err(SimError::io(&path))?;
        Ok(Firmware {
            chip,
            name: name.to_owned(),
            image: path,
            elf: None,
        })
    }
    // ANCHOR_END: demo
}

/// Where ESP-IDF's partition table and its first application go, on both chips.
const PARTITION_TABLE: usize = 0x8000;
const APPLICATION: usize = 0x1_0000;
