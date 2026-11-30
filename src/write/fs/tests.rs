// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The volume operations on the `mkapfs` fixture.
#![allow(clippy::print_stdout)]

use super::*;
use crate::write::testkit::Sparse;
use crate::write::tx::ContainerWriter;

const NOW: u64 = 1_700_000_000_000_000_000;

#[test]
#[ignore = "prints the fixture's records"]
fn dump_the_fixture() {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t).unwrap();
    w.operate(1026, NOW, |op| {
        op.fs_scan(&[0; 8], &mut |r| {
            println!(
                "{:02x?}\n   -> {:02x?}",
                r.key,
                r.val.as_deref().unwrap_or(&[])
            );
            Ok(ControlFlow::Continue(()))
        })?;
        for (name, at) in [
            ("alloc_count", SB_ALLOC_COUNT),
            ("next_obj_id", SB_NEXT_OBJ_ID),
            ("files", SB_NUM_FILES),
            ("dirs", SB_NUM_DIRS),
            ("symlinks", SB_NUM_SYMLINKS),
            ("other", SB_NUM_OTHER),
            ("alloced", SB_BLOCKS_ALLOCED),
            ("freed", SB_BLOCKS_FREED),
        ] {
            println!("{name} = {}", op.sb_get(at));
        }
        println!("mod_by: {:02x?}", &op.vol.sb[272..272 + 48 * 3]);
        Ok(())
    })
    .unwrap();
}

use atlas_fs_core::fs::{FileSystem, VolumeState};

/// The reader's view of the volume after the writes: its file system.
fn reader_fs(t: &Arc<Sparse>) -> Arc<dyn FileSystem> {
    for v in crate::mount(t.clone()).unwrap() {
        if let VolumeState::Ready(fs) = v.state {
            return fs;
        }
    }
    panic!("no volume");
}

fn checked(t: &Arc<Sparse>) {
    let r = crate::check::check(t.clone()).unwrap();
    assert!(r.is_clean(), "{:?}", r.errors);
}

pub(crate) fn out_dir() -> std::path::PathBuf {
    let d = std::path::PathBuf::from(r"X:\disk-atlas-testing\y3-a");
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn folders_are_created_and_read_back() {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    let mut ids = Vec::new();
    for name in ["Docs", "docs2", "Caf\u{e9}"] {
        let id = w
            .operate(1026, NOW, |op| {
                op.create_dir(NodeId(ROOT_ID), name, None, &NewTimes::default())
            })
            .unwrap();
        ids.push(id);
    }
    let sub = w
        .operate(1026, NOW, |op| {
            op.create_dir(ids[0], "inner", None, &NewTimes::default())
        })
        .unwrap();
    assert_eq!(w.commit(false).unwrap(), Some(2));
    checked(&t);
    let fs = reader_fs(&t);
    assert_eq!(fs.lookup(NodeId(ROOT_ID), "docs").unwrap(), Some(ids[0]));
    assert_eq!(fs.lookup(NodeId(ROOT_ID), "docs2").unwrap(), Some(ids[1]));
    assert_eq!(fs.lookup(ids[0], "inner").unwrap(), Some(sub));
    let e = w.operate(1026, NOW, |op| {
        op.create_dir(NodeId(ROOT_ID), "DOCS", None, &NewTimes::default())
    });
    assert!(matches!(e, Err(Error::AlreadyExists { .. })), "{e:?}");
    // The duplicate failed before any change: the writer still commits nothing.
    assert_eq!(w.commit(false).unwrap(), None);
}

#[test]
#[ignore = "needs apfsck in WSL"]
fn real_folders() {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    for name in ["Docs", "docs2", "Caf\u{e9}", "A", "B"] {
        w.operate(1026, NOW, |op| {
            op.create_dir(NodeId(ROOT_ID), name, None, &NewTimes::default())
        })
        .unwrap();
    }
    w.commit(false).unwrap();
    let p = out_dir().join("a4-folders.img");
    t.dump(&p).unwrap();
    assert_eq!(crate::write::testkit::apfsck(&p), "");
}

#[test]
#[ignore = "needs apfsck in WSL"]
fn real_oracle_notices_wrong_counters_and_hashes() {
    // A control: the checker must complain when a counter or a hash is wrong,
    // or its silence on the other tests means nothing.
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    w.operate(1026, NOW, |op| {
        op.create_dir(NodeId(ROOT_ID), "A", None, &NewTimes::default())?;
        op.sb_add(SB_NUM_DIRS, 5);
        Ok(())
    })
    .unwrap();
    w.commit(false).unwrap();
    let p = out_dir().join("a4-wrong-count.img");
    t.dump(&p).unwrap();
    let out = crate::write::testkit::apfsck(&p);
    assert!(
        !out.is_empty(),
        "apfsck did not notice a wrong directory count"
    );
    println!("{out}");

    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    w.operate(1026, NOW, |op| {
        // A name whose hash was made without the fold the volume needs.
        let k = {
            let mut k = hash::drec_key(ROOT_ID, "Upper", op.vol.rules);
            let wrong = hash::len_and_hash("Upper", false);
            k[8..12].copy_from_slice(&wrong.to_le_bytes());
            k
        };
        op.fs_put(&k, &drec_value(3, NOW, DT_DIR), PutMode::Insert)
    })
    .unwrap();
    w.commit(false).unwrap();
    let p = out_dir().join("a4-wrong-hash.img");
    t.dump(&p).unwrap();
    assert!(!crate::write::testkit::apfsck(&p).is_empty());
}
