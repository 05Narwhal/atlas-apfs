# Changelog

## Unreleased

- `FileSystem::capabilities`, `volume_uuid` (the volume's UUID), `link_count` (the inode's) and `health`: the mount runs the write mount's checks of the container and the volume's superblock and keeps what they say.
- A listing of a writable volume is read a batch at a time again, resuming by name after a commit, instead of whole before the first batch: a folder of 100,000 entries shows its first 1,024 in about 14 ms instead of 0.5 s (Y5 N5d).
- A stream of a writable volume held while its file was removed or overwritten could read blocks already used again, giving another file's bytes without an error. It now reads the old content while its blocks are untouched and fails once one is handed out again, or once the writer is closed (Y5 N5d).
- A listing or scan of a writable volume held across later writes read blocks that had been freed and used again (errors, or entries silently missing). A listing is now read whole when it is made, a scan in steps it resumes, and every other read holds the writer while it walks the tree (Y5 N5b).
- `rename_name`: one name of a file with several names is renamed or moved; the others stay (Y5 N5b).
- The allocator's next fit wraps round to the free runs before its cursor instead of going straight to the largest runs (Y5 N5b).
- `FileSystem::holes` for sparse files, and `create_file_with` keeps the owner and mode given (it dropped them) (Y5 N5b).
- Fusion Drives: `mount_fusion` and `mount_fusion_with` read an APFS container over its two devices, an SSD and a hard drive in either order, read only. Second-tier block addresses, the middle tree's newer copies (dirty and tenant entries) and a refusal of a write-back cache with entries not written back (`FusionOptions::allow_unflushed_cache` to read anyway). Built and tested on images made from Apple's reference; no oracle, no Mac (Y5 W1).
- Opening one device of a Fusion container now says the other device is missing.
- A snapshot opened through a writable volume is mounted again after each commit: the volume's object map is copied on write, so a view held on the old one read blocks that had since been reused (errors, or wrong data) once the volume was written on (Y5 N3).

## 26.1.1-a

- Licence: MPL-2.0. The releases up to 26.0.x were published under MIT OR Apache-2.0 and keep that licence; the version moves to 26.1.1-a so the new licence is on crates.io.
- Software-encrypted volumes are read: keybags, password and personal recovery key unlock, the password hint.

## 26.0.2-a

Crate metadata: the documentation link now points to https://disk-atlas.julianloy.com/docs and the homepage field is removed. No code changes.

## 26.0.1-a

- Initial release, extracted from Disk Atlas: APFS containers: checkpoints, object maps, volumes, snapshots, sealed volumes, extended attributes and decmpfs compression.
