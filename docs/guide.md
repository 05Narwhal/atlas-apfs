## Opening a container

An APFS container holds one or more volumes that share its free space. [`mount`] opens the container and every volume in it, in the container's slot order. It only reads.

```rust,no_run
use std::path::Path;
use std::sync::Arc;

use atlas_fs_core::fs::{FileSystem, VolumeState};
use atlas_fs_core::io::file::FileSource;

# fn main() -> Result<(), atlas_fs_core::error::Error> {
let source = Arc::new(FileSource::open(Path::new("container.img"))?);
for volume in atlas_apfs::mount(source)? {
    match volume.state {
        VolumeState::Ready(fs) => println!("{}: {}", volume.name, fs.info().name),
        VolumeState::Locked(locked) => println!("{}: locked, hint {:?}", volume.name, locked.hint()),
        VolumeState::Failed(e) => println!("{}: {e}", volume.name),
        _ => println!("{}: not opened", volume.name),
    }
}
# Ok(())
# }
```

The source is the container itself: a partition of a disk, or an image that holds only the container. To find the partition in a whole disk image, read its partition table with `atlas-partition` first.

### What opening does

- Takes the superblock of the **newest checkpoint that verifies**, so a container that lost its last checkpoint opens at the one before.
- Reads the container's object map and shares one node cache between the volumes.
- Opens each volume and gives it a role where APFS has one: system, data, preboot, recovery or VM.

### What is refused

`mount` fails only when the container itself cannot be opened, for example:

- a pre-release (version 1) container;
- a container with an incompatible feature this crate does not know;
- a checkpoint area that is not contiguous;
- one half of a Fusion Drive on its own (see [`mount_fusion`]).

A volume that cannot be read is [`VolumeState::Failed`](atlas_fs_core::fs::VolumeState::Failed) beside the others, so one bad volume does not hide the rest. That includes a volume with a feature newer than the reader, a volume part-way through changing its encryption, and a volume whose keys only its own Mac holds.

## Reading files and folders

A ready volume implements [`FileSystem`](atlas_fs_core::fs::FileSystem). Folders are read in batches, and a file's content is a [`BlockSource`](atlas_fs_core::io::block::BlockSource) you read at any offset.

```rust,no_run
use atlas_fs_core::error::Result;
use atlas_fs_core::fs::{DirBatch, DirProgress, FileSystem, NodeKind, Stream};
use atlas_fs_core::io::block::BlockSource;

fn print_root(fs: &dyn FileSystem) -> Result<()> {
    let mut listing = fs.read_dir(fs.root())?;
    let mut batch = DirBatch::new();
    loop {
        batch.clear();
        let progress = listing.next_batch(&mut batch, 256)?;
        for entry in batch.iter() {
            println!("{}", entry.name);
            if entry.kind == NodeKind::File {
                let content = fs.open(entry.node, Stream::Data)?;
                let mut head = vec![0; content.len().min(16) as usize];
                content.read_at(0, &mut head)?;
            }
        }
        if progress == DirProgress::Done {
            return Ok(());
        }
    }
}
```

Besides listings and content, a volume answers:

| Question | Call |
|---|---|
| Find one name in a folder | `lookup` |
| Size, dates and kind | `metadata` |
| Extended attributes | `xattrs`, `read_xattr` |
| The resource fork | `open(node, Stream::Resource)` |
| Where the holes of a sparse file are | `holes` |
| How many names a file has | `link_count` |
| Every entry of the volume, for an index | `scan` |
| Volume name, size and free space | `info`, `volume_uuid` |

Names follow the volume: a case-insensitive volume finds `Notes.txt` when you ask for `notes.txt`, and composed and decomposed forms of a name are the same name where the volume says so.

## Compressed, sparse and cloned files

**Compressed files** (decmpfs, as macOS writes system and application files) read as their plain content through `Stream::Data`. The zlib, LZVN and LZFSE types are decoded by `atlas-hfsplus`, which shares the format with HFS+.

**Sparse files** read with zeros in their holes; `holes` lists the ranges so that a copy can keep them.

**Clones** share blocks between files. A clone reads like any other file, and writing one of the two never changes the other.

**Sealed volumes** (the system volume of recent macOS) are read through their file extent tree. They are never written.

## Snapshots

`snapshots` lists a volume's snapshots, and `open_snapshot` opens one as a file system of its own, as the volume was when it was taken.

```rust,no_run
use std::ops::ControlFlow;

use atlas_fs_core::error::Result;
use atlas_fs_core::fs::FileSystem;

fn open_newest_snapshot(fs: &dyn FileSystem) -> Result<()> {
    let snapshots = fs.snapshots()?;
    for snapshot in &snapshots {
        println!("{} {}", snapshot.id, snapshot.name);
    }
    if let Some(snapshot) = snapshots.last() {
        let then = fs.open_snapshot(snapshot.id)?;
        let summary = then.scan(&mut |_| ControlFlow::Continue(()))?;
        println!("{} entries", summary.entries);
    }
    Ok(())
}
```

A snapshot is read only. To restore a file, copy it out of the snapshot, or into the live volume. The writer keeps every snapshot unchanged while it writes the volume, and it never creates or deletes one.

## Encrypted volumes

A volume encrypted in software (*APFS (Encrypted)*, as Disk Utility makes it on external disks) is [`VolumeState::Locked`](atlas_fs_core::fs::VolumeState::Locked). It opens with its password or its personal recovery key.

```rust,no_run
use std::sync::Arc;

use atlas_fs_core::error::{Error, Result};
use atlas_fs_core::fs::{ContainerVolume, FileSystem, VolumeState};

fn unlock(volume: ContainerVolume, secret: &str) -> Result<Arc<dyn FileSystem>> {
    match volume.state {
        VolumeState::Ready(fs) => Ok(fs),
        // A wrong secret is `Error::WrongPassword`.
        VolumeState::Locked(locked) => locked.unlock(secret),
        VolumeState::Failed(e) => Err(e),
        _ => Err(Error::unsupported("a volume state this program does not know")),
    }
}
```

The key chain is the one in Apple's *APFS Reference*: the password unwraps a key encryption key from the volume keybag, which unwraps the volume key from the container keybag. Keys live in buffers that are wiped when dropped.

Not supported:

- volumes whose keys a Mac's Secure Enclave holds (the internal disks of Macs with Apple silicon or a T2 chip);
- institutional and iCloud recovery keys, which nobody types;
- a volume in the middle of being encrypted or decrypted.

## Fusion Drives

A Fusion Drive is one container over an SSD and a hard drive. [`mount_fusion`] takes both devices, in either order, and reads them as one container. [`fusion_set`] tells which devices belong together: both halves give the same identifier.

```rust,no_run
use std::path::Path;
use std::sync::Arc;

use atlas_fs_core::io::file::FileSource;

# fn main() -> Result<(), atlas_fs_core::error::Error> {
let ssd = Arc::new(FileSource::open(Path::new("ssd.img"))?);
let hdd = Arc::new(FileSource::open(Path::new("hdd.img"))?);
assert_eq!(atlas_apfs::fusion_set(&*ssd)?, atlas_apfs::fusion_set(&*hdd)?);
let volumes = atlas_apfs::mount_fusion(ssd, hdd)?;
println!("{} volumes", volumes.len());
# Ok(())
# }
```

Blocks the SSD holds a newer copy of are read from the SSD. A write-back cache with entries not yet written to the hard drive is refused; [`mount_fusion_with`] and [`FusionOptions`] can open it anyway.

Fusion support has been built and tested on images made from Apple's reference. No Mac made them, so it has not been checked against a real Fusion Drive. A Fusion container is never written.

## Writing

> Writing is experimental. No Mac has checked a volume this crate wrote. Keep a copy of anything that matters.

[`mount_writable`] takes a [`BlockTarget`](atlas_fs_core::io::block::BlockTarget). One writer serves every volume of the container. [`ApfsWrite::volumes`] says which volumes may be written and, for the others, why not.

```rust,no_run
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;

use atlas_fs_core::fs::{FileSystem, FileSystemWrite, NewTimes};
use atlas_fs_core::io::file::FileTarget;

# fn main() -> Result<(), atlas_fs_core::error::Error> {
let target = Arc::new(FileTarget::open(Path::new("container.img"))?);
let container = atlas_apfs::mount_writable(target, atlas_apfs::WriteOptions::default())?;
for (index, volume) in container.volumes().iter().enumerate() {
    println!("{index} {}: {:?}", volume.name, volume.refusal);
}

let volume = container.volume(0)?;
let times = NewTimes::default();
let folder = volume.create_dir(volume.root(), "Reports", &times)?;
let text = b"Hello from atlas-apfs\n";
volume.create_file(folder, "hello.txt", &mut &text[..], text.len() as u64, &times, &mut |_| {
    ControlFlow::Continue(())
})?;
container.close()?;
# Ok(())
# }
```

### When changes reach the disk

Operations collect in an open transaction, and a commit writes a new checkpoint. Call [`ApfsWrite::commit`], or [`ApfsWrite::commit_if_due`] while you work (it commits once the transaction is a second old or holds 64 MiB of changes), and always end with [`ApfsWrite::close`]. A `batch` of the [`FileSystemWrite`](atlas_fs_core::fs::FileSystemWrite) trait commits when it ends. A read through a writable volume commits first, so it always shows what was just written.

A checkpoint is written beside the old one, never over it: if the write stops half way, the container opens at the last commit. The tests replay every prefix of the write log to check this.

### Encrypted volumes

An encrypted volume is listed as locked. [`ApfsWrite::unlock`] takes its password or recovery key and returns it writable; everything written to it is encrypted.

### What is never written

[`write_check`] answers these without writing anything:

- a container that was not ejected cleanly, or is still deleting something;
- a damaged free-space map, or an image shorter than its container;
- Fusion containers;
- system, sealed and Time Machine backup volumes;
- every volume of a container in which one volume reserves space for itself;
- features this crate does not know.

## Files, folders, links and attributes

A writable volume implements [`FileSystemWrite`](atlas_fs_core::fs::FileSystemWrite):

| Operation | Call | Notes |
|---|---|---|
| New folder, new file | `create_dir`, `create_file` | `create_file_with` also keeps holes, owner and permissions |
| Replace a file's content | `overwrite` | files only |
| Rename and move | `rename` | within one volume |
| Remove | `remove` | |
| Hard links | `link`, `remove_name`, `rename_name` | folders cannot have a second name |
| Clone | `clone_file` | shares blocks within a volume; a file of more than 4,096 extents is refused |
| Symbolic link | `create_link` | targets of up to 1,023 bytes; junctions do not exist in APFS |
| Extended attributes | `write_xattr`, `remove_xattr` | names of up to 127 bytes |
| Dates | `set_times` | |
| Hidden and read-only | `set_attributes` | the BSD flags `UF_HIDDEN` and `UF_IMMUTABLE` |

Sparse files stay sparse when `create_file_with` is told where the holes are. New files are written uncompressed. Ask `write_support` what a given item allows before offering it to a person.

## Checking a container

[`check::check`] reads a container the way a second implementation would, from the disk alone, and reports everything it finds wrong: every checkpoint in the ring, the object maps, the structure and key order of every tree, directory and link counts, extent references against file extents, and the space bitmaps against every block reached. It never writes.

```rust,no_run
use std::path::Path;
use std::sync::Arc;

use atlas_fs_core::io::file::FileSource;

# fn main() -> Result<(), atlas_fs_core::error::Error> {
let source = Arc::new(FileSource::open(Path::new("container.img"))?);
let report = atlas_apfs::check::check(source)?;
for error in &report.errors {
    println!("{error}");
}
for skipped in &report.unchecked {
    println!("not checked: {skipped}");
}
println!("clean: {}", report.is_clean());
# Ok(())
# }
```

The files of a locked volume cannot be checked, and the report says so. [`ApfsWrite::check`] includes the volumes you have unlocked.

The check does not repair. Use First Aid on a Mac for a damaged container.

## Safety and limits

- **No `unsafe`.** The crate forbids it.
- **On-disk bytes are hostile.** Every length, offset and count read from a disk is checked before use. Damage is an error, never a panic, and no walk is unbounded: a container holds at most 100 volumes, a stream at most 4,000,000 extents.
- **Tested on generated images.** The test containers are made by `mkapfs` and by this crate's own builder; writes are checked with `apfsck` and with [`check::check`]. Encrypted writing is judged by our check and `libfsapfs`, because no outside checker can read it.
- **Not checked on a Mac.** Apple's `fsck_apfs` has not seen a volume this crate wrote.
- **Fuzzed.** The parsers and the writer have `cargo-fuzz` targets in `fuzz/`.

[`CAPABILITIES`] is the same information as data: each feature, read and write, and how it is known.
