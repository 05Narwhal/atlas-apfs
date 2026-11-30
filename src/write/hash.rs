// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Directory name hashing and the name order (design `y3-apfs-write.md` §5.4).
//!
//! Volumes that ignore case or normalisation key their directory records by
//! `name_len_and_hash`: the length in bytes with the NUL (10 bits) and a
//! 22-bit hash of the folded name. Measured on `mkapfs` volumes (design
//! "Changes during build", A1): CRC-32C (Castagnoli, reflected 0x82F63B78),
//! start value 0xFFFFFFFF, **no final complement**, over the UTF-32LE code
//! points of the folded name without the NUL, the low 22 bits.
//!
//! The folded name is the canonical decomposition (NFD) of the name and, on
//! a case-insensitive volume, its full Unicode case folding, taken as
//! "NFD, fold, NFD" (Unicode's canonical caseless match, D145), so two names
//! the volume treats as the same name fold to the same text.

use std::cmp::Ordering;

use caseless::default_case_fold_str;
use unicode_normalization::UnicodeNormalization;

/// Bits of the hash in `name_len_and_hash`.
const HASH_BITS: u32 = 22;
/// Bits of the length.
const LEN_BITS: u32 = 10;
/// Longest name stored, with its NUL (`LEN_BITS`).
pub(crate) const MAX_NAME_BYTES: usize = 255;

const fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 {
                (c >> 1) ^ 0x82F6_3B78
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static CRC: [u32; 256] = crc_table();

/// How a volume compares names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NameRules {
    /// Directory keys carry a hash (case- or normalisation-insensitive).
    pub hashed: bool,
    /// Case is folded.
    pub case_fold: bool,
}

/// The folded form of `name`: what the hash and the duplicate check use.
pub(crate) fn folded(name: &str, case_fold: bool) -> String {
    if case_fold {
        let d: String = name.nfd().collect();
        default_case_fold_str(&d).nfd().collect()
    } else {
        name.nfd().collect()
    }
}

/// The 22-bit hash of the folded name.
pub(crate) fn name_hash(name: &str, case_fold: bool) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for c in folded(name, case_fold).chars() {
        for b in u32::from(c).to_le_bytes() {
            crc = CRC[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
        }
    }
    crc & ((1 << HASH_BITS) - 1)
}

/// `name_len_and_hash` for `name` (the length counts the NUL).
pub(crate) fn len_and_hash(name: &str, case_fold: bool) -> u32 {
    let len = u32::try_from(name.len() + 1).unwrap_or(u32::MAX) & ((1 << LEN_BITS) - 1);
    (name_hash(name, case_fold) << LEN_BITS) | len
}

/// The key of a directory record: header, then hash and length (hashed
/// volumes) or length, then the name and its NUL.
pub(crate) fn drec_key(parent: u64, name: &str, rules: NameRules) -> Vec<u8> {
    let mut k = (parent | (9u64 << 60)).to_le_bytes().to_vec();
    if rules.hashed {
        k.extend_from_slice(&len_and_hash(name, rules.case_fold).to_le_bytes());
    } else {
        k.extend_from_slice(
            &u16::try_from(name.len() + 1)
                .unwrap_or(u16::MAX)
                .to_le_bytes(),
        );
    }
    k.extend_from_slice(name.as_bytes());
    k.push(0);
    k
}

/// True when the two names are one name on a volume with these rules.
pub(crate) fn same_name(a: &str, b: &str, rules: NameRules) -> bool {
    if rules.hashed {
        folded(a, rules.case_fold) == folded(b, rules.case_fold)
    } else {
        a == b
    }
}

/// Orders the names of two directory records of one folder: by the hashed
/// length-and-hash word, then by the stored bytes.
pub(crate) fn cmp_drec(a: &[u8], b: &[u8], hashed: bool) -> Ordering {
    let name = |k: &[u8]| -> (u32, Vec<u8>) {
        if hashed {
            let w = k
                .get(8..12)
                .and_then(|s| s.try_into().ok())
                .map_or(0, u32::from_le_bytes);
            (w, k.get(12..).unwrap_or(&[]).to_vec())
        } else {
            (0, k.get(10..).unwrap_or(&[]).to_vec())
        }
    };
    name(a).cmp(&name(b))
}

/// Why a name cannot be stored (design §6.2), or `None` when it can.
pub(crate) fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("A name cannot be empty")
    } else if name.len() + 1 > MAX_NAME_BYTES {
        Some("A name can be at most 254 bytes")
    } else if name.contains('\0') || name.contains('/') {
        Some("A name cannot contain a slash or a NUL")
    } else if name == "." || name == ".." {
        Some("A name cannot be . or ..")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_hashes_measured_on_mkapfs() {
        // design "Changes during build", A1.
        assert_eq!(name_hash("private-dir", true), 0x2b29a3);
        assert_eq!(name_hash("root", true), 0x2d9c79);
        assert_eq!(len_and_hash("private-dir", false) & 0x3FF, 12);
    }

    #[test]
    fn case_and_normalisation_fold_together() {
        let r = |s: &str| name_hash(s, true);
        assert_eq!(r("ABC"), r("abc"));
        assert_eq!(r("caf\u{e9}"), r("cafe\u{301}"));
        assert_eq!(r("Stra\u{df}e"), r("STRASSE"));
        assert_ne!(name_hash("ABC", false), name_hash("abc", false));
        assert_eq!(
            name_hash("caf\u{e9}", false),
            name_hash("cafe\u{301}", false)
        );
    }

    #[test]
    fn names_are_checked() {
        assert!(name_problem("a").is_none());
        assert!(name_problem(&"x".repeat(254)).is_none());
        assert!(name_problem(&"x".repeat(255)).is_some());
        for bad in ["", ".", "..", "a/b", "a\0b"] {
            assert!(name_problem(bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    fn the_key_is_the_reader_s_key() {
        let k = drec_key(
            2,
            "root",
            NameRules {
                hashed: true,
                case_fold: true,
            },
        );
        assert_eq!(crate::records::drec_name(&k, true), Some(&b"root\0"[..]));
    }
}
