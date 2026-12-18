// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Julian A. Loy.
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Fusion Drives (Y5 W1): one container over two devices, a solid-state main
//! device and a hard-drive second tier, read only.
//!
//! From Apple's *Apple File System Reference*: a block address with the
//! marker `FUSION_TIER2_DEVICE_BYTE_ADDR >> log2(block size)` set is on the
//! second device, the rest of the address counting blocks from its start. Each
//! device has its own copy of the container superblock at block 0; their
//! `nx_fusion_uuid`s agree in the low 127 bits and the highest bit is one on
//! the main device. The middle tree (`nx_fusion_mt_oid`, a physical B-tree of
//! `fusion_mt_key_t` to `fusion_mt_val_t`) says which blocks of the second
//! tier are cached on the main device; where the cached copy is the newer one
//! (a write cache: the data is on the SSD and the hard drive has space
//! reserved for it) the hard drive holds stale bytes, so a read of such a block
//! comes from the main device ([`Remap`]).
//!
//! Not verified against a real Fusion Drive (no Mac made the test images, see
//! `capabilities`): the byte that holds the "highest bit" of the UUID (both
//! ends are accepted, and the device that gives a verifying checkpoint is the
//! main one), the unit of `fmv_length` (read as blocks), and what the write-back
//! cache list's offsets mean (a cache with entries not yet written back is
//! refused unless the caller says otherwise).

use std::cmp::Ordering;
use std::sync::{Arc, OnceLock};

use super::btree::{Layout, Tree, TreeSpec};
use super::bytes::{le_u32, le_u64, len64};
use super::container::Container;
use super::object::{self, TYPE_FUSION_MT, TYPE_FUSION_WBC};
use atlas_fs_core::error::{CorruptKind, Corruption, Error, Location, Result};
use atlas_fs_core::io::block::BlockSource;

/// `FUSION_TIER2_DEVICE_BYTE_ADDR`.
pub(crate) const TIER2_BYTE_ADDR: u64 = 0x4000_0000_0000_0000;
/// `FUSION_MT_DIRTY`: the main device holds newer data than the hard drive.
const MT_DIRTY: u32 = 1;
/// `FUSION_MT_TENANT`.
const MT_TENANT: u32 = 2;
/// Most middle-tree entries kept.
const MAX_MT_ENTRIES: usize = 1 << 22;

/// What a caller may choose when opening a Fusion container.
#[derive(Debug, Clone, Copy, Default)]
pub struct FusionOptions {
    /// Open although the write-back cache holds entries that were not yet
    /// written back to the hard drive. Blocks written since the last
    /// checkpoint of the cache may then read as their older contents.
    pub allow_unflushed_cache: bool,
}

/// A run of the second tier whose newer copy is on the main device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Remap {
    /// First block on the second device.
    pub start: u64,
    /// Blocks.
    pub len: u64,
    /// First block of the copy on the main device.
    pub main: u64,
}

/// The second device of a Fusion container.
pub(crate) struct Tier2 {
    pub source: Arc<dyn BlockSource>,
    /// The marker bit of a second-tier block address, in blocks.
    pub marker: u64,
    /// Blocks on the second device.
    pub blocks: u64,
    /// Set once the middle tree is read; second-tier reads before that are
    /// refused rather than risk stale bytes.
    pub overlay: OnceLock<Vec<Remap>>,
}

impl Tier2 {
    pub fn new(source: Arc<dyn BlockSource>, block_size: u32) -> Self {
        let size = u64::from(block_size).max(1);
        Self {
            marker: TIER2_BYTE_ADDR.checked_div(size).unwrap_or(u64::MAX).max(1),
            blocks: source.len().checked_div(size).unwrap_or(0),
            source,
            overlay: OnceLock::new(),
        }
    }
}

fn corrupt(structure: &'static str, kind: CorruptKind) -> Error {
    Error::Corrupt(Corruption::new(structure, Location::Unspecified, kind))
}

/// Reads the middle tree and the write-back cache state of `container` (a
/// Fusion container with its second device attached) and installs the
/// overlay on it.
pub(crate) fn finish(container: &Container, options: FusionOptions) -> Result<()> {
    let blocks = &container.blocks;
    let Some(tier2) = blocks.tier2.as_ref() else {
        return Ok(());
    };
    let sb = &container.superblock;
    let mut remaps: Vec<Remap> = Vec::new();
    if sb.fusion_mt_oid != 0 {
        let tree = Tree::open(
            blocks,
            TreeSpec {
                root: sb.fusion_mt_oid,
                root_oid: sb.fusion_mt_oid,
                headers: true,
                layout: Layout::Fixed { key: 8, value: 16 },
                subtype: TYPE_FUSION_MT,
                structure: "Fusion middle tree",
                omap: None,
            },
        )?;
        let mut cursor = tree.seek(Arc::clone(blocks), &mut |_| Ok(Ordering::Greater))?;
        while let Some((key, value)) = cursor.next()? {
            let (Some(key), Some(lba), Some(length), Some(flags)) = (
                le_u64(key, 0),
                le_u64(value, 0),
                le_u32(value, 8),
                le_u32(value, 12),
            ) else {
                return Err(corrupt(
                    "Fusion middle tree",
                    CorruptKind::Other("a record shorter than its layout"),
                ));
            };
            // The key is a second-tier address, with or without the marker.
            let start = key.checked_sub(tier2.marker).unwrap_or(key);
            let len = u64::from(length);
            let bad = |field: &'static str, value: u64| {
                corrupt(
                    "Fusion middle tree",
                    CorruptKind::InvalidValue { field, value },
                )
            };
            if len == 0 {
                return Err(bad("length", 0));
            }
            if start.checked_add(len).is_none_or(|end| end > tier2.blocks) {
                return Err(bad("second-tier block", start));
            }
            if lba
                .checked_add(len)
                .is_none_or(|end| end > blocks.block_count)
            {
                return Err(bad("main-device block", lba));
            }
            if remaps
                .last()
                .is_some_and(|p| p.start.saturating_add(p.len) > start)
            {
                return Err(bad("order of the entries", start));
            }
            if remaps.len() >= MAX_MT_ENTRIES {
                return Err(bad("entries", len64(remaps.len())));
            }
            // A clean cached copy equals the hard drive's; only a newer one
            // (dirty) or one the hard drive does not hold (tenant) matters.
            if flags & (MT_DIRTY | MT_TENANT) != 0 {
                remaps.push(Remap {
                    start,
                    len,
                    main: lba,
                });
            }
        }
    }
    check_write_back_cache(container, options)?;
    // Fails only when set twice, which `finish` does not do.
    let _ = tier2.overlay.set(remaps);
    Ok(())
}

/// Refuses a cache with entries that were not written back, unless the caller
/// allows it. The state is `fusion_wbc_phys_t`: the stable head and tail
/// offsets (bytes 56 and 64) are the same when nothing is pending.
fn check_write_back_cache(container: &Container, options: FusionOptions) -> Result<()> {
    let sb = &container.superblock;
    if sb.fusion_wbc_oid == 0 || options.allow_unflushed_cache {
        return Ok(());
    }
    let pending = Error::unsupported(
        "this Fusion Drive's write-back cache holds data that was not written back to the hard drive yet, which Disk Atlas does not read: start the Mac and shut it down cleanly, or open it and accept that recently written files may read as older versions",
    );
    let Some(mapping) = container.ephemeral(sb.fusion_wbc_oid) else {
        return Err(pending);
    };
    let block = container.blocks.block(mapping.paddr)?;
    object::verify(
        &block,
        mapping.paddr,
        "Fusion write-back cache",
        &[TYPE_FUSION_WBC],
        Some(sb.fusion_wbc_oid),
    )?;
    match (le_u64(&block, 56), le_u64(&block, 64)) {
        (Some(head), Some(tail)) if head == tail => Ok(()),
        _ => Err(pending),
    }
}

/// Which of two Fusion UUIDs is the main device's, from the highest bit: the
/// two must agree in everything but one bit, at the top of the first or of the
/// last byte (the reference does not say which end is the "highest"). `None`
/// when they differ otherwise. `Some(true)`: the first is the main device.
pub(crate) fn main_hint(a: &[u8; 16], b: &[u8; 16]) -> Option<bool> {
    let diff: Vec<u8> = a.iter().zip(b).map(|(x, y)| x ^ y).collect();
    let middle_equal = diff.get(1..15)?.iter().all(|d| *d == 0);
    let (first, last) = (*diff.first()?, *diff.get(15)?);
    if !middle_equal {
        return None;
    }
    // Exactly one end differs, and only in its top bit.
    match (first, last) {
        (0x80, 0) => Some(a.first()? & 0x80 != 0),
        (0, 0x80) => Some(a.get(15)? & 0x80 != 0),
        _ => None,
    }
}
