// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Fuzzes the APFS keybag parser and the wrapped keys inside its entries
//! (the bytes after decryption and the checksum). Errors are fine; a panic is
//! the bug.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    atlas_apfs::fuzzing::keybag(data);
});
