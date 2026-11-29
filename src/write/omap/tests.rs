// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Tests of the object map writer.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::cmp::Ordering;

use super::*;
use crate::write::btree::tests::{BS, MemIo, Rng};
use crate::write::btree::{Config, PutMode, TreeWriter};

fn commit(io: &mut MemIo, omap: &mut OmapWriter) {
    let w = omap.flush(io).unwrap();
    io.apply(w);
    omap.end_transaction();
}

fn reader_lookup(io: &MemIo, paddr: u64, oid: u64, xid: u64) -> Option<(u64, u64)> {
    let top = io.blocks.keys().max().copied().unwrap_or(0) + 1;
    let mut image = vec![0u8; top as usize * BS];
    for (p, b) in &io.blocks {
        image[*p as usize * BS..(*p as usize + 1) * BS].copy_from_slice(b);
    }
    let blocks = crate::test_container::Built::blocks_over(image);
    let omap = crate::omap::Omap::open(&blocks, paddr).unwrap();
    omap.lookup(&blocks, oid, xid).unwrap().map(|m| (m.paddr, m.xid))
}

fn at(omap: &mut OmapWriter, io: &mut MemIo, oid: u64, xid: u64) -> Option<(u64, u64)> {
    omap.lookup(io, oid, xid).unwrap().map(|m| (m.paddr, m.xid))
}

#[test]
fn a_changed_object_replaces_its_mapping_and_frees_its_block() {
    let mut io = MemIo::new();
    let mut omap = OmapWriter::create(&mut io, 0).unwrap();
    commit(&mut io, &mut omap);
    io.next_transaction();
    let (a, b) = (io.alloc().unwrap(), io.alloc().unwrap());
    omap.remap(&mut io, 40, a).unwrap();
    omap.remap(&mut io, 41, b).unwrap();
    commit(&mut io, &mut omap);
    io.next_transaction();
    // The next transaction changes 40: one entry, the old block queued.
    let x = io.xid;
    let c = io.alloc().unwrap();
    omap.remap(&mut io, 40, c).unwrap();
    assert!(io.queued.contains(&a));
    assert_eq!(omap.entry_count(), 2);
    assert_eq!(at(&mut omap, &mut io, 40, x), Some((c, x)));
    assert_eq!(at(&mut omap, &mut io, 40, x - 1), None);
    // Changed again in the same transaction: the first new block goes straight back.
    let d = io.alloc().unwrap();
    omap.remap(&mut io, 40, d).unwrap();
    assert!(io.released.contains(&c));
    assert_eq!(omap.entry_count(), 2);
    commit(&mut io, &mut omap);
    omap.check(&mut io).unwrap();
    assert_eq!(reader_lookup(&io, omap.paddr(), 40, x), Some((d, x)));
    assert_eq!(reader_lookup(&io, omap.paddr(), 41, x), Some((b, x - 1)));
    assert_eq!(reader_lookup(&io, omap.paddr(), 42, x), None);
}

#[test]
fn a_snapshot_keeps_the_mappings_it_reaches() {
    let mut io = MemIo::new();
    io.xid = 3;
    let mut omap = OmapWriter::create(&mut io, 0).unwrap();
    let (a, b) = (io.alloc().unwrap(), io.alloc().unwrap());
    omap.remap(&mut io, 10, a).unwrap();
    omap.remap(&mut io, 11, b).unwrap();
    commit(&mut io, &mut omap);
    // A snapshot was taken at xid 5 (by macOS; we never take one).
    omap.newest_snap = 5;
    io.next_transaction();
    io.xid = 6;
    let c = io.alloc().unwrap();
    omap.remap(&mut io, 10, c).unwrap();
    assert!(!io.queued.contains(&a), "block a is the snapshot's");
    assert_eq!(at(&mut omap, &mut io, 10, 5), Some((a, 3)));
    assert_eq!(at(&mut omap, &mut io, 10, 6), Some((c, 6)));
    commit(&mut io, &mut omap);
    io.next_transaction();
    // Changed again after the snapshot: the xid-6 entry is nobody's, so it goes.
    io.xid = 7;
    let d = io.alloc().unwrap();
    omap.remap(&mut io, 10, d).unwrap();
    assert!(io.queued.contains(&c));
    assert_eq!(omap.entry_count(), 3, "(10,3) (10,7) (11,3)");
    commit(&mut io, &mut omap);
    io.next_transaction();
    // Deleting 10: the newest entry goes, a tombstone hides the one the snapshot keeps.
    io.xid = 8;
    omap.unmap(&mut io, 10).unwrap();
    assert!(io.queued.contains(&d));
    assert_eq!(at(&mut omap, &mut io, 10, 8), None);
    assert_eq!(at(&mut omap, &mut io, 10, 5), Some((a, 3)));
    // Deleting 11, whose only entry the snapshot reaches: kept, tombstoned.
    omap.unmap(&mut io, 11).unwrap();
    assert!(io.queued.contains(&d));
    assert_eq!(at(&mut omap, &mut io, 11, 8), None);
    assert_eq!(at(&mut omap, &mut io, 11, 5), Some((b, 3)));
    commit(&mut io, &mut omap);
    omap.check(&mut io).unwrap();
    // The reader resolves the same way.
    for (oid, xid) in [(10, 5), (10, 8), (11, 5), (11, 8), (12, 8)] {
        assert_eq!(
            reader_lookup(&io, omap.paddr(), oid, xid),
            at(&mut omap, &mut io, oid, xid),
            "oid {oid} at {xid}"
        );
    }
    // Recreating a deleted object works and hides nothing wrong.
    io.next_transaction();
    io.xid = 9;
    let e = io.alloc().unwrap();
    omap.remap(&mut io, 10, e).unwrap();
    assert_eq!(at(&mut omap, &mut io, 10, 9), Some((e, 9)));
    // The snapshot still sees what it saw.
    assert_eq!(at(&mut omap, &mut io, 10, 5), Some((a, 3)));
}

#[test]
fn without_a_snapshot_a_deleted_object_leaves_nothing() {
    let mut io = MemIo::new();
    let mut omap = OmapWriter::create(&mut io, 0).unwrap();
    let a = io.alloc().unwrap();
    omap.remap(&mut io, 7, a).unwrap();
    commit(&mut io, &mut omap);
    io.next_transaction();
    omap.unmap(&mut io, 7).unwrap();
    assert!(io.queued.contains(&a));
    assert_eq!(omap.entry_count(), 0);
    // Mapped and unmapped in one transaction: the block goes straight back.
    let b = io.alloc().unwrap();
    omap.remap(&mut io, 8, b).unwrap();
    omap.unmap(&mut io, 8).unwrap();
    assert!(io.released.contains(&b));
    assert_eq!(omap.entry_count(), 0);
    // Unmapping what is not there is a no-op.
    omap.unmap(&mut io, 99).unwrap();
}

#[test]
fn many_objects_over_many_transactions_match_a_model() {
    let mut io = MemIo::new();
    io.xid = 4;
    let mut omap = OmapWriter::create(&mut io, 0).unwrap();
    let mut rng = Rng(77);
    // The model: for each oid, its history of (xid, paddr or deleted).
    let mut model: std::collections::BTreeMap<u64, Vec<(u64, Option<u64>)>> = Default::default();
    for tx in 0..30u64 {
        if tx == 12 {
            omap.newest_snap = io.xid - 1;
        }
        let snap = omap.newest_snap;
        for _ in 0..200 {
            let oid = 1000 + rng.next() % 400;
            let hist = model.entry(oid).or_default();
            let live = matches!(hist.last(), Some((_, Some(_))));
            if live && rng.next() % 4 == 0 {
                omap.unmap(&mut io, oid).unwrap();
                // The model of the rule: the newest entry goes unless the
                // snapshot reaches it; then a tombstone covers what remains.
                let (x, _) = *hist.last().unwrap();
                if x == io.xid || x > snap {
                    hist.pop();
                }
                if !hist.is_empty() {
                    hist.push((io.xid, None));
                } else if x <= snap {
                    unreachable!();
                }
            } else {
                let p = io.alloc().unwrap();
                omap.remap(&mut io, oid, p).unwrap();
                match hist.last().copied() {
                    Some((x, _)) if x == io.xid => {
                        hist.pop();
                    }
                    Some((x, _)) if x > snap => {
                        hist.pop();
                    }
                    _ => {}
                }
                hist.push((io.xid, Some(p)));
            }
        }
        commit(&mut io, &mut omap);
        omap.check(&mut io).unwrap();
        // Every oid resolves, at every xid since the start, as the model says.
        for (oid, hist) in &model {
            for xid in [io.xid - 1, io.xid - 3, snap.max(1)] {
                let want = hist
                    .iter()
                    .rev()
                    .find(|(x, _)| *x <= xid)
                    .and_then(|(x, p)| p.map(|p| (p, *x)));
                assert_eq!(at(&mut omap, &mut io, *oid, xid), want, "oid {oid} at {xid}");
            }
        }
        io.next_transaction();
    }
    // The reader agrees on a sample.
    let last = io.xid - 1;
    for oid in [1000u64, 1101, 1250, 1399] {
        assert_eq!(
            reader_lookup(&io, omap.paddr(), oid, last),
            at(&mut omap, &mut io, oid, last)
        );
    }
}

fn fs_config() -> Config {
    Config {
        layout: Layout::Variable,
        virtual_tree: true,
        storage: 0,
        subtype: object::TYPE_FSTREE,
        cmp: Arc::new(|a: &[u8], b: &[u8]| a.cmp(b)),
        structure: "test fs tree",
    }
}

#[test]
fn a_virtual_tree_over_the_object_map_round_trips_through_the_reader() {
    let mut io = MemIo::new();
    let mut omap = OmapWriter::create(&mut io, 0).unwrap();
    let mut tree = {
        let mut ctx = Ctx { io: &mut io, map: Some(&mut omap) };
        TreeWriter::create(&mut ctx, fs_config(), 0x4).unwrap()
    };
    let mut rng = Rng(3);
    let mut want = std::collections::BTreeMap::new();
    for tx in 0..5u64 {
        for _ in 0..500 {
            let k = format!("name-{:04}", rng.next() % 900).into_bytes();
            let mut ctx = Ctx { io: &mut io, map: Some(&mut omap) };
            if rng.next() % 3 == 0 {
                tree.remove(&mut ctx, &k).unwrap();
                want.remove(&k);
            } else {
                let v = vec![(tx & 0xFF) as u8; (rng.next() % 300) as usize];
                tree.put(&mut ctx, &k, Some(&v), PutMode::Upsert).unwrap();
                want.insert(k, v);
            }
        }
        {
            let mut ctx = Ctx { io: &mut io, map: Some(&mut omap) };
            tree.check(&mut ctx).unwrap();
        }
        let w = tree.flush(&io).unwrap();
        io.apply(w);
        tree.end_transaction();
        commit(&mut io, &mut omap);
        omap.check(&mut io).unwrap();
        // Each tree node has one mapping; nothing else is mapped.
        assert_eq!(omap.entry_count(), tree.node_count());
        // The reader walks the virtual tree through the omap.
        let top = io.blocks.keys().max().copied().unwrap() + 1;
        let mut image = vec![0u8; top as usize * BS];
        for (p, b) in &io.blocks {
            image[*p as usize * BS..(*p as usize + 1) * BS].copy_from_slice(b);
        }
        let blocks = crate::test_container::Built::blocks_over(image);
        let ro = Arc::new(crate::omap::Omap::open(&blocks, omap.paddr()).unwrap());
        let xid = io.xid;
        let root_paddr = ro.lookup(&blocks, tree.root_id(), xid).unwrap().unwrap().paddr;
        let rt = crate::btree::Tree::open(
            &blocks,
            crate::btree::TreeSpec {
                root: root_paddr,
                root_oid: tree.root_id(),
                headers: true,
                layout: Layout::Variable,
                subtype: object::TYPE_FSTREE,
                structure: "test fs tree",
                omap: Some((ro, xid)),
            },
        )
        .unwrap();
        let mut cursor = rt
            .seek(Arc::clone(&blocks), &mut |_| Ok(Ordering::Greater))
            .unwrap();
        let mut got = Vec::new();
        while let Some((k, v)) = cursor.next().unwrap() {
            got.push((k.to_vec(), v.to_vec()));
        }
        let exp: Vec<_> = want.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        assert_eq!(got, exp, "transaction {tx}");
        io.next_transaction();
    }
}
