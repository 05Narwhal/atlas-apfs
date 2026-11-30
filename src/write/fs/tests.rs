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

use atlas_fs_core::fs::Stream;

/// A file's bytes as the reader sees them.
fn read_all(fs: &Arc<dyn FileSystem>, node: NodeId) -> Vec<u8> {
    let src = fs.open(node, Stream::Data).unwrap();
    let mut buf = vec![0u8; src.len() as usize];
    src.read_at(0, &mut buf).unwrap();
    buf
}

/// Deterministic bytes that differ per block.
fn pattern(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| {
            (i as u8)
                .wrapping_mul(31)
                .wrapping_add((i >> 12) as u8)
                .wrapping_add(seed)
        })
        .collect()
}

fn put(w: &mut ContainerWriter, parent: NodeId, name: &str, data: &[u8]) -> Result<NodeId> {
    w.operate(1026, NOW, |op| {
        op.create_file(
            parent,
            name,
            &mut &data[..],
            data.len() as u64,
            &NewTimes::default(),
            None,
            &mut |_| ControlFlow::Continue(()),
        )
    })
}

fn mkdir(w: &mut ContainerWriter, parent: NodeId, name: &str) -> Result<NodeId> {
    w.operate(1026, NOW, |op| {
        op.create_dir(parent, name, None, &NewTimes::default())
    })
}

#[test]
fn files_are_created_read_back_overwritten_renamed_and_removed() {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    let free0 = w.free_blocks();
    let root = NodeId(ROOT_ID);
    let sizes = [0usize, 1, 4095, 4096, 4097, 100_000, 3 << 20];
    let mut made = Vec::new();
    for (i, n) in sizes.iter().enumerate() {
        let data = pattern(*n, i as u8);
        let id = put(&mut w, root, &format!("f{i}"), &data).unwrap();
        made.push((id, data));
    }
    w.commit(false).unwrap();
    checked(&t);
    let fs = reader_fs(&t);
    for (id, data) in &made {
        assert_eq!(&read_all(&fs, *id), data);
    }
    // Overwrite with a different size, then rename and move.
    let dir = mkdir(&mut w, root, "dir").unwrap();
    let new = pattern(50_000, 99);
    w.operate(1026, NOW, |op| {
        op.overwrite(
            made[5].0,
            &mut &new[..],
            new.len() as u64,
            &NewTimes::default(),
            &mut |_| ControlFlow::Continue(()),
        )
    })
    .unwrap();
    w.operate(1026, NOW, |op| op.rename(made[3].0, dir, "moved"))
        .unwrap();
    w.operate(1026, NOW, |op| op.rename(made[2].0, root, "F2"))
        .unwrap();
    w.commit(false).unwrap();
    checked(&t);
    let fs = reader_fs(&t);
    assert_eq!(read_all(&fs, made[5].0), new);
    assert_eq!(fs.lookup(dir, "moved").unwrap(), Some(made[3].0));
    assert_eq!(fs.lookup(root, "f3").unwrap(), None);
    assert_eq!(fs.lookup(root, "f2").unwrap(), Some(made[2].0));
    // Remove everything again: the space comes back.
    let e = w.operate(1026, NOW, |op| op.remove(dir));
    assert!(matches!(e, Err(Error::NotEmpty)), "{e:?}");
    for (id, _) in &made {
        w.operate(1026, NOW, |op| op.remove(*id)).unwrap();
    }
    w.operate(1026, NOW, |op| op.remove(dir)).unwrap();
    w.commit(false).unwrap();
    checked(&t);
    // The queued frees are released two commits later.
    w.commit(true).unwrap();
    w.commit(true).unwrap();
    assert_eq!(w.free_blocks(), free0);
    checked(&t);
}

#[test]
fn a_cancelled_copy_leaves_nothing_behind() {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    let free0 = w.free_blocks();
    let data = pattern(5 << 20, 1);
    let e = w.operate(1026, NOW, |op| {
        let mut seen = 0;
        op.create_file(
            NodeId(ROOT_ID),
            "big",
            &mut &data[..],
            data.len() as u64,
            &NewTimes::default(),
            None,
            &mut |done| {
                seen += 1;
                if done > 1 << 20 {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        )
    });
    assert!(matches!(e, Err(Error::Cancelled)), "{e:?}");
    assert_eq!(w.free_blocks(), free0);
    // The blocks were taken and given back inside the transaction: it may commit,
    // and the disk holds nothing of the file.
    w.commit(false).unwrap();
    checked(&t);
    assert_eq!(reader_fs(&t).lookup(NodeId(ROOT_ID), "big").unwrap(), None);
    assert_eq!(w.free_blocks(), free0);
    // A source that ends early.
    let e = put(&mut w, NodeId(ROOT_ID), "short", &[1u8; 10]).and_then(|_| {
        w.operate(1026, NOW, |op| {
            op.create_file(
                NodeId(ROOT_ID),
                "cut",
                &mut &[1u8; 10][..],
                9000,
                &NewTimes::default(),
                None,
                &mut |_| ControlFlow::Continue(()),
            )
        })
    });
    assert!(e.is_err());
}

#[test]
fn names_and_moves_are_checked_before_anything_changes() {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    let root = NodeId(ROOT_ID);
    let a = mkdir(&mut w, root, "A").unwrap();
    let b = mkdir(&mut w, a, "B").unwrap();
    let f = put(&mut w, root, "f", b"x").unwrap();
    w.commit(false).unwrap();
    for bad in ["", ".", "..", "a/b", &"x".repeat(255)] {
        let e = mkdir(&mut w, root, bad);
        assert!(
            matches!(e, Err(Error::InvalidName { .. })),
            "{bad:?}: {e:?}"
        );
    }
    assert!(matches!(
        mkdir(&mut w, root, "a"),
        Err(Error::AlreadyExists { .. })
    ));
    assert!(matches!(
        mkdir(&mut w, f, "x"),
        Err(Error::NotADirectory { .. })
    ));
    assert!(matches!(
        w.operate(1026, NOW, |op| op.rename(a, b, "A2")),
        Err(Error::InvalidName { .. })
    ));
    assert!(matches!(
        w.operate(1026, NOW, |op| op.rename(a, a, "A2")),
        Err(Error::InvalidName { .. })
    ));
    assert!(matches!(
        w.operate(1026, NOW, |op| op.rename(f, root, "A")),
        Err(Error::AlreadyExists { .. })
    ));
    // A change of case only is allowed.
    w.operate(1026, NOW, |op| op.rename(f, root, "F")).unwrap();
    assert!(w.operate(1026, NOW, |op| op.remove(NodeId(2))).is_err());
    w.commit(false).unwrap();
    checked(&t);
    assert_eq!(reader_fs(&t).lookup(root, "f").unwrap(), Some(f));
}

#[test]
#[ignore = "needs apfsck in WSL"]
fn real_files() {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    let root = NodeId(ROOT_ID);
    let d = mkdir(&mut w, root, "dir").unwrap();
    let mut ids = Vec::new();
    for (i, n) in [0usize, 1, 4096, 4097, 100_000, 3 << 20].iter().enumerate() {
        ids.push(
            put(
                &mut w,
                if i % 2 == 0 { root } else { d },
                &format!("file{i}"),
                &pattern(*n, i as u8),
            )
            .unwrap(),
        );
    }
    w.commit(false).unwrap();
    let p = out_dir().join("a4-files-1.img");
    t.dump(&p).unwrap();
    assert_eq!(crate::write::testkit::apfsck(&p), "", "after the creates");
    let new = pattern(70_000, 7);
    w.operate(1026, NOW, |op| {
        op.overwrite(
            ids[4],
            &mut &new[..],
            new.len() as u64,
            &NewTimes::default(),
            &mut |_| ControlFlow::Continue(()),
        )
    })
    .unwrap();
    w.operate(1026, NOW, |op| op.rename(ids[1], root, "renamed"))
        .unwrap();
    w.operate(1026, NOW, |op| op.remove(ids[2])).unwrap();
    w.commit(false).unwrap();
    let p = out_dir().join("a4-files-2.img");
    t.dump(&p).unwrap();
    assert_eq!(
        crate::write::testkit::apfsck(&p),
        "",
        "after overwrite, rename, remove"
    );
    for id in [ids[0], ids[1], ids[3], ids[4], ids[5]] {
        w.operate(1026, NOW, |op| op.remove(id)).unwrap();
    }
    w.operate(1026, NOW, |op| op.remove(d)).unwrap();
    w.commit(false).unwrap();
    w.commit(true).unwrap();
    w.commit(true).unwrap();
    let p = out_dir().join("a4-files-3.img");
    t.dump(&p).unwrap();
    assert_eq!(
        crate::write::testkit::apfsck(&p),
        "",
        "after removing everything"
    );
}
