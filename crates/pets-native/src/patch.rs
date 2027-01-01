//! Pure-logic helpers for code patches: the 16-byte absolute indirect jump (`FF 25`),
//! expected-byte verification and RIP range checks.
//!
//! # The 16-byte detour
//!
//! A hook site is overwritten with an absolute indirect jump that fits in [`DETOUR_LEN`] (16)
//! bytes:
//!
//! ```text
//! offset  bytes                             meaning
//! 0..6    FF 25 00 00 00 00                 jmp qword ptr [rip+0]
//! 6..14   <target: 8 bytes, little-endian>  absolute 64-bit destination
//! 14..16  CC CC                             int3 padding (0x90 NOP also accepted on decode)
//! ```
//!
//! [`encode_abs_jump`] builds those bytes and [`decode_abs_jump`] parses them back. Targets are
//! treated purely as bit patterns: no canonical-address check is made and nothing is ever
//! dereferenced here.
//!
//! # Verification helpers
//!
//! [`verify`] compares a site against expected bytes under a 0/1 mask (`1` = must equal,
//! `0` = ignored); an empty `expected`/`mask` pair is vacuously true. [`OriginalBytes`] bundles a
//! 16-byte snapshot with its mask, and [`diff_positions`] lists the offsets where two 16-byte
//! buffers differ. [`rip_in_range`] answers whether an instruction pointer lies in
//! `[start, start + len)` with explicit overflow handling.
//!
//! The Windows implementation of the threaded write path lives in [`crate::hook`].

/// Length, in bytes, of the absolute-jump detour written over a hook site.
pub const DETOUR_LEN: usize = 16;

/// Opcode prefix of the absolute indirect jump: `jmp qword ptr [rip + 0]`.
pub const JMP_PREFIX: [u8; 6] = [0xFF, 0x25, 0x00, 0x00, 0x00, 0x00];

/// Offset of the 8-byte little-endian target address inside the detour.
pub const TARGET_OFFSET: usize = 6;

/// Offset of the first padding byte inside the detour.
pub const PAD_OFFSET: usize = TARGET_OFFSET + 8;

/// Padding byte emitted by [`encode_abs_jump`] (`int3`).
pub const INT3: u8 = 0xCC;

/// Alternative padding byte accepted by [`decode_abs_jump`] (`nop`).
pub const NOP: u8 = 0x90;

/// Encode an absolute jump to `target` into [`DETOUR_LEN`] bytes.
///
/// Layout: [`JMP_PREFIX`] (6 bytes), the little-endian `target` (8 bytes), then two [`INT3`]
/// padding bytes. Any bit pattern is accepted as `target`.
pub fn encode_abs_jump(target: u64) -> [u8; DETOUR_LEN] {
    let mut out = [INT3; DETOUR_LEN];
    out[..JMP_PREFIX.len()].copy_from_slice(&JMP_PREFIX);
    out[TARGET_OFFSET..PAD_OFFSET].copy_from_slice(&target.to_le_bytes());
    out
}

/// Decode a detour produced by [`encode_abs_jump`].
///
/// Returns `None` unless `bytes` is exactly [`DETOUR_LEN`] long, starts with [`JMP_PREFIX`],
/// and both padding bytes are [`INT3`] or [`NOP`] (mixed padding is accepted).
pub fn decode_abs_jump(bytes: &[u8]) -> Option<u64> {
    if bytes.len() != DETOUR_LEN {
        return None;
    }
    if bytes[..JMP_PREFIX.len()] != JMP_PREFIX {
        return None;
    }
    if !bytes[PAD_OFFSET..].iter().all(|&b| b == INT3 || b == NOP) {
        return None;
    }
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[TARGET_OFFSET..PAD_OFFSET]);
    Some(u64::from_le_bytes(raw))
}

/// Length of the trampoline tail: `FF 25 00 00 00 00` plus the 8-byte return address.
pub const TRAMPOLINE_TAIL_LEN: usize = JMP_PREFIX.len() + 8;

/// Length of the relative jump (`E9 rel32`) used when chaining in front of another mod's hook.
pub const REL32_JUMP_LEN: usize = 5;

/// The detour encodings used by the Heavy Weight hooks (upstream `heavy_weight.cpp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetourKind {
    /// `FF 25 00 00 00 00 <target:8> 90 90` (16 bytes; upstream `hookSetter`).
    AbsIndirect16Nop,
    /// `FF 25 00 00 00 00 <target:8> CC CC` (16 bytes; upstream `hookAttrThunk`, legacy detour).
    AbsIndirect16Int3,
    /// `FF 25 00 00 00 00 <target:8>` (14 bytes; upstream `hookMakeText`).
    AbsIndirect14,
    /// `48 B8 <target:8> FF E0 90` (13 bytes; upstream `hookRow`: `mov rax, hook; jmp rax; nop`).
    MovRaxJmp13,
}

impl DetourKind {
    /// All four encodings.
    pub const ALL: [DetourKind; 4] = [
        DetourKind::AbsIndirect16Nop,
        DetourKind::AbsIndirect16Int3,
        DetourKind::AbsIndirect14,
        DetourKind::MovRaxJmp13,
    ];

    /// Number of site bytes overwritten by this encoding.
    pub const fn len(self) -> usize {
        match self {
            DetourKind::AbsIndirect16Nop | DetourKind::AbsIndirect16Int3 => DETOUR_LEN,
            DetourKind::AbsIndirect14 => 14,
            DetourKind::MovRaxJmp13 => 13,
        }
    }

    /// Encode the patch bytes jumping to `target`.
    pub fn encode(self, target: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len());
        match self {
            DetourKind::AbsIndirect16Nop | DetourKind::AbsIndirect16Int3 => {
                out.extend_from_slice(&encode_abs_jump(target));
                if self == DetourKind::AbsIndirect16Nop {
                    out[PAD_OFFSET..].copy_from_slice(&[NOP, NOP]);
                }
            }
            DetourKind::AbsIndirect14 => {
                out.extend_from_slice(&JMP_PREFIX);
                out.extend_from_slice(&target.to_le_bytes());
            }
            DetourKind::MovRaxJmp13 => {
                out.extend_from_slice(&[0x48, 0xB8]);
                out.extend_from_slice(&target.to_le_bytes());
                out.extend_from_slice(&[0xFF, 0xE0, 0x90]);
            }
        }
        out
    }

    /// Decode a patch produced by [`DetourKind::encode`] back into its target.
    pub fn decode(self, bytes: &[u8]) -> Option<u64> {
        if bytes.len() != self.len() {
            return None;
        }
        match self {
            DetourKind::AbsIndirect16Nop | DetourKind::AbsIndirect16Int3 => decode_abs_jump(bytes),
            DetourKind::AbsIndirect14 => {
                if bytes[..JMP_PREFIX.len()] != JMP_PREFIX {
                    return None;
                }
                let mut raw = [0u8; 8];
                raw.copy_from_slice(&bytes[TARGET_OFFSET..PAD_OFFSET]);
                Some(u64::from_le_bytes(raw))
            }
            DetourKind::MovRaxJmp13 => {
                if bytes[..2] != [0x48, 0xB8] || bytes[10..] != [0xFF, 0xE0, 0x90] {
                    return None;
                }
                let mut raw = [0u8; 8];
                raw.copy_from_slice(&bytes[2..10]);
                Some(u64::from_le_bytes(raw))
            }
        }
    }
}

/// Build the trampoline stub: the overwritten `original` bytes verbatim followed by
/// `FF 25 00 00 00 00` and the 8-byte `return_addr` (total `original.len() + 14` bytes).
///
/// The upstream stub for all four hooks has exactly this layout (setter 16+14 = 30 bytes,
/// text 14+14 = 28, row 13+14 = 27; the 64-byte block is never freed).
pub fn build_trampoline_len(original: &[u8], return_addr: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(original.len() + TRAMPOLINE_TAIL_LEN);
    out.extend_from_slice(original);
    out.extend_from_slice(&JMP_PREFIX);
    out.extend_from_slice(&return_addr.to_le_bytes());
    out
}

/// Return address of a trampoline built by [`build_trampoline_len`] for `copied` original bytes.
pub fn trampoline_return_target_len(bytes: &[u8], copied: usize) -> Option<u64> {
    if bytes.len() != copied + TRAMPOLINE_TAIL_LEN {
        return None;
    }
    if bytes[copied..copied + JMP_PREFIX.len()] != JMP_PREFIX {
        return None;
    }
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[copied + JMP_PREFIX.len()..]);
    Some(u64::from_le_bytes(raw))
}

/// Decode an `E9 rel32` jump at `site` into its absolute destination.
pub fn decode_rel32_jump(site: u64, bytes: &[u8]) -> Option<u64> {
    if bytes.len() < REL32_JUMP_LEN || bytes[0] != 0xE9 {
        return None;
    }
    let mut raw = [0u8; 4];
    raw.copy_from_slice(&bytes[1..5]);
    let rel = i32::from_le_bytes(raw);
    let dest = site as i128 + REL32_JUMP_LEN as i128 + rel as i128;
    if dest < 0 || dest > u64::MAX as i128 {
        None
    } else {
        Some(dest as u64)
    }
}

/// Encode an `E9 rel32` jump at `site` to `dest`, or `None` when `dest` is out of rel32 reach.
pub fn encode_rel32_jump(site: u64, dest: u64) -> Option<[u8; REL32_JUMP_LEN]> {
    let diff = dest as i128 - (site as i128 + REL32_JUMP_LEN as i128);
    if diff < i32::MIN as i128 || diff > i32::MAX as i128 {
        return None;
    }
    let mut out = [0u8; REL32_JUMP_LEN];
    out[0] = 0xE9;
    out[1..5].copy_from_slice(&(diff as i32).to_le_bytes());
    Some(out)
}

/// Whether `current` is another mod's `E9 rel32` hook in front of the game function whose
/// first bytes are `sig` (upstream `chainIn`: `cur[0] == E9` and `cur[5..] == sig[5..]`).
pub fn chain_signature_matches(current: &[u8], sig: &[u8]) -> bool {
    sig.len() >= REL32_JUMP_LEN
        && current.len() >= sig.len()
        && current[0] == 0xE9
        && current[5..sig.len()] == sig[5..]
}

/// Site verification used by detours: an empty `expected`/`mask` pair matches any bytes (the
/// legacy `install_detour` semantics), otherwise [`verify_masked`] applies.
pub fn site_matches(actual: &[u8], expected: &[u8], mask: &[u8]) -> bool {
    if expected.is_empty() && mask.is_empty() {
        return true;
    }
    verify_masked(actual, expected, mask)
}

/// Check `bytes` against `expected` under `mask`.
///
/// `1` in `mask` requires the bytes to be equal; `0` ignores the byte. Returns `false` when
/// `expected` and `mask` differ in length, when either is longer than [`DETOUR_LEN`], or when a
/// mask byte is neither `0` nor `1`. An empty `expected`/`mask` pair matches everything.
pub fn verify(bytes: &[u8; DETOUR_LEN], expected: &[u8], mask: &[u8]) -> bool {
    if expected.len() != mask.len() || expected.len() > DETOUR_LEN {
        return false;
    }
    if mask.iter().any(|&m| m > 1) {
        return false;
    }
    expected
        .iter()
        .zip(mask)
        .enumerate()
        .all(|(i, (&want, &m))| m == 0 || bytes[i] == want)
}

/// Check an arbitrary-length byte window against `expected` under `mask`.
///
/// Same mask semantics as [`verify`] (`1` compares, `0` ignores) without the 16-byte ceiling.
/// Unlike [`verify`], an empty `expected` never matches (a signature gate must require at
/// least one byte), and `actual` shorter than `expected` fails. Used for site signatures such
/// as the 15-byte row-field / 18-byte text patterns of the design doc (§3.2).
pub fn verify_masked(actual: &[u8], expected: &[u8], mask: &[u8]) -> bool {
    if expected.is_empty() || expected.len() != mask.len() || actual.len() < expected.len() {
        return false;
    }
    if mask.iter().any(|&m| m > 1) {
        return false;
    }
    expected
        .iter()
        .zip(mask)
        .enumerate()
        .all(|(i, (&want, &m))| m == 0 || actual[i] == want)
}

/// Offsets (ascending, `0..16`) at which two 16-byte buffers differ.
pub fn diff_positions(a: &[u8; DETOUR_LEN], b: &[u8; DETOUR_LEN]) -> Vec<usize> {
    (0..DETOUR_LEN).filter(|&i| a[i] != b[i]).collect()
}

/// Whether `rip` lies in `[start, start + len)`.
///
/// An empty range (`len == 0`) contains nothing. If `start + len` overflows `u64`, the range is
/// treated as extending to the top of the address space, so every `rip >= start` matches.
pub fn rip_in_range(rip: u64, start: u64, len: usize) -> bool {
    if len == 0 {
        return false;
    }
    match start.checked_add(len as u64) {
        Some(end) => rip >= start && rip < end,
        None => rip >= start,
    }
}

/// Whether `(start, len)` is an acceptable patch range: empty ranges are always valid, otherwise
/// `start` must be non-zero and `start + len` must not overflow `u64`.
pub fn is_valid_range(start: u64, len: usize) -> bool {
    len == 0 || (start != 0 && start.checked_add(len as u64).is_some())
}

/// A 16-byte snapshot of a hook site together with the per-byte match mask (`1` = must equal,
/// `0` = ignored). Convenience bundle around [`verify`] and [`diff_positions`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginalBytes {
    /// Expected bytes (only positions with `mask[i] == 1` are compared).
    pub bytes: [u8; DETOUR_LEN],
    /// Per-byte mask: `1` compares, `0` ignores.
    pub mask: [u8; DETOUR_LEN],
}

impl OriginalBytes {
    /// Snapshot that requires all 16 bytes to match.
    pub fn exact(bytes: [u8; DETOUR_LEN]) -> Self {
        Self { bytes, mask: [1; DETOUR_LEN] }
    }

    /// Build from possibly shorter slices; missing trailing bytes are masked out.
    ///
    /// Returns `None` when the slices differ in length, exceed [`DETOUR_LEN`], or a mask byte is
    /// not `0`/`1`.
    pub fn from_slices(bytes: &[u8], mask: &[u8]) -> Option<Self> {
        if bytes.len() != mask.len() || bytes.len() > DETOUR_LEN {
            return None;
        }
        if mask.iter().any(|&m| m > 1) {
            return None;
        }
        let mut out = Self { bytes: [0; DETOUR_LEN], mask: [0; DETOUR_LEN] };
        out.bytes[..bytes.len()].copy_from_slice(bytes);
        out.mask[..mask.len()].copy_from_slice(mask);
        Some(out)
    }

    /// Whether `site` matches this snapshot under the mask.
    pub fn matches(&self, site: &[u8; DETOUR_LEN]) -> bool {
        verify(site, &self.bytes, &self.mask)
    }

    /// Positions where `site` differs from the snapshot (ignores the mask).
    pub fn diff(&self, site: &[u8; DETOUR_LEN]) -> Vec<usize> {
        diff_positions(&self.bytes, site)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_layout_and_padding() {
        let enc = encode_abs_jump(0x1122_3344_5566_7788);
        assert_eq!(enc.len(), DETOUR_LEN);
        assert_eq!(DETOUR_LEN, 16);
        assert_eq!(&enc[..6], &[0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(enc[6..14], [0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
        assert_eq!(&enc[14..], &[0xCC, 0xCC]);
        assert_eq!(PAD_OFFSET, 14);
    }

    #[test]
    fn encode_zero_and_ones() {
        let zero = encode_abs_jump(0);
        assert_eq!(&zero[..6], &JMP_PREFIX);
        assert_eq!(&zero[6..14], &[0u8; 8]);
        assert_eq!(&zero[14..], &[0xCC, 0xCC]);
        let ones = encode_abs_jump(u64::MAX);
        assert_eq!(&ones[6..14], &[0xFF; 8]);
    }

    #[test]
    fn decode_roundtrip_common_targets() {
        for target in [0u64, 1, 0x7FF6_1234_5678, 0x7FFF_FFFF_FFFF, 0xFFFF_F800_0000_0000] {
            let enc = encode_abs_jump(target);
            assert_eq!(decode_abs_jump(&enc), Some(target), "target {target:#x}");
        }
    }

    #[test]
    fn decode_roundtrip_high_and_extreme_bits() {
        for target in [
            u64::MAX,
            u64::MAX - 1,
            u64::MAX - 0x1234,
            0x8000_0000_0000_0000,
            0xF000_0000_0000_0000,
            0xFFFF_FFFF_FFFF_0000,
            0xFFFF_FFFF_FFFF_FFF0,
            0x0000_0000_0000_00FF,
        ] {
            let enc = encode_abs_jump(target);
            assert_eq!(decode_abs_jump(&enc), Some(target), "target {target:#x}");
        }
    }

    #[test]
    fn decode_noncanonical_target_is_bit_semantics_only() {
        // Bit 47 != bit 63: not a canonical x86-64 address, still round-trips as plain bits.
        for target in [0xDEAD_BEEF_CAFE_BABE, 0x0001_8000_0000_0000, 0x0000_8000_0000_0000] {
            let enc = encode_abs_jump(target);
            assert_eq!(decode_abs_jump(&enc), Some(target));
        }
    }

    #[test]
    fn decode_accepts_nop_and_mixed_padding() {
        let mut enc = encode_abs_jump(0x1234_5678_9ABC_DEF0);
        enc[14] = NOP;
        assert_eq!(decode_abs_jump(&enc), Some(0x1234_5678_9ABC_DEF0));
        enc[15] = NOP;
        assert_eq!(decode_abs_jump(&enc), Some(0x1234_5678_9ABC_DEF0));
        enc[14] = INT3;
        assert_eq!(decode_abs_jump(&enc), Some(0x1234_5678_9ABC_DEF0));
    }

    #[test]
    fn decode_rejects_bad_prefix() {
        let good = encode_abs_jump(0x401000);
        let mut b = good;
        b[0] = 0xE9;
        assert_eq!(decode_abs_jump(&b), None);
        let mut b = good;
        b[1] = 0x15;
        assert_eq!(decode_abs_jump(&b), None);
        let mut b = good;
        b[2] = 0x01;
        assert_eq!(decode_abs_jump(&b), None);
        let mut b = good;
        b[5] = 0x80;
        assert_eq!(decode_abs_jump(&b), None);
        assert_eq!(decode_abs_jump(&[0u8; 16]), None);
        assert_eq!(decode_abs_jump(&[0xFFu8; 16]), None);
    }

    #[test]
    fn decode_rejects_length_and_padding() {
        let good = encode_abs_jump(0x401000);
        // Missing padding.
        assert_eq!(decode_abs_jump(&good[..14]), None);
        assert_eq!(decode_abs_jump(&good[..15]), None);
        assert_eq!(decode_abs_jump(&[]), None);
        // Extra byte.
        let mut longer = good.to_vec();
        longer.push(0xCC);
        assert_eq!(decode_abs_jump(&longer), None);
        // Bad padding bytes.
        let mut b = good;
        b[15] = 0x00;
        assert_eq!(decode_abs_jump(&b), None);
        let mut b = good;
        b[14] = 0xEB;
        assert_eq!(decode_abs_jump(&b), None);
    }

    #[test]
    fn verify_exact_match_and_mismatch() {
        let site = [0x48u8, 0x8B, 0x05, 0x10, 0x20, 0x30, 0x40, 0x50, 0xE8, 1, 2, 3, 4, 5, 6, 7];
        let mask = [1u8; DETOUR_LEN];
        assert!(verify(&site, &site, &mask));
        let mut other = site;
        other[9] = 0xEE;
        assert!(!verify(&site, &other, &mask));
        assert!(!verify(&other, &site, &mask));
    }

    #[test]
    fn verify_wildcards_ignore_mismatches() {
        let site = [0xAAu8; DETOUR_LEN];
        let expected = [0xBBu8; DETOUR_LEN];
        assert!(verify(&site, &expected, &[0u8; DETOUR_LEN]));
        let mut mask = [0u8; DETOUR_LEN];
        mask[3] = 1;
        mask[15] = 1;
        let mut expected_mixed = expected;
        expected_mixed[3] = 0xAA;
        expected_mixed[15] = 0xAA;
        assert!(verify(&site, &expected_mixed, &mask));
        expected_mixed[15] = 0xAB;
        assert!(!verify(&site, &expected_mixed, &mask));
    }

    #[test]
    fn verify_prefix_shorter_than_site() {
        let site = encode_abs_jump(0x1000);
        assert!(verify(&site, &JMP_PREFIX, &[1; 6]));
        assert!(!verify(&site, &[0xFF, 0x15, 0, 0, 0, 0], &[1; 6]));
        // Empty expected + empty mask is vacuously true.
        assert!(verify(&site, &[], &[]));
    }

    #[test]
    fn verify_rejects_bad_lengths_and_masks() {
        let site = [0u8; DETOUR_LEN];
        assert!(!verify(&site, &[0; 4], &[1; 5]));
        assert!(!verify(&site, &[0; 5], &[1; 4]));
        assert!(!verify(&site, &[0; 17], &[1; 17]));
        assert!(!verify(&site, &[0; 16], &[1; 17]));
        // Mask bytes must be 0 or 1.
        let mut bad = [1u8; DETOUR_LEN];
        bad[7] = 2;
        assert!(!verify(&site, &[0; 16], &bad));
        let mut bad = [1u8; DETOUR_LEN];
        bad[0] = 0xFF;
        assert!(!verify(&site, &[0; 16], &bad));
    }

    #[test]
    fn verify_masked_arbitrary_lengths() {
        // 15-byte signature (row-field style) with a wildcard in the middle.
        let mut exp = [0u8; 15];
        let mut mask = [1u8; 15];
        for (i, b) in exp.iter_mut().enumerate() {
            *b = i as u8;
        }
        mask[7] = 0;
        let mut site = exp;
        site[7] = 0xEE;
        assert!(verify_masked(&site, &exp, &mask));
        site[14] ^= 1;
        assert!(!verify_masked(&site, &exp, &mask));
        // An 18-byte signature works too; a 16-byte slice is too short.
        let mut exp18 = [0u8; 18];
        for (i, b) in exp18.iter_mut().enumerate() {
            *b = (i * 3) as u8;
        }
        let mask18 = [1u8; 18];
        assert!(verify_masked(&exp18, &exp18, &mask18));
        assert!(!verify_masked(&exp18[..16], &exp18, &mask18));
        // Empty signatures never match; mismatched lengths and bad masks fail.
        assert!(!verify_masked(&[], &[], &[]));
        assert!(!verify_masked(&[1, 2], &[1], &[1, 1]));
        assert!(!verify_masked(&[1, 2], &[1, 2], &[1]));
        assert!(!verify_masked(&[1, 2], &[1, 2], &[1, 2]));
        assert!(!verify_masked(&[1, 2], &[1, 2], &[1, 3]));
    }

    #[test]
    fn diff_positions_reports_mismatches() {
        let a = [0u8; DETOUR_LEN];
        assert_eq!(diff_positions(&a, &a), Vec::<usize>::new());
        let mut b = a;
        b[2] = 1;
        b[15] = 2;
        assert_eq!(diff_positions(&a, &b), vec![2, 15]);
        let c = [0xFFu8; DETOUR_LEN];
        assert_eq!(diff_positions(&a, &c), (0..16).collect::<Vec<_>>());
    }

    #[test]
    fn original_bytes_exact_and_masked() {
        let site = encode_abs_jump(0x7FF6_0000_1000);
        let orig = OriginalBytes::exact(site);
        assert!(orig.matches(&site));
        assert_eq!(orig.diff(&site), Vec::<usize>::new());
        let mut patched = site;
        patched[0] = 0x90;
        patched[14] = 0x90;
        assert!(!orig.matches(&patched));
        assert_eq!(orig.diff(&patched), vec![0, 14]);

        // Masking out the opcode and padding leaves only the target compared.
        let mut mask = [0u8; DETOUR_LEN];
        for m in &mut mask[TARGET_OFFSET..PAD_OFFSET] {
            *m = 1;
        }
        let masked = OriginalBytes::from_slices(&site, &mask).unwrap();
        assert!(masked.matches(&patched));
        let mut retargeted = patched;
        retargeted[9] = 0xEE;
        assert!(!masked.matches(&retargeted));
        assert_eq!(masked.diff(&retargeted), vec![0, 9, 14]);
    }

    #[test]
    fn original_bytes_from_slices_validation() {
        assert!(OriginalBytes::from_slices(&[0; 4], &[1; 5]).is_none());
        assert!(OriginalBytes::from_slices(&[0; 17], &[1; 17]).is_none());
        assert!(OriginalBytes::from_slices(&[0; 4], &[1, 1, 2, 1]).is_none());
        let ob = OriginalBytes::from_slices(&JMP_PREFIX, &[1; 6]).unwrap();
        assert_eq!(ob.bytes[..6], JMP_PREFIX);
        assert_eq!(ob.mask, [1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(ob.matches(&encode_abs_jump(0xDEAD_BEEF)));
        assert!(!ob.matches(&[0u8; DETOUR_LEN]));
    }

    #[test]
    fn rip_in_range_boundaries() {
        let start = 0x7FF6_0000_1000u64;
        let len = 16usize;
        assert!(!rip_in_range(start - 1, start, len));
        assert!(rip_in_range(start, start, len));
        assert!(rip_in_range(start + 1, start, len));
        assert!(rip_in_range(start + 15, start, len));
        assert!(!rip_in_range(start + 16, start, len));
        assert!(!rip_in_range(0, start, len));
        // Empty range contains nothing, even at its own start.
        assert!(!rip_in_range(start, start, 0));
        assert!(!rip_in_range(0, 0, 0));
        // Single byte.
        assert!(rip_in_range(start, start, 1));
        assert!(!rip_in_range(start + 1, start, 1));
    }

    #[test]
    fn rip_in_range_overflow() {
        // start + len overflows: the range extends to the top of the address space.
        let start = u64::MAX - 3;
        assert!(!rip_in_range(start - 1, start, 16));
        assert!(rip_in_range(start, start, 16));
        assert!(rip_in_range(u64::MAX, start, 16));

        let start = 0xFFFF_FFFF_FFFF_FFF0;
        assert!(rip_in_range(u64::MAX, start, 16));
        assert!(!rip_in_range(0, start, 16));

        // Largest possible length starting at 1 overflows.
        assert!(!rip_in_range(0, 1, usize::MAX));
        assert!(rip_in_range(1, 1, usize::MAX));
        assert!(rip_in_range(u64::MAX, 1, usize::MAX));
    }

    #[test]
    fn valid_ranges() {
        assert!(!is_valid_range(0, 1));
        assert!(!is_valid_range(0, 16));
        assert!(is_valid_range(0, 0));
        assert!(is_valid_range(0x1000, 16));
        assert!(!is_valid_range(0xFFFF_FFFF_FFFF_FFF0, 16));
        assert!(is_valid_range(0xFFFF_FFFF_FFFF_FFF0, 15));
        assert!(!is_valid_range(u64::MAX, 1));
    }

    #[test]
    fn detour_kind_lengths_and_encodings() {
        let target = 0x1122_3344_5566_7788u64;
        let le = target.to_le_bytes();
        assert_eq!(DetourKind::AbsIndirect16Nop.len(), 16);
        assert_eq!(DetourKind::AbsIndirect16Int3.len(), 16);
        assert_eq!(DetourKind::AbsIndirect14.len(), 14);
        assert_eq!(DetourKind::MovRaxJmp13.len(), 13);

        let nop = DetourKind::AbsIndirect16Nop.encode(target);
        assert_eq!(&nop[..6], &JMP_PREFIX);
        assert_eq!(&nop[6..14], &le);
        assert_eq!(&nop[14..16], &[0x90, 0x90]);
        let int3 = DetourKind::AbsIndirect16Int3.encode(target);
        assert_eq!(&int3[14..16], &[0xCC, 0xCC]);

        let d14 = DetourKind::AbsIndirect14.encode(target);
        assert_eq!(d14.len(), 14);
        assert_eq!(&d14[..6], &JMP_PREFIX);
        assert_eq!(&d14[6..14], &le);

        let d13 = DetourKind::MovRaxJmp13.encode(target);
        assert_eq!(d13.len(), 13);
        assert_eq!(&d13[..2], &[0x48, 0xB8]);
        assert_eq!(&d13[2..10], &le);
        assert_eq!(&d13[10..], &[0xFF, 0xE0, 0x90]);

        for kind in DetourKind::ALL {
            let bytes = kind.encode(target);
            assert_eq!(bytes.len(), kind.len());
            assert_eq!(kind.decode(&bytes), Some(target), "{kind:?}");
            assert_eq!(kind.decode(&bytes[..bytes.len() - 1]), None, "{kind:?} short");
        }
        // AbsIndirect14 must not accept NOP/INT3 tails and the 13-byte form needs its exact tail.
        let mut bad = DetourKind::AbsIndirect14.encode(target);
        bad.push(0x90);
        assert_eq!(DetourKind::AbsIndirect14.decode(&bad), None);
        let mut bad13 = DetourKind::MovRaxJmp13.encode(target);
        bad13[12] = 0xCC;
        assert_eq!(DetourKind::MovRaxJmp13.decode(&bad13), None);
        assert_eq!(DetourKind::MovRaxJmp13.decode(&DetourKind::AbsIndirect14.encode(target)), None);
    }

    #[test]
    fn trampoline_len_layout_and_return_target() {
        assert_eq!(TRAMPOLINE_TAIL_LEN, 14);
        assert_eq!(REL32_JUMP_LEN, 5);
        for copied in [13usize, 14, 16] {
            let original: Vec<u8> = (0..copied).map(|i| 0xA0u8.wrapping_add(i as u8)).collect();
            let back = 0x7FF6_0000_0000u64 + copied as u64;
            let stub = build_trampoline_len(&original, back);
            assert_eq!(stub.len(), copied + 14);
            assert_eq!(&stub[..copied], &original[..]);
            assert_eq!(&stub[copied..copied + 6], &JMP_PREFIX);
            assert_eq!(&stub[copied + 6..], &back.to_le_bytes());
            assert_eq!(trampoline_return_target_len(&stub, copied), Some(back));
            assert_eq!(trampoline_return_target_len(&stub, copied + 1), None);
            assert_eq!(trampoline_return_target_len(&stub[..stub.len() - 1], copied), None);
            let mut wrong = stub.clone();
            wrong[copied] = 0xE9;
            assert_eq!(trampoline_return_target_len(&wrong, copied), None);
        }
    }

    #[test]
    fn rel32_jump_roundtrip_and_bounds() {
        let site = 0x1400_0000u64;
        let dest = site + 0x1000;
        let enc = encode_rel32_jump(site, dest).unwrap();
        assert_eq!(enc[0], 0xE9);
        assert_eq!(i32::from_le_bytes(enc[1..5].try_into().unwrap()), 0x1000 - 5);
        assert_eq!(decode_rel32_jump(site, &enc), Some(dest));
        // Backward jump.
        let back = site - 0x2000;
        let enc = encode_rel32_jump(site, back).unwrap();
        assert_eq!(decode_rel32_jump(site, &enc), Some(back));
        // Out of rel32 reach.
        let high_site = 0x2_0000_0000u64;
        assert!(encode_rel32_jump(high_site, high_site + 0x8000_0010).is_none());
        assert!(encode_rel32_jump(high_site, high_site - 0x8000_0010).is_none());
        assert!(encode_rel32_jump(site, site + 0x7FFF_FFF0).is_some());
        // Decoder rejects non-E9 and short buffers.
        assert_eq!(decode_rel32_jump(site, &[0xE8, 0, 0, 0, 0]), None);
        assert_eq!(decode_rel32_jump(site, &[0xE9, 0, 0, 0]), None);
        assert_eq!(decode_rel32_jump(site, &[]), None);
    }

    #[test]
    fn chain_signature_and_site_matches() {
        let sig: [u8; 15] = [0xE9, 0, 0, 0, 0, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x83, 0x79, 0x10, 0x00];
        let mut cur = sig;
        cur[1] = 0x7B;
        assert!(chain_signature_matches(&cur, &sig));
        cur[5] = 0xEE;
        assert!(!chain_signature_matches(&cur, &sig));
        let mut not_jump = sig;
        not_jump[0] = 0x48;
        assert!(!chain_signature_matches(&not_jump, &sig));
        assert!(!chain_signature_matches(&cur[..10], &sig));
        assert!(!chain_signature_matches(&cur, &sig[..4]));

        let site = [1u8, 2, 3, 4, 5];
        assert!(site_matches(&site, &[], &[]));
        assert!(site_matches(&site, &site, &[1; 5]));
        assert!(!site_matches(&site, &[1, 2, 0, 4, 5], &[1; 5]));
        assert!(site_matches(&site, &[1, 2, 0, 4, 5], &[1, 1, 0, 1, 1]));
        // A mask without expected never matches (unlike empty/empty).
        assert!(!site_matches(&site, &[], &[1; 5]));
    }
}
