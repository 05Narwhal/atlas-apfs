// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The checker's file-system record checks (design `y3-apfs-write.md` §9.1):
//! directory records and the inodes they name, link and child counts, name
//! hashes, data stream sizes against their extents, extent references
//! against the file extents that use them, and the volume's counters.
//!
//! A pure function over the records of one volume: the caller walks the
//! trees, this judges what they hold.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing
)]

use std::collections::{BTreeMap, HashMap};

use crate::bytes::{le_u16, le_u32, le_u64};
use crate::records::{OBJ_ID_MASK, drec_name, name_text};
use crate::write::files::ExtRef;
use crate::write::hash;
use crate::write::recs::{
    I_BSD, Ino, S_IFDIR, S_IFLNK, S_IFMT, S_IFREG, T_DIR_REC, T_DSTREAM_ID, T_FILE_EXTENT, T_INODE,
    T_XATTR,
};

/// Offsets in the volume superblock.
const SB_INCOMPAT: usize = 56;
const SB_NUM_FILES: usize = 184;
const SB_NUM_DIRS: usize = 192;
const SB_NUM_SYMLINKS: usize = 200;
const SB_NUM_OTHER: usize = 208;
const ROOT_ID: u64 = 2;
/// Ids below this belong to the file system itself (the root, the private folder).
const FIRST_USER_ID: u64 = 16;
const XATTR_DATA_STREAM: u16 = 0x1;

/// What the records say about one stream's extents.
#[derive(Default)]
struct Stream {
    /// Bytes of the extents that hold data.
    mapped: u64,
    /// End of the last extent, in bytes.
    end: u64,
}

/// Checks the records of one volume; each problem is pushed onto `errors`.
/// `fs` are the file-system tree's leaf records in key order, `extrefs` the
/// extent reference tree's. `snapshots`: the volume has snapshots, whose
/// blocks the live tree does not account for (the extent counts are then
/// not judged).
pub(crate) fn check_records(
    sb: &[u8],
    fs: &[(Vec<u8>, Vec<u8>)],
    extrefs: &[(Vec<u8>, Vec<u8>)],
    block_size: u64,
    snapshots: bool,
    errors: &mut Vec<String>,
) {
    let mut err = |s: String| {
        if errors.len() < 200 {
            errors.push(s);
        }
    };
    let flags = le_u64(sb, SB_INCOMPAT).unwrap_or(0);
    let hashed = flags & 0x9 != 0;
    let fold = flags & 0x1 != 0;

    let mut inodes: BTreeMap<u64, Ino> = BTreeMap::new();
    // (parent, file id, DT type) of every directory record.
    let mut drecs: Vec<(u64, u64, u16)> = Vec::new();
    let mut streams: HashMap<u64, Stream> = HashMap::new();
    let mut stream_records: HashMap<u64, u32> = HashMap::new();
    let mut xattr_streams: Vec<(u64, u64)> = Vec::new();
    let mut runs: Vec<(u64, u64)> = Vec::new();
    let mut last_end: HashMap<u64, u64> = HashMap::new();

    for (k, v) in fs {
        let w = le_u64(k, 0).unwrap_or(0);
        let (id, ty) = (w & OBJ_ID_MASK, (w >> 60) as u8);
        match ty {
            T_INODE => match Ino::parse(v) {
                Ok(i) => {
                    inodes.insert(id, i);
                }
                Err(e) => err(format!("inode {id}: {e}")),
            },
            T_DIR_REC => {
                let name = drec_name(k, hashed).map(name_text).unwrap_or_default();
                if hashed {
                    let stored = le_u32(k, 8).unwrap_or(0);
                    if stored != hash::len_and_hash(&name, fold) {
                        err(format!(
                            "directory record {name:?} in {id}: the name hash is {:#x}, it should be {:#x}",
                            stored >> 10,
                            hash::len_and_hash(&name, fold) >> 10
                        ));
                    }
                }
                let target = le_u64(v, 0).unwrap_or(0);
                drecs.push((id, target, le_u16(v, 16).unwrap_or(0) & 0xF));
            }
            T_FILE_EXTENT => {
                let logical = le_u64(k, 8).unwrap_or(0);
                let word = le_u64(v, 0).unwrap_or(0);
                let (len, paddr) = (word & 0x00FF_FFFF_FFFF_FFFF, le_u64(v, 8).unwrap_or(0));
                let s = streams.entry(id).or_default();
                if len == 0 || len % block_size != 0 {
                    err(format!(
                        "stream {id}: an extent of {len} bytes at {logical}"
                    ));
                }
                if logical < last_end.get(&id).copied().unwrap_or(0) {
                    err(format!("stream {id}: extents overlap at {logical}"));
                }
                last_end.insert(id, logical + len);
                s.end = logical + len;
                if paddr != 0 {
                    s.mapped += len;
                    runs.push((paddr, len / block_size));
                }
            }
            T_XATTR => {
                if le_u16(v, 0).unwrap_or(0) & XATTR_DATA_STREAM != 0
                    && let Some(sid) = le_u64(v, 4)
                {
                    xattr_streams.push((id, sid));
                }
            }
            T_DSTREAM_ID => {
                stream_records.insert(id, le_u32(v, 0).unwrap_or(0));
            }
            _ => {}
        }
    }

    // Directory records against inodes.
    let mut children: HashMap<u64, i64> = HashMap::new();
    let mut names: HashMap<u64, i64> = HashMap::new();
    for &(parent, target, dt) in &drecs {
        *children.entry(parent).or_default() += 1;
        *names.entry(target).or_default() += 1;
        match inodes.get(&target) {
            None => err(format!(
                "a directory record in {parent} names inode {target}, which does not exist"
            )),
            Some(i) => {
                let want = match i.mode() & S_IFMT {
                    S_IFDIR => 4,
                    S_IFREG => 8,
                    S_IFLNK => 10,
                    _ => dt,
                };
                if dt != want {
                    err(format!(
                        "inode {target}: its directory record says type {dt}, its mode says {want}"
                    ));
                }
                if i.nchildren() <= 1 && i.parent() != parent && !i.is_dir()
                    || i.is_dir() && i.parent() != parent
                {
                    err(format!(
                        "inode {target}: its parent is {}, its directory record is in {parent}",
                        i.parent()
                    ));
                }
            }
        }
        // Folder 1 is the volume's own parent of the root and the private folder: no inode.
        if parent != 1 && !inodes.contains_key(&parent) {
            err(format!(
                "a directory record is in {parent}, which does not exist"
            ));
        }
    }

    let (mut files, mut dirs, mut links, mut other) = (0u64, 0u64, 0u64, 0u64);
    for (&id, i) in &inodes {
        if id >= FIRST_USER_ID {
            match i.mode() & S_IFMT {
                S_IFDIR => dirs += 1,
                S_IFREG => files += 1,
                S_IFLNK => links += 1,
                _ => other += 1,
            }
        }
        if i.is_dir() {
            let have = children.get(&id).copied().unwrap_or(0);
            if i64::from(i.nchildren()) != have {
                err(format!(
                    "folder {id}: nchildren is {}, it holds {have}",
                    i.nchildren()
                ));
            }
        } else if i.nchildren() <= 1 {
            let have = names.get(&id).copied().unwrap_or(0);
            if id >= FIRST_USER_ID && have != 1 {
                err(format!(
                    "inode {id}: {have} directory records name it, nlink is 1"
                ));
            }
        }
        if id >= FIRST_USER_ID && id != ROOT_ID && !names.contains_key(&id) && i.nchildren() <= 1 {
            err(format!("inode {id} is in no folder"));
        }
        // Data streams.
        if i.is_file() || i.mode() & S_IFMT == S_IFLNK {
            let own = streams.get(&i.private_id());
            match (i.dstream(), own) {
                (Some((size, alloc)), Some(s)) => {
                    if alloc != s.mapped {
                        err(format!(
                            "inode {id}: its stream says {alloc} bytes are allocated, its extents hold {}",
                            s.mapped
                        ));
                    }
                    if size > s.end {
                        err(format!(
                            "inode {id}: its size {size} is past its last extent at {}",
                            s.end
                        ));
                    }
                    if stream_records.get(&i.private_id()).copied().unwrap_or(0) == 0 {
                        err(format!("inode {id}: its data stream has no stream record"));
                    }
                }
                (Some((size, _)), None) if size > 0 => {
                    err(format!("inode {id}: a size of {size} and no extents"));
                }
                (None, Some(_)) => err(format!("inode {id}: extents and no data stream")),
                _ => {}
            }
            let _ = I_BSD;
        }
    }
    for (at, have, what) in [
        (SB_NUM_FILES, files, "files"),
        (SB_NUM_DIRS, dirs, "folders"),
        (SB_NUM_SYMLINKS, links, "symbolic links"),
        (SB_NUM_OTHER, other, "other items"),
    ] {
        let said = le_u64(sb, at).unwrap_or(0);
        if said != have {
            err(format!(
                "the volume says it has {said} {what}, the records hold {have}"
            ));
        }
    }

    // Extent references against the extents that use them.
    if snapshots {
        return;
    }
    for (sid_owner, sid) in xattr_streams {
        if !streams.contains_key(&sid) {
            err(format!(
                "inode {sid_owner}: a stream attribute with no extents"
            ));
        }
    }
    let cover = coverage(&runs);
    let mut recs: Vec<ExtRef> = Vec::new();
    for (k, v) in extrefs {
        match ExtRef::parse(k, v) {
            Ok(r) => recs.push(r),
            Err(e) => err(format!("extent reference: {e}")),
        }
    }
    let mut covered_by_records = 0u64;
    for r in &recs {
        covered_by_records += r.len;
        let mut at = r.start;
        for &(s, e, n) in cover.iter().skip_while(|c| c.1 <= r.start) {
            if s >= r.end() {
                break;
            }
            if s > at {
                err(format!(
                    "extent reference {}..{}: blocks {at}..{s} have no file extent",
                    r.start,
                    r.end()
                ));
            }
            if i64::from(n) != i64::from(r.refcnt) {
                err(format!(
                    "extent reference {}..{}: it counts {} references, {n} extents use blocks {s}..{e}",
                    r.start,
                    r.end(),
                    r.refcnt
                ));
                break;
            }
            at = e.min(r.end());
        }
        if at < r.end() {
            err(format!(
                "extent reference {}..{}: blocks {at}.. have no file extent",
                r.start,
                r.end()
            ));
        }
    }
    let used: u64 = cover.iter().map(|c| c.1 - c.0).sum();
    if used != covered_by_records {
        err(format!(
            "file extents cover {used} blocks, the extent references {covered_by_records}"
        ));
    }
}

/// The disjoint block ranges the runs cover, each with how many runs cover it.
fn coverage(runs: &[(u64, u64)]) -> Vec<(u64, u64, u32)> {
    let mut ev: Vec<(u64, i32)> = Vec::with_capacity(runs.len() * 2);
    for &(s, n) in runs {
        ev.push((s, 1));
        ev.push((s + n, -1));
    }
    ev.sort_unstable();
    let mut out = Vec::new();
    let (mut depth, mut from) = (0i32, 0u64);
    let mut i = 0;
    while i < ev.len() {
        let at = ev[i].0;
        if depth > 0 && at > from {
            out.push((from, at, depth as u32));
        }
        while i < ev.len() && ev[i].0 == at {
            depth += ev[i].1;
            i += 1;
        }
        from = at;
    }
    out
}
