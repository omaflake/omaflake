// SPDX-License-Identifier: AGPL-3.0-or-later
//! A macOS VM's larger disk, made on the host (plan B205). A guest with System Integrity Protection on may not remove
//! the fallback recovery container that sits behind its system container, so the container could never grow into
//! new space. omaflake does it on the Mac while the VM is stopped, at the start after the disk was made larger:
//!
//! 1. disk.img (raw, sparse) gets its new length;
//! 2. the GUID partition table is written anew – the backup header and entries at the new end, the fallback recovery
//!    entry (Apple_APFS_Recovery) behind the system container dropped, the CRCs computed, the protective MBR's size –
//!    in this file, no tool;
//! 3. the image is attached without mounting (`hdiutil attach -nomount`) and its system container takes the space
//!    (`diskutil apfs resizeContainer <partition> 0`), then detached. Only the image's own device is touched.
//!
//! The paired recoveryOS inside the system container stays – it is what `omaf start --recovery` uses.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use omaflake_core::error::{IoContext, Result};
use omaflake_core::vm_err;

const SIGNATURE: &[u8; 8] = b"EFI PART";
/// 7C3457EF-0000-11AA-AA11-00306543ECAC (Apple_APFS) as it is stored (mixed endian)
const APFS: [u8; 16] = [0xEF, 0x57, 0x34, 0x7C, 0, 0, 0xAA, 0x11, 0xAA, 0x11, 0, 0x30, 0x65, 0x43, 0xEC, 0xAC];
/// 52637672-7900-11AA-AA11-00306543ECAC (Apple_APFS_Recovery)
const RECOVERY: [u8; 16] = [0x72, 0x76, 0x63, 0x52, 0, 0x79, 0xAA, 0x11, 0xAA, 0x11, 0, 0x30, 0x65, 0x43, 0xEC, 0xAC];

/// CRC-32 (IEEE 802.3, as GPT uses it)
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap_or_default())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap_or_default())
}

/// A GUID partition table as read from a disk image
#[derive(Debug, Clone)]
struct Gpt {
    /// Logical block size: 512 or 4096
    block: u64,
    header: Vec<u8>,
    entries: Vec<u8>,
}

impl Gpt {
    fn backup_lba(&self) -> u64 {
        u64_at(&self.header, 32)
    }
    fn last_usable(&self) -> u64 {
        u64_at(&self.header, 48)
    }
    fn entries_lba(&self) -> u64 {
        u64_at(&self.header, 72)
    }
    fn entry_size(&self) -> usize {
        u32_at(&self.header, 84) as usize
    }
    /// (index, type, first, last) of every used entry
    fn partitions(&self) -> Vec<(usize, [u8; 16], u64, u64)> {
        let size = self.entry_size();
        self.entries
            .chunks(size)
            .enumerate()
            .filter_map(|(i, e)| {
                let kind: [u8; 16] = e[0..16].try_into().ok()?;
                (kind != [0; 16]).then(|| (i, kind, u64_at(e, 32), u64_at(e, 40)))
            })
            .collect()
    }
    /// The system container's partition: the Apple_APFS one that starts last
    fn system(&self) -> Option<(usize, u64, u64)> {
        self.partitions().into_iter().filter(|p| p.1 == APFS).max_by_key(|p| p.2).map(|(i, _, f, l)| (i, f, l))
    }
}

/// Reads the primary GPT of `file` (block size 512, else 4096); its header's CRC must hold
fn read(file: &mut fs::File) -> Option<Gpt> {
    for block in [512u64, 4096] {
        let mut header = vec![0u8; block as usize];
        if file.seek(SeekFrom::Start(block)).is_err() || file.read_exact(&mut header).is_err() {
            continue;
        }
        if &header[0..8] != SIGNATURE {
            continue;
        }
        let size = u32_at(&header, 12) as usize;
        if !(92..=block as usize).contains(&size) {
            return None;
        }
        let mut check = header[..size].to_vec();
        check[16..20].fill(0);
        if crc32(&check) != u32_at(&header, 16) {
            return None;
        }
        header.truncate(size);
        let (lba, count, esize) = (u64_at(&header, 72), u32_at(&header, 80) as usize, u32_at(&header, 84) as usize);
        if esize < 128 || count == 0 || count * esize > 1 << 20 {
            return None;
        }
        let mut entries = vec![0u8; count * esize];
        file.seek(SeekFrom::Start(lba * block)).ok()?;
        file.read_exact(&mut entries).ok()?;
        if crc32(&entries) != u32_at(&header, 88) {
            return None;
        }
        return Some(Gpt { block, header, entries });
    }
    None
}

/// Whether the disk image has space its system container does not use yet: its backup GPT is not at its end, or
/// more than 1 GiB lies behind the last partition. A disk nobody made larger has neither.
pub fn needs_growing(disk: &Path) -> bool {
    let Ok(mut file) = fs::File::open(disk) else { return false };
    let Ok(len) = file.metadata().map(|m| m.len()) else { return false };
    let Some(gpt) = read(&mut file) else { return false };
    let last = len / gpt.block - 1;
    let end = gpt.partitions().iter().map(|p| p.3).max().unwrap_or(0);
    gpt.backup_lba() != last || gpt.last_usable().saturating_sub(end) > (1 << 30) / gpt.block
}

/// Writes the partition table anew for the image's present length (step 2 above): returns the system container's
/// entry index (its slice is that number + 1)
fn rewrite(disk: &Path) -> Result<usize> {
    let mut file = fs::OpenOptions::new().read(true).write(true).open(disk).with_path(disk)?;
    let len = file.metadata().with_path(disk)?.len();
    let mut gpt =
        read(&mut file).ok_or_else(|| vm_err!("{} has no partition table omaflake can read", disk.display()))?;
    let block = gpt.block;
    let last = len / block - 1;
    let Some((system, system_first, _)) = gpt.system() else {
        return Err(vm_err!("{} has no APFS container", disk.display()));
    };
    // The fallback recovery behind the system container goes
    let size = gpt.entry_size();
    for (i, kind, first, _) in gpt.partitions() {
        if kind == RECOVERY && first > system_first {
            gpt.entries[i * size..(i + 1) * size].fill(0);
        }
    }
    let entry_blocks = (gpt.entries.len() as u64).div_ceil(block);
    let old_backup = gpt.backup_lba();
    let mut primary = gpt.header.clone();
    primary[32..40].copy_from_slice(&last.to_le_bytes());
    primary[48..56].copy_from_slice(&(last - entry_blocks - 1).to_le_bytes());
    primary[88..92].copy_from_slice(&crc32(&gpt.entries).to_le_bytes());
    let mut backup = primary.clone();
    backup[24..32].copy_from_slice(&last.to_le_bytes());
    backup[32..40].copy_from_slice(&1u64.to_le_bytes());
    backup[72..80].copy_from_slice(&(last - entry_blocks).to_le_bytes());
    for h in [&mut primary, &mut backup] {
        h[16..20].fill(0);
        let c = crc32(h);
        h[16..20].copy_from_slice(&c.to_le_bytes());
    }
    let write = |file: &mut fs::File, at: u64, data: &[u8]| -> Result<()> {
        file.seek(SeekFrom::Start(at)).with_path(disk)?;
        file.write_all(data).with_path(disk)
    };
    // The old backup header is gone (the space is the container's now)
    if old_backup != last && old_backup < last - entry_blocks {
        write(&mut file, old_backup * block, &vec![0u8; block as usize])?;
    }
    write(&mut file, gpt.entries_lba() * block, &gpt.entries)?;
    write(&mut file, block, &primary)?;
    write(&mut file, (last - entry_blocks) * block, &gpt.entries)?;
    write(&mut file, last * block, &backup)?;
    // The protective MBR covers the whole disk
    let mut mbr = [0u8; 512];
    file.seek(SeekFrom::Start(0)).with_path(disk)?;
    file.read_exact(&mut mbr).with_path(disk)?;
    if mbr[510..512] == [0x55, 0xAA] && mbr[446 + 4] == 0xEE {
        let sectors = (len / 512 - 1).min(u64::from(u32::MAX)) as u32;
        write(&mut file, 446 + 12, &sectors.to_le_bytes())?;
    }
    file.sync_all().with_path(disk)?;
    Ok(system)
}

/// Makes the VM's disk.img `gb` large (when it is smaller) and lets its system container take every byte behind it –
/// steps 1 to 3 above. The VM must be stopped.
pub fn grow(disk: &Path, gb: u32) -> Result<()> {
    let want = u64::from(gb) << 30;
    let have = fs::metadata(disk).with_path(disk)?.len();
    if want > have {
        let f = fs::OpenOptions::new().write(true).open(disk).with_path(disk)?;
        f.set_len(want).with_path(disk)?;
    }
    if !needs_growing(disk) {
        return Ok(());
    }
    let system = rewrite(disk)?;
    resize_container(disk, system + 1)
}

/// Step 3: attach without mounting, `diskutil apfs resizeContainer <diskNs<slice>> 0`, detach
#[cfg(target_os = "macos")]
fn resize_container(disk: &Path, slice: usize) -> Result<()> {
    use crate::shell::{RunOptions, Shell};
    let image = disk.to_string_lossy().into_owned();
    let attached = Shell::check(
        "/usr/bin/hdiutil",
        &["attach", "-imagekey", "diskimage-class=CRawDiskImage", "-nomount", "-noverify", &image],
        &RunOptions::default(),
    )
    .map_err(|e| vm_err!("Attaching {} failed: {}", disk.display(), e.message()))?;
    // The whole disk: the first line's device ("/dev/disk8   GUID_partition_scheme")
    let Some(device) = attached
        .lines()
        .find(|l| l.contains("GUID_partition_scheme"))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_string)
    else {
        return Err(vm_err!("{} has no GUID partition table once attached", disk.display()));
    };
    let partition = format!("{device}s{slice}");
    let resized =
        Shell::check("/usr/sbin/diskutil", &["apfs", "resizeContainer", &partition, "0"], &RunOptions::default());
    let detached = Shell::check("/usr/bin/hdiutil", &["detach", &device], &RunOptions::default())
        .or_else(|_| Shell::check("/usr/bin/hdiutil", &["detach", "-force", &device], &RunOptions::default()));
    resized.map_err(|e| vm_err!("Growing the APFS container of {} failed: {}", disk.display(), e.message()))?;
    detached.map_err(|e| vm_err!("Detaching {} failed: {}", disk.display(), e.message()))?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn resize_container(disk: &Path, _slice: usize) -> Result<()> {
    Err(vm_err!("{} is a macOS disk – it grows on a Mac", disk.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk image as macOS installs it: ISC container, system container, fallback recovery – `blocks` long
    fn image(dir: &Path, blocks: u64) -> std::path::PathBuf {
        let path = dir.join("disk.img");
        let block = 512u64;
        let mut f = fs::File::create(&path).unwrap();
        f.set_len(blocks * block).unwrap();
        let mut entries = vec![0u8; 128 * 128];
        let part = |e: &mut [u8], kind: [u8; 16], first: u64, last: u64| {
            e[0..16].copy_from_slice(&kind);
            e[16] = 1;
            e[32..40].copy_from_slice(&first.to_le_bytes());
            e[40..48].copy_from_slice(&last.to_le_bytes());
        };
        let isc = [0x61, 0x69, 0x64, 0x69, 0, 0x67, 0xAA, 0x11, 0xAA, 0x11, 0, 0x30, 0x65, 0x43, 0xEC, 0xAC];
        part(&mut entries[0..128], isc, 40, 1000);
        part(&mut entries[128..256], APFS, 1001, blocks - 34 - 300);
        part(&mut entries[256..384], RECOVERY, blocks - 34 - 299, blocks - 34);
        let last = blocks - 1;
        let mut header = vec![0u8; 92];
        header[0..8].copy_from_slice(SIGNATURE);
        header[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        header[12..16].copy_from_slice(&92u32.to_le_bytes());
        header[24..32].copy_from_slice(&1u64.to_le_bytes());
        header[32..40].copy_from_slice(&last.to_le_bytes());
        header[40..48].copy_from_slice(&34u64.to_le_bytes());
        header[48..56].copy_from_slice(&(last - 33).to_le_bytes());
        header[72..80].copy_from_slice(&2u64.to_le_bytes());
        header[80..84].copy_from_slice(&128u32.to_le_bytes());
        header[84..88].copy_from_slice(&128u32.to_le_bytes());
        header[88..92].copy_from_slice(&crc32(&entries).to_le_bytes());
        let c = crc32(&header);
        header[16..20].copy_from_slice(&c.to_le_bytes());
        let mut mbr = [0u8; 512];
        mbr[446 + 4] = 0xEE;
        mbr[446 + 12..446 + 16].copy_from_slice(&((blocks - 1) as u32).to_le_bytes());
        mbr[510] = 0x55;
        mbr[511] = 0xAA;
        f.write_all(&mbr).unwrap();
        f.seek(SeekFrom::Start(block)).unwrap();
        f.write_all(&header).unwrap();
        f.seek(SeekFrom::Start(2 * block)).unwrap();
        f.write_all(&entries).unwrap();
        // The backup at the end
        let mut backup = header.clone();
        backup[24..32].copy_from_slice(&last.to_le_bytes());
        backup[32..40].copy_from_slice(&1u64.to_le_bytes());
        backup[72..80].copy_from_slice(&(last - 32).to_le_bytes());
        backup[16..20].fill(0);
        let c = crc32(&backup);
        backup[16..20].copy_from_slice(&c.to_le_bytes());
        f.seek(SeekFrom::Start((last - 32) * block)).unwrap();
        f.write_all(&entries).unwrap();
        f.seek(SeekFrom::Start(last * block)).unwrap();
        f.write_all(&backup).unwrap();
        path
    }

    #[test]
    fn crc32_is_ieee() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn a_disk_nobody_grew_needs_nothing() {
        let t = tempfile::tempdir().unwrap();
        let disk = image(t.path(), 20_000);
        assert!(!needs_growing(&disk));
    }

    #[test]
    fn a_longer_disk_gets_its_table_at_the_end_without_the_fallback_recovery() {
        let t = tempfile::tempdir().unwrap();
        let disk = image(t.path(), 20_000);
        fs::OpenOptions::new().write(true).open(&disk).unwrap().set_len(60_000 * 512).unwrap();
        assert!(needs_growing(&disk));
        assert_eq!(rewrite(&disk).unwrap(), 1, "the system container is entry 1 – slice 2");
        let mut f = fs::File::open(&disk).unwrap();
        let gpt = read(&mut f).unwrap();
        assert_eq!(gpt.backup_lba(), 59_999);
        assert_eq!(gpt.last_usable(), 59_999 - 33);
        let parts = gpt.partitions();
        assert_eq!(parts.len(), 2, "ISC and system container stay, the fallback recovery is gone");
        assert!(parts.iter().all(|p| p.1 != RECOVERY));
        // The backup reads as a valid header too
        let mut backup = vec![0u8; 92];
        f.seek(SeekFrom::Start(59_999 * 512)).unwrap();
        f.read_exact(&mut backup).unwrap();
        assert_eq!(&backup[0..8], SIGNATURE);
        assert_eq!(u64_at(&backup, 24), 59_999);
        assert_eq!(u64_at(&backup, 72), 59_999 - 32);
        let crc = u32_at(&backup, 16);
        backup[16..20].fill(0);
        assert_eq!(crc32(&backup), crc);
        // The old backup header is gone, the MBR covers the disk
        let mut old = [0u8; 8];
        f.seek(SeekFrom::Start(19_999 * 512)).unwrap();
        f.read_exact(&mut old).unwrap();
        assert_eq!(old, [0; 8]);
        let mut mbr = [0u8; 512];
        f.seek(SeekFrom::Start(0)).unwrap();
        f.read_exact(&mut mbr).unwrap();
        assert_eq!(u32_at(&mbr, 446 + 12), 59_999);
        // The table is at the end now; the space behind the container (here 20 MB, below the 1 GiB a real one
        // has) is what `diskutil apfs resizeContainer` takes
        assert!(!needs_growing(&disk));
    }

    /// On a Mac with a copy of a real macOS disk (an APFS clone of an image's disk.img): `OMAF_MAC_DISK=<copy>
    /// OMAF_MAC_DISK_GB=<size> cargo test -p omaflake-vm real_disk -- --ignored`
    #[test]
    #[ignore = "needs a copy of a macOS VM's disk and hdiutil"]
    fn real_disk_grows() {
        let disk = std::path::PathBuf::from(std::env::var("OMAF_MAC_DISK").expect("OMAF_MAC_DISK"));
        let gb: u32 = std::env::var("OMAF_MAC_DISK_GB").ok().and_then(|g| g.parse().ok()).unwrap_or(120);
        grow(&disk, gb).unwrap();
        assert_eq!(fs::metadata(&disk).unwrap().len(), u64::from(gb) << 30);
        assert!(!needs_growing(&disk), "the container took the space");
    }

    #[test]
    fn no_table_no_growing() {
        let t = tempfile::tempdir().unwrap();
        let disk = t.path().join("disk.img");
        fs::write(&disk, vec![0u8; 4096]).unwrap();
        assert!(!needs_growing(&disk));
        assert!(rewrite(&disk).is_err());
    }
}
