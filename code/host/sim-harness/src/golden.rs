//! Golden files: the console lines a run must print, in order.
//!
//! A golden file lists lines one per line. A run matches it when every line appears in
//! the program's console in that order; other lines may come between them, so a golden
//! can be trimmed by hand to what matters. `SIM_BLESS=1` rewrites the files from the
//! runs instead, and the change shows up as a diff in review. The rules are those of
//! `tools/run_examples.py`, which keeps the firmware's goldens in
//! `code/firmware/<crate>/golden/<bin>-<chip>.txt`; [`firmware_file`] finds them.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::tail;
use crate::{Chip, SimError, paths};

/// The variable that makes [`check`] write the golden files instead of comparing.
pub const BLESS_VAR: &str = "SIM_BLESS";

/// Prefixes of the lines that are not the program's: the mask ROM's and the
/// bootloader's (ESP-IDF's `I (…)` log lines among them), and esp32sim's own.
const NOT_PROGRAM: [&str; 16] = [
    "[emu]",
    "[irq]",
    "[script]",
    "ESP-ROM",
    "Build:",
    "rst:",
    "boot:",
    "SPIWP",
    "mode:",
    "SPI mode:",
    "load:",
    "entry ",
    "configsip",
    "configspi:",
    "esp32s3: ",
    "esp32s31: ",
];

/// Whether `line` is an ESP-IDF log line: a level letter, then the time in parentheses.
fn is_idf_log(line: &str) -> bool {
    let Some(rest) = ["I (", "W (", "E ("]
        .iter()
        .find_map(|p| line.strip_prefix(p))
    else {
        return false;
    };
    rest.split_once(')')
        .is_some_and(|(ms, _)| !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit()))
}

/// The program's own lines in `console`: not empty, and not the ROM's, the bootloader's
/// or esp32sim's.
pub fn program_lines(console: &str) -> impl Iterator<Item = &str> {
    console
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .filter(|line| {
            !is_idf_log(line) && !NOT_PROGRAM.iter().any(|p| line.starts_with(p))
        })
}

/// The golden file of the firmware program `bin` of crate folder `crate_dir` (relative
/// to `code/firmware`) on `chip`, the one `tools/run_examples.py` checks.
pub fn firmware_file(crate_dir: &str, bin: &str, chip: Chip) -> PathBuf {
    paths::firmware_dir()
        .join(crate_dir)
        .join("golden")
        .join(format!("{bin}-{chip}.txt"))
}

/// The first line of `wanted` that `lines` lack in that order, if any.
pub fn first_missing<'w, L: AsRef<str>>(
    lines: &[L],
    wanted: impl IntoIterator<Item = &'w str>,
) -> Option<&'w str> {
    let mut lines = lines.iter().map(AsRef::as_ref);
    wanted.into_iter().find(|w| !lines.any(|line| line == *w))
}

/// Compares `lines` with the golden file `file`, or writes them to it when `SIM_BLESS`
/// is set.
pub fn check<L: AsRef<str>>(file: &Path, lines: &[L]) -> Result<(), SimError> {
    if env::var_os(BLESS_VAR).is_some_and(|v| !v.is_empty() && v != "0") {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).map_err(SimError::io(dir))?;
        }
        let text: String = lines.iter().flat_map(|l| [l.as_ref(), "\n"]).collect();
        return fs::write(file, text).map_err(SimError::io(file));
    }
    let golden = fs::read_to_string(file).map_err(SimError::io(file))?;
    match first_missing(lines, golden.lines()) {
        Some(missing) => Err(SimError::Golden {
            file: file.to_path_buf(),
            missing: missing.to_owned(),
            console: tail(
                &lines
                    .iter()
                    .map(AsRef::as_ref)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONSOLE: &str = "ESP-ROM:esp32s31-20250310\r\n\
        I (31) boot: ESP-IDF v5.5 2nd stage bootloader\r\n\
        I (120) esp_image: segment 0\r\n\
        Hello from the esp32s31!\r\n\
        \r\n\
        step 1 at 500 ms\r\n\
        In (this) line the program speaks\r\n";

    #[test]
    fn keeps_only_the_programs_lines() {
        let lines: Vec<&str> = program_lines(CONSOLE).collect();
        assert_eq!(
            lines,
            [
                "Hello from the esp32s31!",
                "step 1 at 500 ms",
                "In (this) line the program speaks"
            ]
        );
    }

    #[test]
    fn golden_lines_must_come_in_order() {
        let lines = ["a", "b", "c"];
        assert_eq!(first_missing(&lines, ["a", "c"]), None);
        assert_eq!(first_missing(&lines, ["c", "a"]), Some("a"));
        assert_eq!(first_missing(&lines, ["d"]), Some("d"));
    }
}
