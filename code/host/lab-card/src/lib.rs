//! SD card images for Chapter 21: a card formatted as the Lab Monitor expects it,
//! and the files on one after the firmware wrote to it.
//!
//! An image is the card's bytes, block 0 first: a master boot record with one
//! partition, and in that partition a FAT16 volume, which embedded-sdmmc reads and
//! writes. esp32sim takes the image as `--sd` or `--sd-rw`; a test hands it to the
//! harness's `SimBuilder::sd_card`.

use std::io::{self, Cursor, Read};
use std::ops::Range;

use fatfs::{FatType, FileSystem, FormatVolumeOptions, FsOptions};

/// A card's block: 512 bytes, the unit of every SD read and write.
pub const BLOCK: usize = 512;

/// Where the volume starts, in blocks: at 1 MiB, as SD cards come formatted.
const VOLUME_START: usize = 2048;

/// The partition type of FAT16 reached by block numbers (LBA) in the MBR.
const FAT16_LBA: u8 = 0x0e;

/// A file on the card: its name and its length in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub len: u64,
}

// ANCHOR: format
/// A blank card of `mib` MiB: a master boot record whose one partition holds a
/// FAT16 volume named LABMONITOR. FAT16 takes 16 to 2048 MiB here.
pub fn format(mib: usize) -> io::Result<Vec<u8>> {
    if !(16..=2048).contains(&mib) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{mib} MiB: a FAT16 card here has 16 to 2048"),
        ));
    }
    let mut image = vec![0; mib << 20];
    let blocks = image.len() / BLOCK;
    let start = u32::try_from(VOLUME_START).map_err(io::Error::other)?;
    let count = u32::try_from(blocks - VOLUME_START).map_err(io::Error::other)?;

    // The MBR: its first partition entry at byte 446, the signature at 510.
    let entry = &mut image[446..462];
    entry[4] = FAT16_LBA;
    entry[8..12].copy_from_slice(&start.to_le_bytes());
    entry[12..16].copy_from_slice(&count.to_le_bytes());
    image[510..512].copy_from_slice(&[0x55, 0xaa]);

    let options = FormatVolumeOptions::new()
        .fat_type(FatType::Fat16)
        .volume_label(*b"LABMONITOR ");
    fatfs::format_volume(Cursor::new(&mut image[VOLUME_START * BLOCK..]), options)?;
    Ok(image)
}
// ANCHOR_END: format

// ANCHOR: read
/// The files in the volume's root directory.
pub fn list(image: &[u8]) -> io::Result<Vec<Entry>> {
    let mut volume = volume(image)?.to_vec();
    let fs = FileSystem::new(Cursor::new(&mut volume[..]), FsOptions::new())?;
    fs.root_dir()
        .iter()
        .filter_map(|entry| match entry {
            Ok(entry) if entry.is_file() => Some(Ok(Entry {
                name: entry.file_name(),
                len: entry.len(),
            })),
            // A directory, or the volume's label.
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        })
        .collect()
}

/// The contents of `name` in the volume's root directory. FAT ignores case, so
/// `readings.csv` finds `READINGS.CSV`.
pub fn read(image: &[u8], name: &str) -> io::Result<Vec<u8>> {
    let mut volume = volume(image)?.to_vec();
    let fs = FileSystem::new(Cursor::new(&mut volume[..]), FsOptions::new())?;
    let mut contents = Vec::new();
    fs.root_dir().open_file(name)?.read_to_end(&mut contents)?;
    Ok(contents)
}
// ANCHOR_END: read

/// The bytes of the first partition the image's MBR lists.
fn volume(image: &[u8]) -> io::Result<&[u8]> {
    let invalid =
        |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
    let mbr = image
        .get(..BLOCK)
        .ok_or_else(|| invalid("shorter than a block"))?;
    if mbr[510..512] != [0x55, 0xaa] {
        return Err(invalid("no master boot record in block 0"));
    }
    let field = |at: Range<usize>| -> io::Result<usize> {
        let bytes = mbr[at].try_into().map_err(io::Error::other)?;
        usize::try_from(u32::from_le_bytes(bytes)).map_err(io::Error::other)
    };
    let (start, count) = (field(454..458)?, field(458..462)?);
    image
        .get(start * BLOCK..(start + count) * BLOCK)
        .ok_or_else(|| invalid("the first partition runs past the image"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_card_has_no_files() {
        let image = format(16).unwrap();
        assert_eq!(image.len(), 16 << 20);
        assert_eq!(list(&image).unwrap(), []);
        assert_eq!(
            read(&image, "READINGS.CSV").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn files_written_to_the_volume_can_be_read_back() {
        use std::io::Write;

        let mut image = format(16).unwrap();
        let volume = &mut image[VOLUME_START * BLOCK..];
        let fs = FileSystem::new(Cursor::new(volume), FsOptions::new()).unwrap();
        let mut file = fs.root_dir().create_file("READINGS.CSV").unwrap();
        file.write_all(b"uptime_ms,celsius,humidity\n").unwrap();
        drop(file);
        drop(fs);

        let files = list(&image).unwrap();
        assert_eq!(
            files,
            [Entry {
                name: "READINGS.CSV".into(),
                len: 27
            }]
        );
        assert_eq!(
            read(&image, "readings.csv").unwrap(),
            b"uptime_ms,celsius,humidity\n"
        );
    }

    #[test]
    fn sizes_outside_fat16_are_refused() {
        assert!(format(8).is_err());
        assert!(format(4096).is_err());
    }

    #[test]
    fn an_image_without_an_mbr_is_refused() {
        assert_eq!(
            list(&[0; 4096]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
