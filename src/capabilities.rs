// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Julian A. Loy.
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//! What this crate can do, as data (Y5 A1). The README table is generated from it;
//! `tests/capabilities.rs` fails when the two drift apart.

use atlas_fs_core::capability::{Capabilities, Cell, Feature as F, Kind, Level as L};

const APFS_READ: &[Cell] = &[
        Cell::new(F::Browse, L::GeneratedImages).proof("release:APFS"),
        Cell::new(F::ReadData, L::GeneratedImages).proof("release:APFS"),
        Cell::new(F::Snapshots, L::GeneratedImages)
            .proof("test:a_snapshot_is_listed_and_reads_back")
            .note("opened as read-only views; files are restored by copying them out or into the volume"),
        Cell::new(F::Clones, L::GeneratedImages)
            .proof("test:a_clone_shares_the_blocks_and_reads_back")
            .note("cloned extents"),
        Cell::new(F::SparseFiles, L::GeneratedImages)
            .proof("test:truncated_content_is_corrupt_unless_the_file_is_sparse"),
        Cell::new(F::Compression, L::GeneratedImages)
            .proof("test:lists_describes_and_reads_a_volume")
            .note("decmpfs through atlas-hfsplus"),
        Cell::new(F::Encryption, L::GeneratedImages)
            .proof("test:an_encrypted_volume_opens_with_its_password_and_reads_like_the_plain_one")
            .note("software encryption: password or recovery key; Secure Enclave keys are reported unreadable"),
        Cell::new(F::CaseFolding, L::GeneratedImages)
            .proof("test:insensitive_volumes_use_hashed_keys_and_fold_names")
            .note("case-sensitive and case-insensitive volumes"),
        Cell::new(F::Xattrs, L::GeneratedImages).proof("test:lists_describes_and_reads_a_volume"),
        Cell::new(F::MultiDevice, L::GeneratedImages)
            .proof("test:files_on_the_second_device_read_whichever_order_the_devices_come_in")
            .note("Fusion Drive: SSD and hard drive read as one container (second-tier addresses, the middle tree's newer copies); images built from Apple's reference, no oracle (no Mac); a write-back cache with entries not written back is refused"),
];

const APFS_WRITE: &[Cell] = &[
    Cell::new(F::Create, L::GeneratedImages)
        .proof("release:APFS")
        .note("apfsck silent; Apple's own check has not run"),
    Cell::new(F::Rename, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::Remove, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::Overwrite, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::HardLinks, L::GeneratedImages)
        .proof("release:APFS")
        .note("one name of several is renamed or removed; the others stay"),
    Cell::new(F::Clones, L::GeneratedImages)
        .proof("release:APFS")
        .note("a copy inside one volume shares its blocks; volumes of one container share none, and a file of more than 4,096 extents is copied byte for byte"),
    Cell::new(F::Snapshots, L::GeneratedImages)
        .proof("release:APFS")
        .note("kept unchanged while the volume is written; snapshots are never created or deleted"),
    Cell::new(F::Encryption, L::GeneratedImages)
        .proof("release:APFS Encrypted")
        .note("judged by our check and libfsapfs; no outside checker can exist"),
    Cell::new(F::Check, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::CrashSafety, L::GeneratedImages)
        .proof("release:APFS")
        .note("every prefix of the write log"),
    Cell::new(F::VerifyAfterWrite, L::Implemented).proof("test:a_copy_that_reads_back_wrong_stops_and_names_the_file").note("every file copied in is read back after the commit and compared with the source (done by Disk Atlas, not by this crate); a difference stops the job and names the file; on by default except NTFS on Windows"),
    Cell::new(F::RepairInWrite, L::NotSupported)
        .note("only what the native checker fixes without asking may be repaired, and apfsck only reports (Apple's fsck_apfs needs a Mac)"),
];

/// What this crate reads and writes, per feature, and how each is known.
pub const CAPABILITIES: &[Capabilities] = &[
    Capabilities::new("apfs", "APFS", Kind::Filesystem, APFS_READ, APFS_WRITE)
        .crate_name("atlas-apfs")
        .limits(&[
        "One writer serves every volume of a container (mount_writable); a single volume is not opened alone.",
        "The write path has never met a Mac: Apple's check has not run.",
        ]),
];
