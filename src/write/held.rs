// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Julian A. Loy.
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Streams of a writable volume that are read while the volume is written.
//!
//! An open stream knows the blocks it reads. They stay its content until the space manager hands
//! one of them out again, which is before anything can be written over it: the stream is marked
//! there, and every read that ends afterwards fails instead of giving another file's bytes. No
//! read holds the writer, so a copy from one volume of a container into another never waits on
//! itself.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use super::volume::Shared;
use atlas_fs_core::error::{Error, IoContext, Result};
use atlas_fs_core::io::block::BlockSource;

/// The blocks one open stream reads, and whether one has been handed out since.
#[derive(Debug)]
pub(crate) struct HeldBlocks {
    /// `(first, end)` block ranges, sorted and merged.
    runs: Vec<(u64, u64)>,
    reused: AtomicBool,
}

impl HeldBlocks {
    /// `runs` are `(first block, count)`, in any order.
    pub fn new(mut runs: Vec<(u64, u64)>) -> Self {
        runs.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(runs.len());
        for (first, count) in runs {
            let end = first.saturating_add(count);
            match merged.last_mut() {
                Some(last) if first <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((first, end)),
            }
        }
        Self {
            runs: merged,
            reused: AtomicBool::new(false),
        }
    }

    /// Marks the stream if `[first, first + count)` is one of its blocks.
    fn taken(&self, first: u64, count: u64) {
        let at = self.runs.partition_point(|&(_, end)| end <= first);
        if self
            .runs
            .get(at)
            .is_some_and(|&(start, _)| start < first.saturating_add(count))
        {
            self.reused.store(true, Ordering::SeqCst);
        }
    }
}

/// The streams being read, told of every allocation.
#[derive(Debug, Default)]
pub(crate) struct Holds(Vec<Weak<HeldBlocks>>);

impl Holds {
    pub fn add(&mut self, held: &Arc<HeldBlocks>) {
        self.0.retain(|h| h.strong_count() > 0);
        self.0.push(Arc::downgrade(held));
    }

    pub fn taken(&mut self, first: u64, count: u64) {
        self.0
            .retain(|h| h.upgrade().inspect(|h| h.taken(first, count)).is_some());
    }
}

/// A stream of a writable volume.
pub(crate) struct HeldSource {
    pub inner: Arc<dyn BlockSource>,
    pub held: Arc<HeldBlocks>,
    pub shared: Arc<Shared>,
}

impl HeldSource {
    /// `read` came out of the stream's blocks only if, after it, they are still the stream's.
    fn checked(&self, offset: u64, len: usize, read: Result<()>) -> Result<()> {
        // A closed writer marks nothing more, and the next one knows nothing of this stream.
        let why = if self.held.reused.load(Ordering::SeqCst) {
            "the file was changed or removed while it was being read: open it again"
        } else if self.shared.closed.load(Ordering::SeqCst) {
            "writing was turned off while the file was being read, so it may have changed: open it again"
        } else {
            return read;
        };
        Err(Error::io(
            IoContext::Read {
                offset,
                len: u64::try_from(len).unwrap_or(u64::MAX),
            },
            io::Error::other(why),
        ))
    }
}

impl BlockSource for HeldSource {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn sector_size(&self) -> u32 {
        self.inner.sector_size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let read = self.inner.read_at(offset, buf);
        self.checked(offset, buf.len(), read)
    }

    fn read_bulk(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let read = self.inner.read_bulk(offset, buf);
        self.checked(offset, buf.len(), read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_allocation_inside_the_runs_marks_the_stream() {
        let marked = |first, count| {
            // Out of order and touching: (10..20) and (30..31).
            let h = HeldBlocks::new(vec![(30, 1), (15, 5), (10, 5)]);
            h.taken(first, count);
            h.reused.load(Ordering::SeqCst)
        };
        assert!(!marked(0, 10));
        assert!(!marked(20, 10));
        assert!(!marked(31, u64::MAX));
        assert!(marked(9, 2));
        assert!(marked(19, 1));
        assert!(marked(20, 11));
        assert!(marked(30, 1));
    }
}
