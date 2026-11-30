// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The writable mount (design `y3-apfs-write.md` §2, §3): one writer per
//! container, the container and volume refusals, and the commit controls.
//!
//! [`mount_writable`] opens the container for writing (the container-level
//! refusals are a [`Error::ReadOnly`] with the reason shown to the person).
//! Each volume it holds says whether it may be written, and why not.
//! Nothing is written until a transaction commits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::tx::{ContainerWriter, read_only};
use super::volume::{Shared, VolumeWrite};
use crate::bytes::le_u64;
use crate::check::{CheckReport, check};
use crate::volume::{ApfsSuperblock, check_features};
use atlas_fs_core::error::Result;
use atlas_fs_core::io::block::BlockTarget;

/// Settings of a writable mount. None yet; the type keeps the signature stable.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct WriteOptions {}

/// A volume of a writable container.
#[derive(Debug, Clone)]
pub struct WriteVolume {
    /// The volume's name.
    pub name: String,
    /// Its virtual object id in the container.
    pub oid: u64,
    /// `None` when the volume may be written; else the reason, in words the
    /// app shows as is.
    pub refusal: Option<String>,
}

/// An APFS container opened for writing.
pub struct ApfsWrite {
    shared: Arc<Shared>,
    volumes: Vec<WriteVolume>,
}

/// Opens the container in `target` for writing.
///
/// Fails with [`atlas_fs_core::error::Error::ReadOnly`] (and the reason) for
/// a container that must stay read-only; nothing is written either way.
pub fn mount_writable(target: Arc<dyn BlockTarget>, _options: WriteOptions) -> Result<ApfsWrite> {
    let mut w = ContainerWriter::open(Arc::clone(&target))?;
    let mut volumes = Vec::new();
    for oid in w.fs_oids() {
        let raw = w.volume_superblock(oid)?;
        let sb = ApfsSuperblock::parse(&raw, 0, w.xid());
        volumes.push(match sb {
            Ok(sb) => WriteVolume {
                name: sb.name.clone(),
                oid,
                refusal: volume_refusal(&sb, &raw).map(str::to_owned),
            },
            Err(_) => WriteVolume {
                name: String::new(),
                oid,
                refusal: Some("This volume cannot be read".into()),
            },
        });
    }
    Ok(ApfsWrite {
        shared: Arc::new(Shared {
            writer: Mutex::new(w),
            target,
            closed: AtomicBool::new(false),
        }),
        volumes,
    })
}

/// Why a volume may not be written, from its superblock (design §3).
fn volume_refusal(sb: &ApfsSuperblock, raw: &[u8]) -> Option<&'static str> {
    // `apfs_incompatible_features` the writer knows how to keep correct.
    const NOT_WRITTEN: u64 = 0x4 | 0x10 | 0x100;
    if sb.encrypted() {
        return Some("Encrypted APFS volumes are read-only");
    }
    if sb.incompatible & 0x20 != 0 {
        return Some("This is a Mac system volume: read-only");
    }
    if sb.role != 0 {
        return Some(if sb.role == 0x180 {
            "Time Machine backups are read-only"
        } else {
            "This is a Mac system volume: read-only"
        });
    }
    if sb.incompatible & NOT_WRITTEN != 0 {
        return Some("This volume uses a feature Disk Atlas does not write");
    }
    if check_features(sb).is_err() {
        return Some("This volume uses a newer feature than Disk Atlas knows");
    }
    // `apfs_readonly_compatible_features`: the reader ignores them, a writer may not.
    if le_u64(raw, 48).unwrap_or(1) != 0 {
        return Some("This volume uses a newer feature than Disk Atlas knows");
    }
    None
}

impl ApfsWrite {
    /// The volumes of the container, with whether each may be written.
    pub fn volumes(&self) -> &[WriteVolume] {
        &self.volumes
    }

    /// The transaction id of the newest checkpoint on the disk.
    pub fn xid(&self) -> u64 {
        self.lock().xid()
    }

    /// Commits the open transaction, if it has changes. Returns the new
    /// checkpoint's xid.
    pub fn commit(&self) -> Result<Option<u64>> {
        self.lock().commit(false)
    }

    /// Commits when the transaction has been open for a second or holds 64
    /// MiB of changes (design §2); the caller polls this while it works.
    pub fn commit_if_due(&self) -> Result<Option<u64>> {
        let mut w = self.lock();
        if w.commit_due() {
            w.commit(false)
        } else {
            Ok(None)
        }
    }

    /// Commits and ends the mount: the volumes taken from it refuse further writes.
    pub fn close(self) -> Result<()> {
        self.shared.closed.store(true, Ordering::Release);
        self.lock().commit(false).map(|_| ())
    }

    /// The volume number `index` (see [`Self::volumes`]) as a file system
    /// that can be written. A volume the container refuses says why.
    pub fn volume(&self, index: usize) -> Result<Arc<VolumeWrite>> {
        self.require_writable(index)?;
        let oid = self.volumes[index].oid;
        VolumeWrite::open(Arc::clone(&self.shared), index, oid)
    }

    /// Runs our checker on the container as it is on the disk now.
    pub fn check(&self) -> Result<CheckReport> {
        check(self.target_as_source())
    }

    fn target_as_source(&self) -> Arc<dyn atlas_fs_core::io::block::BlockSource> {
        self.shared.target.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ContainerWriter> {
        self.shared.lock()
    }

    /// Used by the operations (unit A4): the refusal of a volume as an error.
    pub(crate) fn require_writable(&self, index: usize) -> Result<()> {
        match self.volumes.get(index) {
            Some(v) => match &v.refusal {
                None => Ok(()),
                Some(r) => Err(read_only_owned(r)),
            },
            None => Err(read_only("There is no such volume")),
        }
    }
}

fn read_only_owned(reason: &str) -> atlas_fs_core::error::Error {
    atlas_fs_core::error::Error::ReadOnly {
        reason: reason.to_owned().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::testkit::Sparse;

    #[test]
    fn the_fixture_volume_may_be_written_and_the_commit_controls_work() {
        let t = Sparse::fixture();
        let w = mount_writable(t.clone(), WriteOptions::default()).unwrap();
        assert_eq!(w.volumes().len(), 1);
        assert_eq!(w.volumes()[0].name, "T");
        assert_eq!(w.volumes()[0].refusal, None);
        assert_eq!(w.xid(), 1);
        assert_eq!(w.commit().unwrap(), None);
        assert_eq!(w.commit_if_due().unwrap(), None);
        assert!(w.check().unwrap().is_clean());
        assert!(w.require_writable(0).is_ok());
        assert!(w.require_writable(1).is_err());
        w.close().unwrap();
    }

    #[test]
    fn volumes_the_design_refuses_say_why() {
        let t = Sparse::fixture();
        let mut cw = ContainerWriter::open(t).unwrap();
        let raw = cw.volume_superblock(1026).unwrap();
        let refusal = |edit: &dyn Fn(&mut Vec<u8>)| {
            let mut r = raw.clone();
            edit(&mut r);
            let sb = ApfsSuperblock::parse(&r, 0, 1).unwrap();
            volume_refusal(&sb, &r)
        };
        assert_eq!(refusal(&|_| {}), None);
        // Encrypted: `APFS_FS_UNENCRYPTED` clear.
        assert_eq!(
            refusal(&|r| r[264..272].copy_from_slice(&0u64.to_le_bytes())),
            Some("Encrypted APFS volumes are read-only")
        );
        // Sealed, a system role, the backup role, a feature not written, an unknown one.
        let unenc = |r: &mut Vec<u8>| r[264..272].copy_from_slice(&1u64.to_le_bytes());
        let _ = unenc;
        assert!(refusal(&|r| r[56..64].copy_from_slice(&0x20u64.to_le_bytes())).is_some());
        assert_eq!(
            refusal(&|r| r[964..966].copy_from_slice(&0x180u16.to_le_bytes())),
            Some("Time Machine backups are read-only")
        );
        assert!(refusal(&|r| r[964..966].copy_from_slice(&1u16.to_le_bytes())).is_some());
        assert!(refusal(&|r| r[56..64].copy_from_slice(&0x100u64.to_le_bytes())).is_some());
        assert!(refusal(&|r| r[56..64].copy_from_slice(&0x1000u64.to_le_bytes())).is_some());
        // A read-only-compatible feature the reader ignores.
        assert!(refusal(&|r| r[48..56].copy_from_slice(&1u64.to_le_bytes())).is_some());
    }
}
