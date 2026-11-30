// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The APFS writer (design `y3-apfs-write.md`): built unit by unit, wired to
//! the public API in A3 and A7. Until then it is reached by tests only.

pub(crate) mod btree;
pub(crate) mod checkpoint;
pub(crate) mod clone;
pub(crate) mod files;
pub(crate) mod fold_table;
pub(crate) mod freequeue;
pub(crate) mod fs;
pub(crate) mod hash;
pub(crate) mod links;
pub(crate) mod mount;
pub(crate) mod omap;
pub(crate) mod recs;
#[cfg(test)]
pub(crate) mod snapshot;
pub(crate) mod spaceman;
pub(crate) mod sparse;
#[cfg(test)]
pub(crate) mod testkit;
pub(crate) mod tx;
pub(crate) mod volume;
pub(crate) mod xattr;
