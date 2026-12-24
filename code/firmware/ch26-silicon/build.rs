//! Links with the linker script `linkall.x` (esp-bootloader-esp-idf's build script
//! writes it for the chip), and records the commit the firmware is built from,
//! which `ch26_version` prints beside its app descriptor.

use std::process::Command;

/// The trimmed output of a git command, or `None` without git or a repository
/// (a source archive, say).
fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

// ANCHOR: commit
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-link-arg=-Tlinkall.x");

    // Run again when HEAD moves: a checkout changes HEAD, a commit the branch's
    // ref (or `packed-refs`, where git keeps refs it has packed).
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo::rerun-if-changed={dir}/HEAD");
        println!("cargo::rerun-if-changed={dir}/packed-refs");
        if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
            println!("cargo::rerun-if-changed={dir}/{branch}");
        }
    }
    let commit = git(&["rev-parse", "--short=12", "HEAD"]);
    println!(
        "cargo::rustc-env=CH26_COMMIT={}",
        commit.as_deref().unwrap_or("unknown")
    );
}
// ANCHOR_END: commit
