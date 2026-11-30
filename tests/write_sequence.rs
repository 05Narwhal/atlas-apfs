// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The `apfs_write` fuzz target's entry point on pseudo-random inputs: it never
//! panics or hangs, whatever the script and the patched disk bytes are.
#![cfg(feature = "test-util")]

fn next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state >> 33
}

fn input(seed: u64, steps: usize, patches: usize) -> Vec<u8> {
    let mut state = seed;
    let n = steps * 3;
    let mut out = (n as u16).to_le_bytes().to_vec();
    for _ in 0..n {
        out.push(next(&mut state) as u8);
    }
    for _ in 0..patches * 4 {
        out.push(next(&mut state) as u8);
    }
    out
}

#[test]
fn random_scripts_on_the_fixture_never_panic() {
    for seed in 0..120u64 {
        atlas_apfs::fuzzing::write_sequence(&input(seed, 40, 0));
    }
}

#[test]
fn random_scripts_on_a_patched_fixture_never_panic() {
    for seed in 1000..1120u64 {
        atlas_apfs::fuzzing::write_sequence(&input(seed, 25, 6));
    }
}

#[test]
fn short_and_empty_inputs_are_fine() {
    for len in 0..8 {
        atlas_apfs::fuzzing::write_sequence(&vec![0u8; len]);
    }
    atlas_apfs::fuzzing::write_sequence(&[0xFF, 0xFF, 1, 2, 3]);
}
