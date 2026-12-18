// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Julian A. Loy.
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Opens arbitrary bytes as the two devices of an APFS Fusion Drive (a
//! little-endian `u32` length, the main device of that length, then the second
//! device) and reads every file it can list. Errors are fine; a panic or a
//! hang is the bug.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    atlas_apfs::fuzzing::fusion(data);
});
