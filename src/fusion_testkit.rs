// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Julian A. Loy.
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Fusion pairs for tests and fuzz seeds, made from a built single-device
//! container (Y5 W1). Test code: it panics on misuse.
//!
//! [`make_fusion`] moves the data blocks of chosen file extents to a second
//! image, addresses them there with the Fusion marker, adds the middle tree
//! and write-back cache state the options ask for, and sets the Fusion fields
//! of every container superblock. The layout is from Apple's reference; no Mac
//! made it.

use super::btree::Layout;
use super::fusion::TIER2_BYTE_ADDR;
use super::object::{OBJ_EPHEMERAL, TYPE_FUSION_MT, TYPE_FUSION_WBC, seal};
use super::test_container::{BS, BuiltContainer, Image, NodeOpts, header, write_tree};

/// The write-back cache state's ephemeral oid.
pub const WBC_OID: u64 = 0x401;
/// The Fusion UUID without its highest bit.
pub const FUSION_UUID: [u8; 16] = *b"fusion-set-atlas";

/// A newer copy of second-tier blocks held on the main device.
pub struct CachedRun {
    /// First block on the second device.
    pub tier2_block: u64,
    /// The newer contents, a whole number of blocks.
    pub data: Vec<u8>,
    /// `fmv_flags`.
    pub flags: u32,
}

/// What the cache state of the pair says.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Wbc {
    /// No write-back cache object.
    None,
    /// One whose stable head and tail agree.
    Clean,
    /// One with entries not written back.
    Pending,
}

/// What to make.
pub struct FusionOpts {
    /// Extents of the container (`(first block, blocks)`, as the file's
    /// extent record has them) to move to the second device.
    pub moves: Vec<(u64, u64)>,
    /// Blocks of the second device that have a newer copy on the main one.
    pub cached: Vec<CachedRun>,
    /// The middle tree's keys carry the marker.
    pub key_marker: bool,
    /// The Fusion UUID's highest bit is in the first byte, not the last.
    pub high_bit_first: bool,
    pub wbc: Wbc,
}

impl Default for FusionOpts {
    fn default() -> Self {
        Self {
            moves: Vec::new(),
            cached: Vec::new(),
            key_marker: false,
            high_bit_first: false,
            wbc: Wbc::None,
        }
    }
}

/// The two devices.
pub struct FusionPair {
    pub main: Vec<u8>,
    pub tier2: Vec<u8>,
    /// Where each moved extent starts on the second device, in `moves` order.
    pub tier2_starts: Vec<u64>,
    /// The Fusion marker in blocks.
    pub marker: u64,
}

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_u64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

fn block_mut(image: &mut [u8], n: u64) -> &mut [u8] {
    let at = n as usize * BS;
    &mut image[at..at + BS]
}

/// Moves the extents, builds the cache state and sets the Fusion fields.
/// `built` must have been built with free blocks at the end
/// (`ContainerBuilder::free_blocks`): the cached copies and the middle tree
/// are written there.
pub fn make_fusion(built: &BuiltContainer, o: &FusionOpts) -> FusionPair {
    let marker = TIER2_BYTE_ADDR / BS as u64;
    let mut main = built.image.clone();
    let total = (main.len() / BS) as u64;
    let mut tier2: Vec<u8> = vec![0u8; BS]; // block 0: the superblock copy, below
    let mut tier2_starts = Vec::new();

    for &(first, count) in &o.moves {
        let start = (tier2.len() / BS) as u64;
        tier2_starts.push(start);
        let from = first as usize * BS;
        let len = count as usize * BS;
        tier2.extend_from_slice(&main[from..from + len]);
        main[from..from + len].fill(0xAA);
        // The extent record, found by its whole value, now says where it is.
        let want = extent_value(len as u64, first);
        let found: Vec<usize> = (0..total as usize)
            .filter(|b| {
                main[b * BS..(b + 1) * BS]
                    .windows(want.len())
                    .any(|w| w == want.as_slice())
            })
            .collect();
        assert_eq!(found.len(), 1, "the extent record of block {first}");
        let blk = &mut main[found[0] * BS..(found[0] + 1) * BS];
        let at = blk
            .windows(want.len())
            .position(|w| w == want.as_slice())
            .unwrap();
        let phys = marker | start;
        blk[at + 8..at + 16].copy_from_slice(&phys.to_le_bytes());
        blk[at + 16..at + 24].copy_from_slice(&phys.to_le_bytes());
        seal(blk);
    }

    // The tail of the container is free: the cached copies, the middle tree.
    let mut tail = total;
    let mut take = |n: u64| {
        tail -= n;
        tail
    };
    let mut mt_oid = 0u64;
    if !o.cached.is_empty() {
        let mut records: Vec<(u64, u64, u32, u32)> = Vec::new();
        for run in &o.cached {
            let n = (run.data.len() / BS) as u64;
            let lba = take(n);
            main[lba as usize * BS..(lba + n) as usize * BS].copy_from_slice(&run.data);
            records.push((run.tier2_block, lba, n as u32, run.flags));
        }
        records.sort_by_key(|r| r.0);
        let kv: Vec<(Vec<u8>, Vec<u8>)> = records
            .iter()
            .map(|&(t, lba, n, flags)| {
                let key = if o.key_marker { marker | t } else { t };
                let mut v = lba.to_le_bytes().to_vec();
                v.extend_from_slice(&n.to_le_bytes());
                v.extend_from_slice(&flags.to_le_bytes());
                (key.to_le_bytes().to_vec(), v)
            })
            .collect();
        // A root-only tree must sit at the block its own object id names.
        let root = take(1);
        let mut img = Image::default();
        for _ in 0..root {
            img.alloc();
        }
        let mut counter = 0;
        let written = write_tree(
            &mut img,
            &kv,
            NodeOpts {
                layout: Layout::Fixed { key: 8, value: 16 },
                per_node: 1024,
                subtype: TYPE_FUSION_MT,
                physical: true,
                headers: true,
                xid: built.xid,
            },
            &mut counter,
        );
        assert_eq!(written.root_paddr, root, "a single-node tree");
        let bytes = img.bytes();
        main[root as usize * BS..(root as usize + 1) * BS]
            .copy_from_slice(&bytes[root as usize * BS..(root as usize + 1) * BS]);
        mt_oid = root;
    }

    // The write-back cache state: an ephemeral object in the checkpoint data
    // area, listed in every checkpoint map.
    let wbc_oid = if o.wbc == Wbc::None { 0 } else { WBC_OID };
    if o.wbc != Wbc::None {
        let paddr = built.spaceman_paddr + 1;
        let mut b = vec![0u8; BS];
        header(
            &mut b,
            WBC_OID,
            built.xid,
            OBJ_EPHEMERAL | u32::from(TYPE_FUSION_WBC),
            0,
        );
        put_u64(&mut b, 32, 1); // version
        put_u64(&mut b, 56, 0); // stable head offset
        put_u64(&mut b, 64, if o.wbc == Wbc::Pending { 4096 } else { 0 });
        seal(&mut b);
        main[paddr as usize * BS..(paddr as usize + 1) * BS].copy_from_slice(&b);
        for &map in &built.checkpoint_maps {
            let m = block_mut(&mut main, map);
            let count = u32::from_le_bytes(m[36..40].try_into().unwrap());
            assert_eq!(count, 1);
            put_u32(m, 36, 2);
            let at = 40 + 40;
            put_u32(m, at, OBJ_EPHEMERAL | u32::from(TYPE_FUSION_WBC));
            put_u32(m, at + 8, BS as u32);
            put_u64(m, at + 24, WBC_OID);
            put_u64(m, at + 32, paddr);
            seal(m);
        }
    }

    // The Fusion fields of every container superblock; the second device's
    // copy has the highest bit of the UUID clear.
    let mut uuid = FUSION_UUID;
    let top = if o.high_bit_first { 0 } else { 15 };
    uuid[top] &= 0x7f;
    let mut main_uuid = uuid;
    main_uuid[top] |= 0x80;
    let set = |b: &mut [u8], uuid: &[u8; 16]| {
        let incompat = u64::from_le_bytes(b[64..72].try_into().unwrap());
        put_u64(b, 64, incompat | 0x100);
        b[1280..1296].copy_from_slice(uuid);
        put_u64(b, 1352, mt_oid);
        put_u64(b, 1360, wbc_oid);
        seal(b);
    };
    set(block_mut(&mut main, 0), &main_uuid);
    for &sb in &built.checkpoint_superblocks {
        set(block_mut(&mut main, sb), &main_uuid);
    }
    let mut zero = main[..BS].to_vec();
    set(&mut zero, &uuid);
    tier2[..BS].copy_from_slice(&zero);

    FusionPair {
        main,
        tier2,
        tier2_starts,
        marker,
    }
}

fn extent_value(len: u64, paddr: u64) -> Vec<u8> {
    crate::records::encode::extent_value(len, 0, paddr)
}
