// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Julian A. Loy.
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Snapshots kept (design §7.3): what the writer must not free.
#![allow(clippy::print_stdout, clippy::single_range_in_vec_init)]

use super::*;
use crate::write::fs::ROOT_ID;
use crate::write::fs::tests::{checked, mkdir, pattern, put, read_all, reader_fs};
use crate::write::mount::{ApfsWrite, WriteOptions, mount_writable};
use crate::write::testkit::Sparse;
use crate::write::tx::ContainerWriter;
use atlas_fs_core::fs::{
    DirBatch, DirProgress, FileSystem, FileSystemWrite, NewTimes, NodeId, Stream,
};
use std::ops::ControlFlow;

const NOW: u64 = 1_700_000_000_000_000_000;

/// A volume with a folder and two files, then a snapshot of that state.
fn with_snapshot() -> (Arc<Sparse>, ContainerWriter, Vec<NodeId>, u64) {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    let root = NodeId(ROOT_ID);
    let d = mkdir(&mut w, root, "d").unwrap();
    let a = put(&mut w, root, "a", &pattern(150_000, 3)).unwrap();
    let b = put(&mut w, d, "b", &pattern(20_000, 4)).unwrap();
    w.commit(false).unwrap();
    let xid = w
        .operate(1026, NOW, |op| op.take_snapshot("snap1"))
        .unwrap();
    w.commit(false).unwrap();
    (t, w, vec![d, a, b], xid)
}

#[test]
fn a_snapshot_is_listed_and_reads_back() {
    let (t, _w, ids, xid) = with_snapshot();
    let fs = reader_fs(&t);
    let snaps = fs.snapshots().unwrap();
    assert_eq!(snaps.len(), 1);
    assert_eq!(snaps[0].name, "snap1");
    assert_eq!(snaps[0].id, xid);
    let s = fs.open_snapshot(xid).unwrap();
    assert_eq!(read_all(&s, ids[1]), pattern(150_000, 3));
    assert_eq!(read_all(&fs, ids[1]), pattern(150_000, 3));
}

#[test]
#[ignore = "needs apfsck in WSL"]
fn real_a_snapshot_passes_apfsck() {
    let (t, _w, _ids, _xid) = with_snapshot();
    let out = t.apfsck_in_wsl("a6-snapshot.img");
    assert_eq!(out, "", "apfsck on a synthesized snapshot");
}

fn overwrite(w: &mut ContainerWriter, n: NodeId, data: &[u8]) {
    w.operate(1026, NOW, |op| {
        op.overwrite(
            n,
            &mut &data[..],
            data.len() as u64,
            &atlas_fs_core::fs::NewTimes::default(),
            &mut |_| std::ops::ControlFlow::Continue(()),
        )
    })
    .unwrap();
}

#[test]
fn our_checker_walks_a_snapshot() {
    let (t, _w, _ids, _xid) = with_snapshot();
    checked(&t);
}

#[test]
fn nothing_a_snapshot_reaches_is_freed() {
    let (t, mut w, ids, xid) = with_snapshot();
    let root = NodeId(ROOT_ID);
    let (d, a, b) = (ids[0], ids[1], ids[2]);
    // Remove and replace what the snapshot holds, add enough to split
    // file-system tree nodes, and commit enough times for every queue to release.
    w.operate(1026, NOW, |op| op.remove(a)).unwrap();
    overwrite(&mut w, b, &pattern(9_000, 8));
    for i in 0..120 {
        put(&mut w, d, &format!("new{i:03}"), &pattern(2_000 + i, 5)).unwrap();
        if i % 20 == 19 {
            w.commit(false).unwrap();
            checked(&t);
        }
    }
    put(&mut w, root, "after", &pattern(70_000, 6)).unwrap();
    w.commit(false).unwrap();
    for _ in 0..4 {
        w.commit(true).unwrap();
    }
    checked(&t);
    // The snapshot still reads what it held, the present what it holds.
    let fs = reader_fs(&t);
    let s = fs.open_snapshot(xid).unwrap();
    assert_eq!(read_all(&s, a), pattern(150_000, 3));
    assert_eq!(read_all(&s, b), pattern(20_000, 4));
    assert!(s.lookup(root, "after").unwrap().is_none());
    assert!(fs.lookup(root, "a").unwrap().is_none());
    assert_eq!(read_all(&fs, b), pattern(9_000, 8));
}

#[test]
fn a_file_born_before_the_snapshot_is_cloned_and_removed_in_either_order() {
    for clone_first in [true, false] {
        let (t, mut w, ids, xid) = with_snapshot();
        let root = NodeId(ROOT_ID);
        let old = ids[1];
        // Its blocks have no NEW record in the live tree: the clone is an
        // UPDATE record (+1), the removals UPDATE records again.
        let c = w
            .operate(1026, NOW, |op| op.clone_file(old, root, "c"))
            .unwrap();
        let fresh = put(&mut w, root, "fresh", &pattern(60_000, 2)).unwrap();
        let fc = w
            .operate(1026, NOW, |op| op.clone_file(fresh, root, "fc"))
            .unwrap();
        w.commit(false).unwrap();
        checked(&t);
        let order = if clone_first { [c, old] } else { [old, c] };
        for n in order {
            w.operate(1026, NOW, |op| op.remove(n)).unwrap();
            w.commit(false).unwrap();
            checked(&t);
        }
        w.operate(1026, NOW, |op| op.remove(fc)).unwrap();
        w.operate(1026, NOW, |op| op.remove(fresh)).unwrap();
        for _ in 0..4 {
            w.commit(true).unwrap();
        }
        checked(&t);
        let fs = reader_fs(&t);
        assert_eq!(
            read_all(&fs.open_snapshot(xid).unwrap(), old),
            pattern(150_000, 3)
        );
    }
}

#[test]
fn a_second_snapshot_keeps_the_first() {
    let (t, mut w, ids, xid1) = with_snapshot();
    let root = NodeId(ROOT_ID);
    let fresh = put(&mut w, root, "fresh", &pattern(50_000, 2)).unwrap();
    overwrite(&mut w, ids[2], &pattern(7_000, 1));
    w.commit(false).unwrap();
    let xid2 = w
        .operate(1026, NOW, |op| op.take_snapshot("snap2"))
        .unwrap();
    w.commit(false).unwrap();
    checked(&t);
    w.operate(1026, NOW, |op| op.remove(fresh)).unwrap();
    w.operate(1026, NOW, |op| op.remove(ids[1])).unwrap();
    w.commit(false).unwrap();
    for _ in 0..4 {
        w.commit(true).unwrap();
    }
    checked(&t);
    let fs = reader_fs(&t);
    assert_eq!(fs.snapshots().unwrap().len(), 2);
    let s1 = fs.open_snapshot(xid1).unwrap();
    let s2 = fs.open_snapshot(xid2).unwrap();
    assert_eq!(read_all(&s1, ids[2]), pattern(20_000, 4));
    assert_eq!(read_all(&s2, ids[2]), pattern(7_000, 1));
    assert_eq!(read_all(&s2, fresh), pattern(50_000, 2));
    assert!(s1.lookup(root, "fresh").unwrap().is_none());
    assert_eq!(read_all(&s2, ids[1]), pattern(150_000, 3));
}

/// The scenario every outside check runs: snapshot, then remove what it
/// holds, replace, add (so file-system tree nodes split), commit until the
/// queues release, then a second snapshot and more changes.
fn scenario() -> Arc<Sparse> {
    let (t, mut w, ids, _xid) = with_snapshot();
    let root = NodeId(ROOT_ID);
    w.operate(1026, NOW, |op| op.remove(ids[1])).unwrap();
    overwrite(&mut w, ids[2], &pattern(9_000, 8));
    for i in 0..60 {
        put(
            &mut w,
            ids[0],
            &format!("new{i:03}"),
            &pattern(2_000 + i, 5),
        )
        .unwrap();
    }
    let fresh = put(&mut w, root, "fresh", &pattern(70_000, 6)).unwrap();
    w.operate(1026, NOW, |op| op.clone_file(fresh, root, "fresh-clone"))
        .unwrap();
    w.commit(false).unwrap();
    w.operate(1026, NOW, |op| op.take_snapshot("snap2"))
        .unwrap();
    w.commit(false).unwrap();
    w.operate(1026, NOW, |op| op.remove(fresh)).unwrap();
    for _ in 0..4 {
        w.commit(true).unwrap();
    }
    t
}

#[test]
fn the_scenario_is_clean() {
    checked(&scenario());
}

/// Sensitivity: with the rule turned round (free what no live record covers)
/// both checkers must notice. Our checker is run here; `apfsck` below.
#[test]
fn our_checker_notices_blocks_freed_under_a_snapshot() {
    crate::write::files::FREE_UNCOVERED.with(|f| f.set(true));
    let t = scenario();
    crate::write::files::FREE_UNCOVERED.with(|f| f.set(false));
    let r = crate::check::check(t).unwrap();
    assert!(!r.is_clean(), "the checker missed freed snapshot blocks");
}

#[test]
#[ignore = "needs apfsck in WSL"]
fn real_the_scenario_passes_apfsck_and_a_broken_one_does_not() {
    let t = scenario();
    assert_eq!(t.apfsck_in_wsl("a6-scenario.img"), "", "the scenario");
    crate::write::files::FREE_UNCOVERED.with(|f| f.set(true));
    let broken = scenario();
    crate::write::files::FREE_UNCOVERED.with(|f| f.set(false));
    let out = broken.apfsck_in_wsl("a6-scenario-broken.img");
    println!("apfsck on the broken scenario says: {out:?}");
    assert_ne!(out, "", "apfsck is blind to blocks freed under a snapshot");
}

/// The clone and removal orders of a file born before a snapshot, under `apfsck`.
#[test]
#[ignore = "needs apfsck in WSL"]
fn real_clones_of_pre_snapshot_data_pass_apfsck() {
    for clone_first in [true, false] {
        let (t, mut w, ids, _xid) = with_snapshot();
        let root = NodeId(ROOT_ID);
        let c = w
            .operate(1026, NOW, |op| op.clone_file(ids[1], root, "c"))
            .unwrap();
        w.commit(false).unwrap();
        assert_eq!(t.apfsck_in_wsl("a6-preclone-1.img"), "", "after the clone");
        let order = if clone_first {
            [c, ids[1]]
        } else {
            [ids[1], c]
        };
        for (i, n) in order.into_iter().enumerate() {
            w.operate(1026, NOW, |op| op.remove(n)).unwrap();
            w.commit(false).unwrap();
            let out = t.apfsck_in_wsl(&format!("a6-preclone-{}.img", i + 2));
            assert_eq!(out, "", "after removal {i} (clone first: {clone_first})");
        }
        for _ in 0..4 {
            w.commit(true).unwrap();
        }
        assert_eq!(t.apfsck_in_wsl("a6-preclone-9.img"), "", "after the queues");
    }
}

/// Which step makes `apfsck` say "bad reference count"? Prints each variant.
#[test]
#[ignore = "an experiment: needs apfsck in WSL"]
fn real_variants_of_the_scenario() {
    let root = NodeId(ROOT_ID);
    let run = |tag: &str, f: &dyn Fn(&mut ContainerWriter, &[NodeId])| {
        let (t, mut w, ids, _x) = with_snapshot();
        f(&mut w, &ids);
        for _ in 0..4 {
            w.commit(true).unwrap();
        }
        println!("{tag}: {:?}", t.apfsck_in_wsl(&format!("a6-var-{tag}.img")));
    };
    run("remove", &|w, ids| {
        w.operate(1026, NOW, |op| op.remove(ids[1])).unwrap();
    });
    run("overwrite", &|w, ids| {
        overwrite(w, ids[2], &pattern(9_000, 8))
    });
    run("creates", &|w, ids| {
        for i in 0..60 {
            put(w, ids[0], &format!("new{i:03}"), &pattern(2_000 + i, 5)).unwrap();
        }
    });
    run("clone-after", &|w, _| {
        let f = put(w, root, "f", &pattern(70_000, 6)).unwrap();
        w.operate(1026, NOW, |op| op.clone_file(f, root, "fc"))
            .unwrap();
        w.operate(1026, NOW, |op| op.remove(f)).unwrap();
    });
    run("snap2-after-new", &|w, _| {
        put(w, root, "f", &pattern(70_000, 6)).unwrap();
        w.commit(false).unwrap();
        w.operate(1026, NOW, |op| op.take_snapshot("snap2"))
            .unwrap();
        w.commit(false).unwrap();
    });
    run("snap2-then-remove-new", &|w, _| {
        let f = put(w, root, "f", &pattern(70_000, 6)).unwrap();
        w.commit(false).unwrap();
        w.operate(1026, NOW, |op| op.take_snapshot("snap2"))
            .unwrap();
        w.commit(false).unwrap();
        w.operate(1026, NOW, |op| op.remove(f)).unwrap();
    });
    run("clone-snap2-remove", &|w, _| {
        let f = put(w, root, "f", &pattern(70_000, 6)).unwrap();
        w.operate(1026, NOW, |op| op.clone_file(f, root, "fc"))
            .unwrap();
        w.commit(false).unwrap();
        w.operate(1026, NOW, |op| op.take_snapshot("snap2"))
            .unwrap();
        w.commit(false).unwrap();
        w.operate(1026, NOW, |op| op.remove(f)).unwrap();
    });
}

/// Fills the device, so that the next blocks come out of the holes left behind, then
/// makes and removes small files over many commits.
fn fill_and_churn(w: &ApfsWrite, write: &dyn FileSystemWrite, dir: NodeId) {
    let times = NewTimes::default();
    let mut filled = Vec::new();
    for size in [4 << 20, 1 << 20, 64 << 10, 4 << 10] {
        let data = pattern(size, 9);
        loop {
            let name = format!("fill{}", filled.len());
            let Ok(node) =
                write.create_file(dir, &name, &mut &data[..], size as u64, &times, &mut |_| {
                    ControlFlow::Continue(())
                })
            else {
                break;
            };
            filled.push(node);
            w.commit().unwrap();
        }
    }
    for node in filled.iter().rev().take(24) {
        write.remove(*node).unwrap();
    }
    w.commit().unwrap();
    for i in 0..300 {
        let data = pattern(3_000, 1);
        let made = write.create_file(
            dir,
            &format!("churn{i}"),
            &mut &data[..],
            3_000,
            &times,
            &mut |_| ControlFlow::Continue(()),
        );
        if let Ok(node) = made {
            w.commit().unwrap();
            write.remove(node).unwrap();
        }
        w.commit().unwrap();
    }
}

/// A container with one folder of many files, open for writing. Enough items that the
/// trees have more than one level.
fn many_files() -> (Arc<Sparse>, NodeId, Vec<(String, NodeId)>) {
    let t = Sparse::fixture();
    let mut setup = ContainerWriter::open(t.clone()).unwrap();
    let dir = mkdir(&mut setup, NodeId(ROOT_ID), "many").unwrap();
    let mut files = Vec::new();
    for i in 0..3000 {
        let name = format!("file-{i:05}-with-a-long-name-so-the-nodes-fill-up");
        files.push((name.clone(), mkdir(&mut setup, dir, &name).unwrap()));
        if i % 500 == 499 {
            setup.commit(false).unwrap();
        }
    }
    setup.commit(false).unwrap();
    (t, dir, files)
}

/// Y5 N5b: a listing of a writable volume read on while the volume is written shows the
/// folder as it was when the listing was made.
#[test]
fn a_live_listing_survives_later_writes() {
    let (t, dir, files) = many_files();
    let w = mount_writable(t.clone(), WriteOptions::default()).unwrap();
    let volume = w.volume(0).unwrap();
    let fs: &dyn FileSystem = volume.as_ref();
    let mut listing = fs.read_dir(dir).unwrap();
    let mut batch = DirBatch::new();
    assert_eq!(
        listing.next_batch(&mut batch, 10).unwrap(),
        DirProgress::More
    );
    fill_and_churn(&w, fs.writer().unwrap(), dir);
    checked(&t);
    while listing.next_batch(&mut batch, 100).unwrap() == DirProgress::More {}
    let mut seen = std::collections::HashMap::new();
    for e in batch.iter().filter(|e| e.name.starts_with("file-")) {
        assert!(
            seen.insert(e.name.to_owned(), e.node).is_none(),
            "{}",
            e.name
        );
    }
    for (name, node) in &files {
        assert_eq!(seen.get(name), Some(node), "{name}");
    }
}

/// Y5 N5d: a listing goes on after the entry it stopped at is removed, and ends with its writer.
#[test]
fn a_live_listing_resumes_past_a_removed_entry() {
    let (t, dir, files) = many_files();
    let w = mount_writable(t.clone(), WriteOptions::default()).unwrap();
    let volume = w.volume(0).unwrap();
    let fs: &dyn FileSystem = volume.as_ref();
    let mut listing = fs.read_dir(dir).unwrap();
    let mut batch = DirBatch::new();
    for _ in 0..3 {
        assert_eq!(
            listing.next_batch(&mut batch, 500).unwrap(),
            DirProgress::More
        );
        // The entry to resume from goes, and so does its place in the old tree.
        let last = batch.iter().last().unwrap().node;
        fs.writer().unwrap().remove(last).unwrap();
        w.commit().unwrap();
    }
    while listing.next_batch(&mut batch, 500).unwrap() == DirProgress::More {}
    checked(&t);
    let mut seen = std::collections::HashSet::new();
    for e in batch.iter() {
        assert!(seen.insert(e.name.to_owned()), "{}", e.name);
    }
    assert_eq!(seen.len(), files.len());

    let mut listing = fs.read_dir(dir).unwrap();
    batch.clear();
    listing.next_batch(&mut batch, 10).unwrap();
    w.close().unwrap();
    assert!(listing.next_batch(&mut batch, 10).is_err());
}

/// Y5 N5b: a scan of a writable volume whose visitor writes to it still reports every
/// entry that was there all along, once each.
#[test]
fn a_live_scan_survives_writes_from_its_visitor() {
    let (t, dir, files) = many_files();
    let w = mount_writable(t.clone(), WriteOptions::default()).unwrap();
    let volume = w.volume(0).unwrap();
    let fs: &dyn FileSystem = volume.as_ref();
    let mut seen = std::collections::HashMap::new();
    let mut churned = false;
    let summary = fs
        .scan(&mut |e| {
            if e.name.starts_with("file-") {
                assert!(seen.insert(e.name.to_owned(), e.node).is_none());
            }
            if !churned {
                churned = true;
                fill_and_churn(&w, fs.writer().unwrap(), dir);
            }
            ControlFlow::Continue(())
        })
        .unwrap();
    checked(&t);
    assert_eq!(summary.skipped, 0);
    for (name, node) in &files {
        assert_eq!(seen.get(name), Some(node), "{name}");
    }
}

/// Y5 N5d: a stream held while its file is removed or overwritten never gives other content:
/// its own bytes while its blocks are untouched, an error once one of them is handed out again.
#[test]
fn a_held_stream_never_reads_reused_blocks() {
    let content = pattern(150_000, 3);
    for overwrite in [false, true] {
        let t = Sparse::fixture();
        let w = mount_writable(t.clone(), WriteOptions::default()).unwrap();
        let volume = w.volume(0).unwrap();
        let fs: &dyn FileSystem = volume.as_ref();
        let write = fs.writer().unwrap();
        let dir = write
            .create_dir(NodeId(ROOT_ID), "d", &NewTimes::default())
            .unwrap();
        let file = write
            .create_file(
                dir,
                "f",
                &mut &content[..],
                content.len() as u64,
                &NewTimes::default(),
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap();
        let held = fs.open(file, Stream::Data).unwrap();
        if overwrite {
            let other = pattern(150_000, 8);
            write
                .overwrite(
                    file,
                    &mut &other[..],
                    other.len() as u64,
                    &NewTimes::default(),
                    &mut |_| ControlFlow::Continue(()),
                )
                .unwrap();
        } else {
            write.remove(file).unwrap();
        }
        w.commit().unwrap();
        // Nothing has taken its blocks yet: the old content is still there.
        let mut buf = vec![0u8; content.len()];
        held.read_at(0, &mut buf).unwrap();
        assert!(buf == content, "the content as it was opened");
        fill_and_churn(&w, write, dir);
        checked(&t);
        for bulk in [false, true] {
            let read = if bulk {
                held.read_bulk(0, &mut buf)
            } else {
                held.read_at(0, &mut buf)
            };
            let error = read.expect_err("its blocks have other content now");
            assert!(error.to_string().contains("changed"), "{error}");
        }
    }
}

/// Y5 N5d: a read-only view of a volume (the app's, beside the writing one) is guarded too.
#[test]
fn a_stream_of_a_read_view_never_reads_reused_blocks() {
    let t = Sparse::fixture();
    let content = pattern(150_000, 3);
    let mut setup = ContainerWriter::open(t.clone()).unwrap();
    let dir = mkdir(&mut setup, NodeId(ROOT_ID), "d").unwrap();
    let file = put(&mut setup, dir, "f", &content).unwrap();
    setup.commit(false).unwrap();
    drop(setup);
    let w = mount_writable(t.clone(), WriteOptions::default()).unwrap();
    let view = w.read_volume(0).unwrap();
    let held = view.open(file, Stream::Data).unwrap();
    let volume = w.volume(0).unwrap();
    let write = volume.writer().unwrap();
    write.remove(file).unwrap();
    w.commit().unwrap();
    fill_and_churn(&w, write, dir);
    let mut buf = vec![0u8; content.len()];
    assert!(held.read_at(0, &mut buf).is_err());
}

/// Y5 N5d: a stream outlives its writer only as an error: the next writer knows nothing of it.
#[test]
fn a_held_stream_ends_with_its_writer() {
    let t = Sparse::fixture();
    let content = pattern(20_000, 4);
    let mut setup = ContainerWriter::open(t.clone()).unwrap();
    let file = put(&mut setup, NodeId(ROOT_ID), "f", &content).unwrap();
    setup.commit(false).unwrap();
    drop(setup);
    let w = mount_writable(t.clone(), WriteOptions::default()).unwrap();
    let volume = w.volume(0).unwrap();
    let held = volume.open(file, Stream::Data).unwrap();
    let mut buf = vec![0u8; content.len()];
    held.read_at(0, &mut buf).unwrap();
    assert!(buf == content);
    w.close().unwrap();
    assert!(held.read_at(0, &mut buf).is_err());
}

/// Y5 N3: a snapshot opened through a writer reads the same after the volume is written on.
/// The volume's object map is copied on write under it, and the blocks its old nodes were in
/// come back with other content; a view held on the old map then finds garbage there.
#[test]
fn an_open_snapshot_survives_later_writes() {
    let t = Sparse::fixture();
    let mut setup = ContainerWriter::open(t.clone()).unwrap();
    let dir = mkdir(&mut setup, NodeId(ROOT_ID), "many").unwrap();
    // Enough items that the volume's object map has more than one level.
    let mut files = Vec::new();
    for i in 0..3000 {
        let name = format!("file-{i:05}-with-a-long-name-so-the-nodes-fill-up");
        files.push((name.clone(), mkdir(&mut setup, dir, &name).unwrap()));
        if i % 500 == 499 {
            setup.commit(false).unwrap();
        }
    }
    setup.commit(false).unwrap();
    let xid = setup
        .operate(1026, NOW, |op| op.take_snapshot("held"))
        .unwrap();
    setup.commit(false).unwrap();
    drop(setup);
    let w = mount_writable(t.clone(), WriteOptions::default()).unwrap();
    let volume = w.volume(0).unwrap();
    let fs: &dyn FileSystem = volume.as_ref();
    let write = fs.writer().unwrap();
    let held = fs.open_snapshot(xid).unwrap();
    fill_and_churn(&w, write, dir);
    checked(&t);
    for (name, node) in &files {
        assert_eq!(held.lookup(dir, name).unwrap(), Some(*node), "{name}");
    }
    assert!(held.writer().is_none());
}
