# atlas-apfs

[![crates.io](https://img.shields.io/crates/v/atlas-apfs.svg)](https://crates.io/crates/atlas-apfs) [![docs](https://img.shields.io/badge/docs-disk--atlas.julianloy.com-blue)](https://disk-atlas.julianloy.com/docs) [![CI](https://github.com/05Narwhal/atlas-apfs/actions/workflows/ci.yml/badge.svg)](https://github.com/05Narwhal/atlas-apfs/actions/workflows/ci.yml) ![License](https://img.shields.io/crates/l/atlas-apfs.svg)

**An APFS reader and writer: containers, volumes, snapshots and sealed system volumes.**

APFS is the filesystem of modern Macs, iPhones and iPads. `atlas-apfs` mounts an APFS container from any `BlockSource` and returns each volume in it. A ready volume implements `atlas_fs_core::fs::FileSystem`, so it is used like every other `atlas-*` reader.

## Features

- Container superblock from the **newest valid checkpoint**, container and volume **object maps**, and the space manager.
- **Case-sensitive and case-insensitive** volumes, and **sealed** (system) volumes.
- **Sparse and cloned extents**.
- **Encrypted volumes** (software encryption, as Disk Utility makes on external disks): `VolumeState::Locked`, opened with the password or personal recovery key, with the password hint; volumes keyed by a Mac's Secure Enclave are reported as unreadable. Written once unlocked.
- **Snapshots**, opened as read-only views. A writable volume keeps them unchanged; none is created or deleted.
- **Fusion Drives**: `mount_fusion(ssd, hdd)` reads the container over both devices (in either order), read only. Built and tested on images made from Apple's reference; no Mac made them, so a real Fusion Drive is a hand-check.
- **decmpfs compressed files**, through `atlas-hfsplus`.
- A volume that cannot be read is reported as `VolumeState::Failed` beside the others, so one bad volume does not hide the rest.

## Quick start

```rust,no_run
use std::path::Path;
use std::sync::Arc;

use atlas_fs_core::fs::{FileSystem, VolumeState};
use atlas_fs_core::io::file::FileSource;

let source = Arc::new(FileSource::open(Path::new("container.img"))?);
for volume in atlas_apfs::mount(source)? {
    if let VolumeState::Ready(fs) = volume.state {
        println!("{}: {}", volume.name, fs.info().name);
    }
}
```

## How it works

`mount` opens the container (newest valid checkpoint, container object map, a shared node cache) and mounts each volume in it as a `Volume`. A `Volume` answers the `FileSystem` calls: folders, content, extended attributes, snapshots and compressed files.

`mount_writable` opens a container for writing: folders, files, rename, remove, hard links, clones, symbolic links, extended attributes and sparse files, in checkpoints that are written beside the old ones. `check::check` reads a whole container and reports what is wrong with it. The [crate docs](https://disk-atlas.julianloy.com/docs) cover each topic with examples.

## Limits

- Volumes whose keys a Mac's Secure Enclave holds cannot be read.
- Writing has never been checked on a Mac, and a Fusion container, a container that was not ejected cleanly and system, sealed and Time Machine volumes are never written.
- Snapshots are read, never created or deleted.

Builds on `atlas-hfsplus` for decmpfs decompression.

## Safety and robustness

- **No `unsafe`.** The crate is `#![forbid(unsafe_code)]`.
- **On-disk bytes are hostile.** Every length, offset and count read from a disk is validated before use. Damage is returned as an error, never a panic, an unchecked index or an unbounded loop.
- **Lints enforce it.** Clippy's `indexing_slicing`, `arithmetic_side_effects`, `unwrap_used`, `expect_used` and `panic` lints are on for the library code.
- **Writing is experimental.** The write path has never been checked on a Mac (Apple's `fsck_apfs` has not seen a volume this crate wrote). Keep a copy of anything that matters.
- **Writing is explicit.** `mount` never writes; only `mount_writable` does, after its checks. Not written: a container that was not ejected cleanly (or is still deleting something), a Fusion container, sealed, system and Time Machine backup volumes, and features this crate does not know. An encrypted volume is written once unlocked.
- **Fuzzed.** `cargo-fuzz` targets in `fuzz/` run the parsers and the writer on arbitrary bytes.

## Feature flags

- `test-util`: exposes the synthetic test image builders and fuzz seed inputs this crate's own tests use, for tests of crates built on it. It is not part of the stable API.

## Install

```toml
[dependencies]
atlas-apfs = "26.2.0-a"
```

Versions follow `26.MAJOR.MINOR-STAGE`: the year, the major and minor version, and a stage letter (`a` alpha, `b` beta, `s` stable). Cargo treats a stage suffix as a pre-release, so name the version exactly as above.

Minimum supported Rust version: 1.88 (edition 2024).

## Documentation

Guides and reference live at [disk-atlas.julianloy.com/docs](https://disk-atlas.julianloy.com/docs).

## Licence

MPL-2.0 (see [LICENSE](LICENSE)). Releases before 26.1.1-a were published under MIT OR Apache-2.0 and stay under it.

<!-- atlas-family -->
## The atlas family

`atlas-apfs` is one of the `atlas-*` crates: safe-Rust readers, and for many formats writers, for disks and disk images, built for [Disk Atlas](https://github.com/05Narwhal/DiskAtlas), a fast cross-platform file explorer that reads disks the host OS cannot. Most share the traits in [`atlas-fs-core`](https://github.com/05Narwhal/atlas-fs-core).

| Crate | What it does |
|---|---|
| [`atlas-fs-core`](https://github.com/05Narwhal/atlas-fs-core) | Core traits and types for reading filesystems and disk images: BlockSource, FileSystem, DirStream and one error type |
| [`atlas-affs`](https://github.com/05Narwhal/atlas-affs) | Read and write Amiga OFS and FFS volumes (ADF floppies and HDF hard disk images): hash-table folders, extension blocks, bitmaps, international mode and long names |
| [`atlas-apfs`](https://github.com/05Narwhal/atlas-apfs) | Read and write APFS containers: checkpoints, object maps, volumes, snapshots, sealed volumes, extended attributes and decmpfs compression |
| [`atlas-archive`](https://github.com/05Narwhal/atlas-archive) | Read-only parsers for cpio, ar, CAB, LHA and StuffIt archives, with their decompressors, in safe Rust |
| [`atlas-bitlocker`](https://github.com/05Narwhal/atlas-bitlocker) | Read and write BitLocker encrypted volumes: FVE metadata, password and recovery-password unlock, AES-XTS and AES-CBC sector decryption |
| [`atlas-btrfs`](https://github.com/05Narwhal/atlas-btrfs) | Read and write Btrfs volumes: copy-on-write transactions, subvolumes, inline, regular and sparse extents, zlib, LZO and zstd read and written, four checksum kinds |
| [`atlas-casefold`](https://github.com/05Narwhal/atlas-casefold) | The case-insensitive name fold of Linux casefold folders (ext4 and F2FS, Unicode 12.1): canonical decomposition, full case folding, default ignorables removed |
| [`atlas-corestorage`](https://github.com/05Narwhal/atlas-corestorage) | Read and write Apple Core Storage volumes: FileVault 2 and Mac OS Extended (Journaled, Encrypted) unlock by passphrase or recovery key, the logical-to-physical map, and a decrypting block source for the HFS+ volume inside |
| [`atlas-cramfs`](https://github.com/05Narwhal/atlas-cramfs) | Read cramfs images (both byte orders, any block size, explicit holes, the padded boot-sector form) and rebuild one with changes |
| [`atlas-dc42`](https://github.com/05Narwhal/atlas-dc42) | Read DiskCopy 4.2 floppy disk images |
| [`atlas-dmg`](https://github.com/05Narwhal/atlas-dmg) | Read and write Apple disk images (UDIF .dmg): zlib, bzip2, LZFSE, LZMA and ADC chunks, plus a bounded property list parser |
| [`atlas-dsstore`](https://github.com/05Narwhal/atlas-dsstore) | Read and write the macOS Finder .DS_Store file: its buddy allocator and B-tree, every record kept, and the Trash put-back records |
| [`atlas-erofs`](https://github.com/05Narwhal/atlas-erofs) | Read EROFS images (Android and container read-only filesystem): uncompressed, chunked, LZ4, LZMA, DEFLATE and Zstandard compressed files, xattrs |
| [`atlas-exfat`](https://github.com/05Narwhal/atlas-exfat) | Read and write exFAT volumes: boot sector, allocation bitmap, entry sets, contiguous and chained files |
| [`atlas-ext`](https://github.com/05Narwhal/atlas-ext) | Read and write ext2, ext3 and ext4 volumes: extents and block maps, htree and casefold folders, inline data, extended attributes, metadata checksums and journal replay |
| [`atlas-f2fs`](https://github.com/05Narwhal/atlas-f2fs) | Read and write F2FS volumes straight on the volume (checkpoints, roll-forward recovery, POSIX ACLs, compressed clusters) without a driver or a mount |
| [`atlas-fat`](https://github.com/05Narwhal/atlas-fat) | Read and write FAT12, FAT16 and FAT32 volumes: boot sector, cluster chains, 8.3 and long names |
| [`atlas-hfs`](https://github.com/05Narwhal/atlas-hfs) | Read and write classic HFS (Mac OS Standard) volumes: master directory block, catalog and extents B-trees, forks, Mac text encodings |
| [`atlas-hfsplus`](https://github.com/05Narwhal/atlas-hfsplus) | Read and write HFS+ and HFSX volumes: catalog and extents B-trees, hard links, decmpfs compression, extended attributes and journal replay |
| [`atlas-hop`](https://github.com/05Narwhal/atlas-hop) | Hop: encrypted, resumable peer-to-peer file transfer over QUIC. Pinned mutual TLS, chunk hashes, a resume journal, hardened manifest and name parsing |
| [`atlas-iso9660`](https://github.com/05Narwhal/atlas-iso9660) | Read ISO 9660 (ECMA-119) discs with Joliet and Rock Ridge extensions |
| [`atlas-ldm`](https://github.com/05Narwhal/atlas-ldm) | Windows Dynamic Disks (LDM): read the database, build simple, spanned, striped, mirrored and RAID-5 volumes, write through to the first three |
| [`atlas-littlefs`](https://github.com/05Narwhal/atlas-littlefs) | Read and write littlefs 2.0 and 2.1 images: metadata pairs with their commit logs, CTZ skip-lists, inline files and user attributes |
| [`atlas-luks`](https://github.com/05Narwhal/atlas-luks) | Read and write LUKS1 and LUKS2 encrypted volumes: keyslot unlock with PBKDF2 or Argon2, AES-XTS and AES-CBC sector decryption and encryption |
| [`atlas-lvm`](https://github.com/05Narwhal/atlas-lvm) | Read LVM2 physical volumes and volume groups: labels, metadata areas, the text metadata, linear, striped and mirrored logical volumes; write through linear and striped ones |
| [`atlas-ntfs`](https://github.com/05Narwhal/atlas-ntfs) | Read and write NTFS volumes: MFT records, attribute lists, $I30 indexes, LZNT1 compression, alternate data streams and reparse points |
| [`atlas-optical`](https://github.com/05Narwhal/atlas-optical) | Talk to CD, DVD and Blu-ray drives with MMC commands over SCSI pass-through (Windows, Linux): drive and media discovery, reading, sequential and random writing, closing; with an emulated drive for tests |
| [`atlas-partition`](https://github.com/05Narwhal/atlas-partition) | Read GPT, MBR and Apple Partition Map partition tables, with damage reported instead of hidden |
| [`atlas-picker`](https://github.com/05Narwhal/atlas-picker) | Show Disk Atlas as your app's open, save and folder dialog on Windows, macOS and Linux, with the system dialog as the fallback |
| [`atlas-qcow2`](https://github.com/05Narwhal/atlas-qcow2) | Read and write QEMU qcow2 disk images (versions 2 and 3): backing files, compressed and zero clusters, internal snapshots, allocate-on-write with crash-safe ordering |
| [`atlas-raid`](https://github.com/05Narwhal/atlas-raid) | Read and write Linux MD RAID (mdadm) arrays: superblocks 0.90 and 1.x, RAID 0, 1, 4, 5, 6 and 10 read, degraded too, RAID 0, 1 and 10 written through |
| [`atlas-simg`](https://github.com/05Narwhal/atlas-simg) | Read Android sparse images (simg) as a plain BlockSource: raw, fill and don't-care chunks |
| [`atlas-spaces`](https://github.com/05Narwhal/atlas-spaces) | Windows Storage Spaces: read the pool database and the simple, mirrored, single and dual parity, tiered and thin spaces on its member disks |
| [`atlas-sparsebundle`](https://github.com/05Narwhal/atlas-sparsebundle) | Read and write Apple sparse bundle and sparse image disk images |
| [`atlas-squashfs`](https://github.com/05Narwhal/atlas-squashfs) | Read SquashFS 4 images (gzip, lzma, lzo, xz, lz4, zstd; fragments, xattrs, export table) and rebuild one with changes |
| [`atlas-udf`](https://github.com/05Narwhal/atlas-udf) | Read and write UDF (ECMA-167, OSTA UDF 1.02 to 2.60) discs and images: in-place writing, write-once appending, formatting blank discs |
| [`atlas-vdi`](https://github.com/05Narwhal/atlas-vdi) | Read VirtualBox VDI virtual disks: dynamic and fixed images |
| [`atlas-veracrypt`](https://github.com/05Narwhal/atlas-veracrypt) | Read and write VeraCrypt and TrueCrypt volumes: header unlock (password, PIM, keyfiles), every PRF, cipher and cascade in XTS mode, hidden volumes, and a decrypting block device for the file system inside |
| [`atlas-vhd`](https://github.com/05Narwhal/atlas-vhd) | Read Microsoft VHD and VHDX virtual disks (fixed, dynamic and differencing) and write fixed VHDs |
| [`atlas-vmdk`](https://github.com/05Narwhal/atlas-vmdk) | Read VMware VMDK virtual disks: monolithic sparse, stream-optimized and descriptor-based images |
| [`atlas-wim`](https://github.com/05Narwhal/atlas-wim) | Read Windows Imaging (WIM) files: images, file trees and the XPRESS and LZX decompressors, in safe Rust |
| [`atlas-xfs`](https://github.com/05Narwhal/atlas-xfs) | Read XFS volumes, versions 4 and 5, and write version 5 through its own log: no driver, no mount |
| [`atlas-zfs`](https://github.com/05Narwhal/atlas-zfs) | Find ZFS pools: the vdev labels, the uberblock ring and the vdev tree, with each pool's layout and the devices that are missing. Datasets are not read |

Made by Julian A. Loy · [julianloy.com](https://julianloy.com) · [Documentation](https://disk-atlas.julianloy.com/docs)
## Capabilities

<!-- capabilities:apfs -->
**APFS** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:APFS`) | - |
| Read data | generated images (`release:APFS`) | - |
| Snapshots | generated images (`test:a_snapshot_is_listed_and_reads_back`): opened as read-only views; files are restored by copying them out or into the volume | generated images (`release:APFS`): kept unchanged while the volume is written; snapshots are never created or deleted |
| Clones | generated images (`test:a_clone_shares_the_blocks_and_reads_back`): cloned extents | generated images (`release:APFS`): a copy inside one volume shares its blocks; volumes of one container share none, and a file of more than 4,096 extents is copied byte for byte |
| Sparse files | generated images (`test:truncated_content_is_corrupt_unless_the_file_is_sparse`) | - |
| Compression | generated images (`test:lists_describes_and_reads_a_volume`): decmpfs through atlas-hfsplus | - |
| Encryption | generated images (`test:an_encrypted_volume_opens_with_its_password_and_reads_like_the_plain_one`): software encryption: password or recovery key; Secure Enclave keys are reported unreadable | generated images (`release:APFS Encrypted`): judged by our check and libfsapfs; no outside checker can exist |
| Case folding | generated images (`test:insensitive_volumes_use_hashed_keys_and_fold_names`): case-sensitive and case-insensitive volumes | - |
| Extended attributes | generated images (`test:lists_describes_and_reads_a_volume`) | - |
| Multi-device | generated images (`test:files_on_the_second_device_read_whichever_order_the_devices_come_in`): Fusion Drive: SSD and hard drive read as one container (second-tier addresses, the middle tree's newer copies); images built from Apple's reference, no oracle (no Mac); a write-back cache with entries not written back is refused | - |
| Create | - | generated images (`release:APFS`): apfsck silent; Apple's own check has not run |
| Rename and move | - | generated images (`release:APFS`) |
| Remove | - | generated images (`release:APFS`) |
| Overwrite | - | generated images (`release:APFS`) |
| Hard links | - | generated images (`release:APFS`): one name of several is renamed or removed; the others stay |
| Check | - | generated images (`release:APFS`) |
| Crash safety | - | generated images (`release:APFS`): every prefix of the write log |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (done by Disk Atlas, not by this crate); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | not supported: only what the native checker fixes without asking may be repaired, and apfsck only reports (Apple's fsck_apfs needs a Mac) |

Limits and unsupported features:

- One writer serves every volume of a container (mount_writable); a single volume is not opened alone.
- The write path has never met a Mac: Apple's check has not run.
<!-- /capabilities:apfs -->
