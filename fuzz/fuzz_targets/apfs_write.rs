// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Fuzzes the APFS writer: a script of operations (create, folder, remove,
//! rename, overwrite, attributes, clone, extended attribute, commit, a
//! cancelled copy) on an in-memory `mkapfs` container whose populated blocks
//! the input may patch, then close, the checker, a read mount and a read of
//! every file. Errors are fine; a panic or a hang is the bug.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    atlas_apfs::fuzzing::write_sequence(data);
});
