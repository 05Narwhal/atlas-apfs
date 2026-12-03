// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The cipher of an unlocked volume: AES-128-XTS with the VEK, in 512-byte
//! data units numbered by physical address. A file-system tree node at block
//! `p` starts at unit `p * block_size / 512`; a file extent starts at unit
//! `crypto_id * block_size / 512`, the block its data was first written to
//! (both measured on a published sample).

use atlas_luks::xts::Xts;

/// Bytes in one XTS data unit.
pub(crate) const UNIT: usize = 512;

/// A volume's data cipher.
pub(crate) struct VolumeCipher {
    xts: Xts,
    /// 512-byte units in a block.
    per_block: u64,
    /// The node cache's address space for blocks this cipher decrypted.
    pub space: u16,
}

impl VolumeCipher {
    /// A cipher for the 32-byte `vek` of a volume with `block_size` blocks.
    pub fn new(vek: &[u8], block_size: u32, space: u16) -> Option<Self> {
        if vek.len() != 32 {
            return None;
        }
        Some(Self {
            xts: Xts::new(vek)?,
            per_block: u64::from(block_size).checked_div(512)?,
            space,
        })
    }

    /// The first data unit of block `block`. `None` past the end of the
    /// numbering.
    pub fn first_unit(&self, block: u64) -> Option<u64> {
        block.checked_mul(self.per_block)
    }

    /// Decrypts `data`, whole 512-byte units starting with unit `first`.
    pub fn decrypt(&self, first: u64, data: &mut [u8]) {
        let mut unit = first;
        for sector in data.chunks_mut(UNIT) {
            self.xts.decrypt_sector(unit, sector);
            unit = unit.wrapping_add(1);
        }
    }

    /// The inverse of [`Self::decrypt`].
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the tests build volumes with it; the writer will")
    )]
    pub fn encrypt(&self, first: u64, data: &mut [u8]) {
        let mut unit = first;
        for sector in data.chunks_mut(UNIT) {
            self.xts
                .encrypt_with_tweak(atlas_luks::xts::tweak_of(unit), sector);
            unit = unit.wrapping_add(1);
        }
    }
}
