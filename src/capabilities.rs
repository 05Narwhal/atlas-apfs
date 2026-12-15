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
        Cell::new(F::Snapshots, L::Implemented).note("opened as read-only views"),
        Cell::new(F::Clones, L::Implemented).note("cloned extents"),
        Cell::new(F::SparseFiles, L::Implemented),
        Cell::new(F::Compression, L::Implemented).note("decmpfs through atlas-hfsplus"),
        Cell::new(F::Encryption, L::Implemented).note("software encryption: password or recovery key; Secure Enclave keys are reported unreadable"),
        Cell::new(F::CaseFolding, L::Implemented).note("case-sensitive and case-insensitive volumes"),
        Cell::new(F::Xattrs, L::Implemented),
        Cell::new(F::MultiDevice, L::NotSupported).note("Fusion Drive containers (lane W)"),
];

const APFS_WRITE: &[Cell] = &[
    Cell::new(F::Create, L::GeneratedImages)
        .proof("release:APFS")
        .note("apfsck silent; Apple's own check has not run"),
    Cell::new(F::Rename, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::Remove, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::Overwrite, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::HardLinks, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::Clones, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::Snapshots, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::Encryption, L::GeneratedImages)
        .proof("release:APFS Encrypted")
        .note("judged by our check and libfsapfs; no outside checker can exist"),
    Cell::new(F::Check, L::GeneratedImages).proof("release:APFS"),
    Cell::new(F::CrashSafety, L::GeneratedImages)
        .proof("release:APFS")
        .note("every prefix of the write log"),
    Cell::new(F::VerifyAfterWrite, L::NotSupported).note("built in Y5 A2"),
    Cell::new(F::RepairInWrite, L::NotSupported).note("contract in Y5 A1, engine work later"),
];

/// What this crate reads and writes, per feature, and how each is known.
pub const CAPABILITIES: &[Capabilities] = &[
    Capabilities::new("apfs", "APFS", Kind::Filesystem, APFS_READ, APFS_WRITE)
        .crate_name("atlas-apfs")
        .limits(&[
        "One writer serves every volume of a container (mount_apfs_writable); a single volume is not opened alone.",
        "The write path has never met a Mac: Apple's check is a hand-check.",
        ]),
];
