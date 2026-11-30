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
    let p = ("a4-folders.img").to_string();
    assert_eq!(t.apfsck_in_wsl(&p), "");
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
    let p = ("a4-wrong-count.img").to_string();
    let out = t.apfsck_in_wsl(&p);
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
    let p = ("a4-wrong-hash.img").to_string();
    assert!(!t.apfsck_in_wsl(&p).is_empty());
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
    for bad in ["", ".", "..", "a/b", &"x".repeat(255), "\u{1f80}"] {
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
    let p = ("a4-files-1.img").to_string();
    assert_eq!(t.apfsck_in_wsl(&p), "", "after the creates");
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
    let p = ("a4-files-2.img").to_string();
    assert_eq!(t.apfsck_in_wsl(&p), "", "after overwrite, rename, remove");
    for id in [ids[0], ids[1], ids[3], ids[4], ids[5]] {
        w.operate(1026, NOW, |op| op.remove(id)).unwrap();
    }
    w.operate(1026, NOW, |op| op.remove(d)).unwrap();
    w.commit(false).unwrap();
    w.commit(true).unwrap();
    w.commit(true).unwrap();
    let p = ("a4-files-3.img").to_string();
    assert_eq!(t.apfsck_in_wsl(&p), "", "after removing everything");
}

/// Names that tell the folds apart (design §5.4): composed and decomposed
/// letters, full folds (ß), the dotted capital I, ligatures, final sigma,
/// the Kelvin sign, Hangul, Georgian Mtavruli (Unicode 11), Greek with
/// ypogegrammeni, Ohm and Angstrom, a CJK compatibility letter, an emoji.
const TRICKY: &[&str] = &[
    "Caf\u{e9}",
    "Stra\u{df}e",
    "\u{130}stanbul",
    "\u{fb01}le",
    "\u{3a3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c2}",
    "\u{212a}elvin",
    "\u{d55c}\u{ae00}",
    "\u{1c90}\u{1c91}",
    "\u{1f80}",
    "\u{1fb3}\u{301}",
    "\u{2126}",
    "\u{212b}ngstr\u{f6}m",
    "\u{f900}",
    "\u{1f600}",
    "MiXeD cAsE",
    "a\u{301}\u{323}",
    "\u{1e9b}\u{323}",
];

#[test]
#[ignore = "needs apfsck in WSL"]
fn real_names_on_both_kinds_of_container() {
    let mut bad = Vec::new();
    let mut refused = 0;
    for (i, name) in TRICKY.iter().enumerate() {
        let t = Sparse::fixture();
        let mut w = ContainerWriter::open(t.clone()).unwrap();
        match mkdir(&mut w, NodeId(ROOT_ID), name) {
            Err(Error::InvalidName { .. }) => {
                refused += 1;
                continue;
            }
            r => {
                r.unwrap();
            }
        }
        w.commit(false).unwrap();
        let out = t.apfsck_in_wsl(&format!("a4-name-{i}.img"));
        if !out.is_empty() {
            bad.push(format!("{name:?}: {out}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(
        refused >= 3 && refused < TRICKY.len() / 2,
        "{refused} refused"
    );
    // The same names on a container that does not fold case.
    let target = crate::write::testkit::wsl_copy("cs", "names-cs");
    let mut w = ContainerWriter::open(target.clone()).unwrap();
    let oid = w.fs_oids()[0];
    for name in TRICKY {
        let r = w.operate(oid, NOW, |op| {
            op.create_dir(NodeId(ROOT_ID), name, None, &NewTimes::default())
        });
        assert!(
            matches!(r, Ok(_) | Err(Error::InvalidName { .. })),
            "{name:?}: {r:?}"
        );
    }
    w.commit(false).unwrap();
    assert_eq!(crate::write::testkit::apfsck_wsl("names-cs"), "");
}

/// Which fold does Apple's table follow? Each (name, variant) pair makes a
/// folder through the real path with that fold; `apfsck` says which match.
#[test]
#[ignore = "an experiment: needs apfsck in WSL"]
fn real_fold_variants() {
    let names = [
        "\u{1f80}",
        "\u{1fb3}\u{301}",
        "\u{1c90}",
        "\u{104b0}",
        "\u{1e900}",
        "\u{13a0}",
        "\u{ab70}",
        "\u{a7ae}",
        "\u{a7b8}",
        "\u{a7ba}",
        "\u{a7c2}",
        "\u{10d50}",
        "\u{2c2f}",
        "\u{1c89}",
        "\u{a7b6}",
        "\u{1e921}",
        "\u{1f88}",
        "\u{1fbc}",
        "\u{3a3}",
        "\u{1e9e}",
        "\u{345}x",
        "\u{1e09}",
        "\u{1d6}",
        "\u{1ebf}",
    ];
    let only = std::env::var("FOLD_ONLY")
        .ok()
        .and_then(|v| v.parse::<usize>().ok());
    let mut report = String::new();
    for (i, name) in names
        .iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o == *i))
    {
        let mut ok = Vec::new();
        for (v, vn) in hash::test_variant::NAMES.iter().enumerate() {
            hash::test_variant::set(Some(v as u8));
            let t = Sparse::fixture();
            let mut w = ContainerWriter::open(t.clone()).unwrap();
            mkdir(&mut w, NodeId(ROOT_ID), name).unwrap();
            w.commit(false).unwrap();
            hash::test_variant::set(None);
            let out = t.apfsck_in_wsl(&format!("a4-fold-{i}-{vn}.img"));
            if out.is_empty() {
                ok.push(*vn);
            }
        }
        report.push_str(&format!(
            "{:x?} -> {ok:?}\n",
            name.chars().map(|c| c as u32).collect::<Vec<_>>()
        ));
    }
    println!("{report}");
}

mod the_checker_notices {
    use super::*;

    fn errors_after(f: impl FnOnce(&mut Op<'_>) -> Result<()>) -> Vec<String> {
        let t = Sparse::fixture();
        let mut w = ContainerWriter::open(t.clone()).unwrap();
        let root = NodeId(ROOT_ID);
        w.operate(1026, NOW, |op| {
            op.create_file(
                root,
                "f",
                &mut &pattern(9000, 1)[..],
                9000,
                &NewTimes::default(),
                None,
                &mut |_| ControlFlow::Continue(()),
            )?;
            op.create_dir(root, "d", None, &NewTimes::default())?;
            f(op)
        })
        .unwrap();
        w.commit(false).unwrap();
        crate::check::check(t).unwrap().errors
    }

    #[test]
    fn a_good_volume_is_clean() {
        assert_eq!(errors_after(|_| Ok(())), Vec::<String>::new());
    }

    #[test]
    fn wrong_counts_children_hashes_and_references() {
        let has = |errs: &[String], what: &str| errs.iter().any(|e| e.contains(what));
        let e = errors_after(|op| {
            op.sb_add(SB_NUM_FILES, 2);
            Ok(())
        });
        assert!(has(&e, "the volume says it has 3 files"), "{e:?}");
        let e = errors_after(|op| {
            let mut ino = op.need_inode(ROOT_ID)?;
            ino.set_nchildren(7);
            op.put_inode(ROOT_ID, &ino, PutMode::Replace)
        });
        assert!(has(&e, "nchildren is 7"), "{e:?}");
        let e = errors_after(|op| {
            let k = hash::drec_key(ROOT_ID, "bad", op.vol.rules);
            let mut k2 = k.clone();
            k2[8..12].copy_from_slice(&(hash::len_and_hash("other", true)).to_le_bytes());
            op.fs_put(&k2, &drec_value(4242, NOW, 8), PutMode::Insert)
        });
        assert!(has(&e, "the name hash"), "{e:?}");
        assert!(has(&e, "does not exist"), "{e:?}");
        // An extent reference with the wrong count.
        let e = errors_after(|op| {
            let ino = op.need_inode(16)?;
            let ext = op.file_extents(ino.private_id())?;
            let r = crate::write::files::ExtRef {
                start: ext[0].paddr,
                len: ext[0].len / 4096,
                kind: 1,
                owner: 16,
                refcnt: 2,
            };
            op.extref_put(&r.key(), &r.value(), PutMode::Replace)
        });
        assert!(has(&e, "it counts 2 references"), "{e:?}");
    }
}

fn long_name(i: usize, pad: usize) -> String {
    format!("n{i:05}-{}", "x".repeat(pad))
}

#[test]
fn a_big_folder_splits_and_shrinks_and_every_file_is_still_there() {
    let t = Sparse::fixture();
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    let root = NodeId(ROOT_ID);
    let dir = mkdir(&mut w, root, "big").unwrap();
    let mut ids = Vec::new();
    for i in 0..500 {
        ids.push(
            put(
                &mut w,
                dir,
                &long_name(i, 100 + i % 120),
                &pattern(i % 700, i as u8),
            )
            .unwrap(),
        );
    }
    w.commit(false).unwrap();
    checked(&t);
    let fs = reader_fs(&t);
    for i in [0usize, 1, 249, 499] {
        assert_eq!(
            fs.lookup(dir, &long_name(i, 100 + i % 120)).unwrap(),
            Some(ids[i])
        );
        assert_eq!(read_all(&fs, ids[i]), pattern(i % 700, i as u8));
    }
    for i in (0..500).filter(|i| i % 7 != 0) {
        w.operate(1026, NOW, |op| op.remove(ids[i])).unwrap();
    }
    w.commit(false).unwrap();
    checked(&t);
    let fs = reader_fs(&t);
    assert_eq!(fs.lookup(dir, &long_name(7, 107)).unwrap(), Some(ids[7]));
    assert_eq!(fs.lookup(dir, &long_name(8, 108)).unwrap(), None);
}

#[test]
#[ignore = "needs apfsck in WSL"]
fn real_big_folder_on_both_kinds_of_container() {
    for (base, tag) in [("s64M", "ci"), ("cs", "cs")] {
        let target = crate::write::testkit::wsl_copy(base, &format!("bulk-{tag}"));
        let mut w = ContainerWriter::open(target.clone()).unwrap();
        let oid = w.fs_oids()[0];
        let root = NodeId(ROOT_ID);
        let mk = |w: &mut ContainerWriter, p: NodeId, n: &str, data: &[u8]| {
            w.operate(oid, NOW, |op| {
                op.create_file(
                    p,
                    n,
                    &mut &data[..],
                    data.len() as u64,
                    &NewTimes::default(),
                    None,
                    &mut |_| ControlFlow::Continue(()),
                )
            })
            .unwrap()
        };
        let dir = w
            .operate(oid, NOW, |op| {
                op.create_dir(root, "big", None, &NewTimes::default())
            })
            .unwrap();
        let mut ids = Vec::new();
        for i in 0..600 {
            ids.push(mk(
                &mut w,
                dir,
                &long_name(i, 80 + i % 150),
                &pattern(i % 300, 1),
            ));
        }
        w.commit(false).unwrap();
        assert_eq!(
            crate::write::testkit::apfsck_wsl(&format!("bulk-{tag}")),
            "",
            "{tag}: after the creates"
        );
        for i in (0..600).filter(|i| i % 9 != 0) {
            w.operate(oid, NOW, |op| op.remove(ids[i])).unwrap();
        }
        w.commit(false).unwrap();
        assert_eq!(
            crate::write::testkit::apfsck_wsl(&format!("bulk-{tag}")),
            "",
            "{tag}: after the removes"
        );
        let r = crate::check::check(target).unwrap();
        assert!(r.is_clean(), "{:?}", r.errors);
    }
}

#[test]
fn a_tree_with_a_flag_this_writer_does_not_know_is_refused() {
    let t = Sparse::fixture();
    // The file-system tree's root: a B-tree root of subtype 0xE.
    let root = (0..300u64)
        .find(|&b| {
            crate::object::ObjHeader::read(&t.block(b))
                .is_some_and(|h| h.type_and_flags & 0xFFFF == 2 && h.subtype == 0xE)
        })
        .unwrap();
    let mut blk = t.block(root);
    let at = blk.len() - 40;
    blk[at..at + 4].copy_from_slice(&(0x200u32 | 0x40 | 0x10 | 0x4).to_le_bytes());
    crate::object::seal(&mut blk);
    t.set_block(root, &blk);
    let mut w = ContainerWriter::open(t.clone()).unwrap();
    let e = mkdir(&mut w, NodeId(ROOT_ID), "x");
    assert!(
        matches!(&e, Err(Error::ReadOnly { reason }) if reason.contains("newer macOS")),
        "{e:?}"
    );
}
