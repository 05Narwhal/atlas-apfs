// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Julian A. Loy.
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Fusion Drives on pairs made from Apple's reference (`fusion_testkit`). No
//! Mac made these images: there is no oracle.

use std::sync::Arc;

use crate::fusion_testkit::{CachedRun, FusionOpts, FusionPair, Wbc, make_fusion};
use crate::test_container::{BS, BuiltContainer, ContainerBuilder, FsSpec, VolumeSpec};
use crate::{FusionOptions, mount, mount_fusion, mount_fusion_with};
use atlas_fs_core::error::Error;
use atlas_fs_core::fs::{FileSystem, NodeId, Stream, VolumeState};
use atlas_fs_core::io::block::{BlockSource, MemSource};

fn bytes(fill: u8, blocks: usize) -> Vec<u8> {
    vec![fill; blocks * BS]
}

/// The first block of the image that is all `fill`.
fn first_block_of(image: &[u8], fill: u8) -> u64 {
    image
        .chunks(BS)
        .position(|b| b.iter().all(|x| *x == fill))
        .expect("the file's data") as u64
}

/// A container with `moved.bin` (blocks of 0x11, 0x22, 0x33), `cached.bin`
/// (0x44, 0x55) and `plain.txt`; the extents of the first two are moved to the
/// second device, and the second block of `cached.bin` has a newer copy
/// (0x77) on the main one when `with_cache`.
pub(crate) fn sample(wbc: Wbc, with_cache: bool) -> (BuiltContainer, FusionOpts) {
    let mut fs = FsSpec::new();
    let mut moved = bytes(0x11, 1);
    moved.extend(bytes(0x22, 1));
    moved.extend(bytes(0x33, 1));
    let mut cached = bytes(0x44, 1);
    cached.extend(bytes(0x55, 1));
    fs.file(2, "moved.bin", &moved);
    fs.file(2, "cached.bin", &cached);
    fs.file(2, "plain.txt", b"stays on the main device");
    let mut spec = VolumeSpec::new("Atlas");
    spec.fs = fs;
    let built = ContainerBuilder::new()
        .volumes(vec![spec])
        .free_blocks(16)
        .build();
    let moved_first = first_block_of(&built.image, 0x11);
    let cached_first = first_block_of(&built.image, 0x44);
    let mut opts = FusionOpts {
        moves: vec![(moved_first, 3), (cached_first, 2)],
        wbc,
        ..FusionOpts::default()
    };
    if with_cache {
        // The second device's block of `cached.bin`'s second block is not
        // known until the pair is made (its start is 1 + 3): tier-2 blocks
        // are numbered in `moves` order after block 0.
        opts.cached = vec![CachedRun {
            tier2_block: 1 + 3 + 1,
            data: bytes(0x77, 1),
            flags: 1,
        }];
    }
    (built, opts)
}

fn source(image: &[u8]) -> Arc<dyn BlockSource> {
    Arc::new(MemSource::new(image.to_vec()))
}

fn fs_of(volumes: Vec<atlas_fs_core::fs::ContainerVolume>) -> Arc<dyn FileSystem> {
    match volumes.into_iter().next().expect("a volume").state {
        VolumeState::Ready(fs) => fs,
        VolumeState::Failed(e) => panic!("the volume failed: {e}"),
        _ => panic!("locked"),
    }
}

fn read(fs: &dyn FileSystem, name: &str) -> Vec<u8> {
    let node = fs.lookup(NodeId(2), name).unwrap().expect("the file");
    let src = fs.open(node, Stream::Data).unwrap();
    let mut out = vec![0u8; usize::try_from(src.len()).unwrap()];
    // Odd-sized reads cross the block and the device boundaries.
    for (i, chunk) in out.chunks_mut(3000).enumerate() {
        src.read_at(i as u64 * 3000, chunk).unwrap();
    }
    out
}

fn pair(wbc: Wbc, with_cache: bool, tweak: impl FnOnce(&mut FusionOpts)) -> FusionPair {
    let (built, mut opts) = sample(wbc, with_cache);
    tweak(&mut opts);
    make_fusion(&built, &opts)
}

fn expected_moved() -> Vec<u8> {
    let mut v = bytes(0x11, 1);
    v.extend(bytes(0x22, 1));
    v.extend(bytes(0x33, 1));
    v
}

/// Writes the seeds of the `apfs_fusion` fuzz target, in its input layout:
/// `ATLAS_APFS_FUZZ_SEEDS=<dir> cargo test --lib write_fusion_seeds -- --ignored`.
#[test]
#[ignore = "writes files"]
fn write_fusion_seeds() {
    let dir = std::path::PathBuf::from(std::env::var("ATLAS_APFS_FUZZ_SEEDS").expect("folder"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, with_cache) in [("clean", false), ("cached", true)] {
        let p = pair(Wbc::Clean, with_cache, |_| {});
        let mut seed = u32::try_from(p.main.len()).unwrap().to_le_bytes().to_vec();
        seed.extend_from_slice(&p.main);
        seed.extend_from_slice(&p.tier2);
        std::fs::write(dir.join(name), seed).unwrap();
    }
}

#[test]
fn files_on_the_second_device_read_whichever_order_the_devices_come_in() {
    for high_bit_first in [false, true] {
        for key_marker in [false, true] {
            let p = pair(Wbc::Clean, true, |o| {
                o.high_bit_first = high_bit_first;
                o.key_marker = key_marker;
            });
            for swapped in [false, true] {
                let (a, b) = if swapped {
                    (&p.tier2, &p.main)
                } else {
                    (&p.main, &p.tier2)
                };
                let fs = fs_of(mount_fusion(source(a), source(b)).unwrap());
                assert_eq!(
                    read(&*fs, "moved.bin"),
                    expected_moved(),
                    "high bit first {high_bit_first}, keys with marker {key_marker}, swapped {swapped}"
                );
                assert_eq!(read(&*fs, "plain.txt"), b"stays on the main device");
                // The write cache's newer block, not the hard drive's stale one.
                let mut want = bytes(0x44, 1);
                want.extend(bytes(0x77, 1));
                assert_eq!(read(&*fs, "cached.bin"), want);
            }
        }
    }
}

#[test]
fn only_a_dirty_or_tenant_cache_entry_replaces_the_hard_drives_bytes() {
    for (flags, replaced) in [(0u32, false), (1, true), (2, true), (3, true)] {
        let p = pair(Wbc::None, false, |o| {
            o.cached = vec![CachedRun {
                tier2_block: 1 + 3 + 1,
                data: bytes(0x99, 1),
                flags,
            }];
        });
        let fs = fs_of(mount_fusion(source(&p.main), source(&p.tier2)).unwrap());
        let got = read(&*fs, "cached.bin");
        let second = got.get(BS..).unwrap();
        let want = if replaced { 0x99 } else { 0x55 };
        assert!(second.iter().all(|b| *b == want), "flags {flags}");
    }
}

#[test]
fn a_fusion_container_opened_alone_says_the_other_device_is_missing() {
    let p = pair(Wbc::Clean, true, |_| {});
    let Err(Error::Unsupported(why)) = mount(source(&p.main)).map(|_| ()) else {
        panic!("a Fusion container must not open on one device");
    };
    assert!(why.contains("other device"), "{why}");
    // The writer refuses it as well: Fusion containers are read only.
    for half in [&p.main, &p.tier2] {
        let refused = crate::write_check(source(half));
        assert!(
            matches!(refused, Err(Error::ReadOnly { .. } | Error::Unsupported(_))),
            "{:?}",
            refused.map(|_| ())
        );
    }
}

#[test]
fn devices_that_are_not_one_fusion_drive_are_refused() {
    let p = pair(Wbc::Clean, true, |_| {});
    // The second device of another set: its UUID differs in a middle byte.
    let mut other = p.tier2.clone();
    other[1280 + 5] ^= 0x01;
    crate::object::seal(&mut other[..BS]);
    let plain = ContainerBuilder::new().build().image;
    // The same device twice: no main and second tier.
    assert!(mount_fusion(source(&p.main), source(&p.main)).is_err());
    assert!(mount_fusion(source(&p.main), source(&other)).is_err());
    // A container with no Fusion feature, alone or paired.
    assert!(mount_fusion(source(&plain), source(&p.tier2)).is_err());
    assert!(mount_fusion(source(&p.main), source(&plain)).is_err());
    // Two second devices, or two main ones: the checkpoint is on only one.
    assert!(mount_fusion(source(&p.tier2), source(&p.tier2)).is_err());
}

#[test]
fn a_write_back_cache_with_entries_not_written_back_is_refused_unless_allowed() {
    let clean = pair(Wbc::Clean, true, |_| {});
    mount_fusion(source(&clean.main), source(&clean.tier2)).unwrap();
    let pending = pair(Wbc::Pending, true, |_| {});
    let Err(Error::Unsupported(why)) =
        mount_fusion(source(&pending.main), source(&pending.tier2)).map(|_| ())
    else {
        panic!("an unflushed cache must be refused");
    };
    assert!(why.contains("write-back cache"), "{why}");
    let fs = fs_of(
        mount_fusion_with(
            source(&pending.main),
            source(&pending.tier2),
            FusionOptions {
                allow_unflushed_cache: true,
            },
        )
        .unwrap(),
    );
    assert_eq!(read(&*fs, "moved.bin"), expected_moved());
}

#[test]
fn a_hostile_middle_tree_or_a_short_second_device_is_an_error_not_a_panic() {
    // A cache entry that points outside either device.
    for (tier2_block, data_blocks) in [(1u64 << 40, 1usize), (1 + 3 + 1, 0)] {
        let p = pair(Wbc::None, false, |o| {
            o.cached = vec![CachedRun {
                tier2_block,
                data: bytes(0x99, data_blocks.max(1)),
                flags: 1,
            }];
        });
        let r = mount_fusion(source(&p.main), source(&p.tier2));
        if tier2_block == 1 << 40 {
            assert!(matches!(r, Err(Error::Corrupt(_))), "outside the device");
        } else {
            assert!(r.is_ok());
        }
    }
    // A cache entry past the end of a second device that is cut short does
    // not open.
    let p = pair(Wbc::Clean, true, |_| {});
    let short = &p.tier2[..p.tier2.len() - 2 * BS];
    assert!(matches!(
        mount_fusion(source(&p.main), source(short)).map(|_| ()),
        Err(Error::Corrupt(_))
    ));
    // Without the cache entry the container opens, and the file whose blocks
    // are missing reads as an error, never a panic.
    let p = pair(Wbc::Clean, false, |_| {});
    let short = &p.tier2[..p.tier2.len() - 2 * BS];
    let fs = fs_of(mount_fusion(source(&p.main), source(short)).unwrap());
    // (The extent is checked against the second device when the file is
    // opened, or at the read.)
    let outcome = fs
        .lookup(NodeId(2), "cached.bin")
        .and_then(|n| fs.open(n.unwrap(), Stream::Data))
        .and_then(|src| {
            let mut buf = vec![0u8; src.len() as usize];
            src.read_at(0, &mut buf)
        });
    assert!(outcome.is_err());
}

#[test]
fn damage_anywhere_in_a_fusion_pair_is_an_error_not_a_panic() {
    let p = pair(Wbc::Clean, true, |_| {});
    let mut spots: Vec<(bool, usize)> = Vec::new();
    // Block 0 of each device, the checkpoint blocks and the cache objects.
    for dev in [false, true] {
        spots.extend((0..BS).step_by(7).map(|at| (dev, at)));
    }
    let blocks = p.main.len() / BS;
    for blk in blocks.saturating_sub(16)..blocks {
        spots.extend((0..BS).step_by(97).map(|at| (false, blk * BS + at)));
    }
    for (second, at) in spots {
        for flip in [0x01u8, 0x80, 0xff] {
            let (mut a, mut b) = (p.main.clone(), p.tier2.clone());
            if second {
                b[at] ^= flip;
            } else {
                a[at] ^= flip;
            }
            let mut data = (a.len() as u32).to_le_bytes().to_vec();
            data.extend_from_slice(&a);
            data.extend_from_slice(&b);
            crate::fuzzing::fusion(&data);
        }
    }
}

#[test]
fn the_fuzz_entry_takes_short_and_oversized_input() {
    let p = pair(Wbc::Pending, true, |_| {});
    let mut data = (p.main.len() as u32).to_le_bytes().to_vec();
    data.extend_from_slice(&p.main);
    data.extend_from_slice(&p.tier2);
    for cut in [0usize, 3, 4, 100, data.len() / 2, data.len() - 1] {
        crate::fuzzing::fusion(&data[..cut]);
    }
    data[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    crate::fuzzing::fusion(&data);
}

#[test]
fn both_halves_name_the_same_set_and_nothing_else_does() {
    for high_bit_first in [false, true] {
        let p = pair(Wbc::Clean, false, |o| o.high_bit_first = high_bit_first);
        let main = crate::fusion_set(&*source(&p.main)).unwrap();
        assert!(main.is_some());
        assert_eq!(main, crate::fusion_set(&*source(&p.tier2)).unwrap());
    }
    let (single, _) = sample(Wbc::Clean, false);
    assert_eq!(crate::fusion_set(&*source(&single.image)).unwrap(), None);
    assert_eq!(crate::fusion_set(&*source(&[0u8; 8192])).unwrap(), None);
    assert_eq!(crate::fusion_set(&*source(&[0u8; 16])).unwrap(), None);
}
