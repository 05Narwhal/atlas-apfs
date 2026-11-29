// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Tests of the B-tree writer on an in-memory block store.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::collections::{BTreeSet, HashMap};

use super::*;
use crate::object::OBJ_PHYSICAL;

pub(crate) const BS: usize = 4096;

/// An in-memory container: blocks, a bump allocator, the freed list.
pub(crate) struct MemIo {
    pub blocks: HashMap<u64, Vec<u8>>,
    pub next: u64,
    pub xid: u64,
    pub oid: u64,
    /// Blocks allocated in this transaction.
    pub fresh: BTreeSet<u64>,
    /// Blocks queued as free (committed blocks the new state stopped using).
    pub queued: Vec<u64>,
    /// Blocks freed at once (allocated in this transaction).
    pub released: Vec<u64>,
    /// Every block ever written by `apply`.
    pub written: Vec<u64>,
}

impl MemIo {
    pub fn new() -> Self {
        Self {
            blocks: HashMap::new(),
            next: 100,
            xid: 2,
            oid: 1000,
            fresh: BTreeSet::new(),
            queued: Vec::new(),
            released: Vec::new(),
            written: Vec::new(),
        }
    }

    /// Writes a flush's blocks and starts the next transaction.
    pub fn apply(&mut self, writes: Vec<BlockWrite>) {
        for w in writes {
            assert!(self.fresh.contains(&w.paddr), "wrote a committed block {}", w.paddr);
            self.written.push(w.paddr);
            self.blocks.insert(w.paddr, w.data);
        }
    }

    pub fn next_transaction(&mut self) {
        self.xid += 1;
        self.fresh.clear();
        self.queued.clear();
        self.released.clear();
    }
}

impl BlockIo for MemIo {
    fn block_size(&self) -> usize {
        BS
    }
    fn xid(&self) -> u64 {
        self.xid
    }
    fn read(&mut self, paddr: u64) -> Result<Vec<u8>> {
        self.blocks
            .get(&paddr)
            .cloned()
            .ok_or(Error::OutOfBounds { offset: paddr, len: 1, size: 0 })
    }
    fn alloc(&mut self) -> Result<u64> {
        self.next += 1;
        self.fresh.insert(self.next);
        Ok(self.next)
    }
    fn free(&mut self, paddr: u64) -> Result<()> {
        if self.fresh.remove(&paddr) {
            self.released.push(paddr);
            self.blocks.remove(&paddr);
        } else {
            self.queued.push(paddr);
        }
        Ok(())
    }
    fn new_oid(&mut self) -> Result<u64> {
        self.oid += 1;
        Ok(self.oid)
    }
}

/// A plain oid -> paddr map for the virtual-tree tests.
#[derive(Default)]
pub(crate) struct MemMap {
    pub map: HashMap<u64, u64>,
}

impl VirtualMap for MemMap {
    fn resolve(&mut self, _io: &mut dyn BlockIo, oid: u64) -> Result<u64> {
        self.map.get(&oid).copied().ok_or(Error::NotFound { node: oid })
    }
    fn remap(&mut self, io: &mut dyn BlockIo, oid: u64, paddr: u64) -> Result<()> {
        if let Some(old) = self.map.insert(oid, paddr) {
            io.free(old)?;
        }
        Ok(())
    }
    fn unmap(&mut self, io: &mut dyn BlockIo, oid: u64) -> Result<()> {
        if let Some(old) = self.map.remove(&oid) {
            io.free(old)?;
        }
        Ok(())
    }
}

pub(crate) fn u64_pair_cmp() -> KeyCmp {
    Arc::new(|a: &[u8], b: &[u8]| {
        let k = |x: &[u8]| (le_u64(x, 0).unwrap_or(0), le_u64(x, 8).unwrap_or(0));
        k(a).cmp(&k(b))
    })
}

pub(crate) fn omap_config() -> Config {
    Config {
        layout: Layout::Fixed { key: 16, value: 16 },
        virtual_tree: false,
        storage: OBJ_PHYSICAL,
        subtype: object::TYPE_OMAP_TREE,
        cmp: u64_pair_cmp(),
        structure: "test tree",
    }
}

pub(crate) fn key(a: u64, b: u64) -> Vec<u8> {
    let mut k = a.to_le_bytes().to_vec();
    k.extend_from_slice(&b.to_le_bytes());
    k
}

fn val(n: u64) -> Vec<u8> {
    key(n, n ^ 0x5555)
}

/// A tiny deterministic generator.
pub(crate) struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn commit(io: &mut MemIo, tree: &mut TreeWriter) {
    let w = tree.flush(io).unwrap();
    io.apply(w);
    tree.end_transaction();
    io.next_transaction();
}

fn contents(io: &mut MemIo, tree: &mut TreeWriter) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut ctx = Ctx { io, map: None };
    let mut out = Vec::new();
    tree.scan(
        &mut ctx,
        &mut |_| Ordering::Greater,
        &mut |r| {
            out.push((r.key.clone(), r.val.clone().unwrap_or_default()));
            Ok(true)
        },
    )
    .unwrap();
    out
}

#[test]
fn inserts_split_and_keep_order() {
    let mut io = MemIo::new();
    let mut tree = {
        let mut ctx = Ctx { io: &mut io, map: None };
        TreeWriter::create(&mut ctx, omap_config(), BTREE_PHYSICAL | 0x4).unwrap()
    };
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut want = std::collections::BTreeMap::new();
    for _ in 0..3000 {
        let k = rng.next() % 100_000;
        let mut ctx = Ctx { io: &mut io, map: None };
        let r = tree.put(&mut ctx, &key(k, 1), Some(&val(k)), PutMode::Insert);
        assert_eq!(r.is_ok(), want.insert(k, ()).is_none());
    }
    {
        let mut ctx = Ctx { io: &mut io, map: None };
        tree.check(&mut ctx).unwrap();
    }
    assert_eq!(tree.key_count(), want.len() as u64);
    assert!(tree.node_count() > 20);
    let got = contents(&mut io, &mut tree);
    let keys: Vec<u64> = got.iter().map(|(k, _)| le_u64(k, 0).unwrap()).collect();
    assert_eq!(keys, want.keys().copied().collect::<Vec<_>>());
    commit(&mut io, &mut tree);
}
