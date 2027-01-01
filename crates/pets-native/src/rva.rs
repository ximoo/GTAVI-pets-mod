//! RVA helpers: module-relative read/write/signature checks over any [`Memory`].
//!
//! The game RVAs from the design doc (§3.2) are module-relative; the live module base comes
//! from the loader, and the same arithmetic runs against [`crate::mem::MockMemory`] offline.
//! These helpers never touch the OS directly: validity, bounds and signature comparison are
//! pure logic on top of the [`Memory`] trait.

use std::fmt;

use crate::mem::{MemError, Memory};
use crate::patch;

/// Error returned when a module-relative access cannot be formed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RvaError {
    /// `base + rva` or `base + size_of_image` overflowed `u64`.
    Overflow,
    /// `len` is zero or the RVA window lies outside the image.
    OutOfImage { rva: u32, len: usize },
}

impl fmt::Display for RvaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RvaError::Overflow => f.write_str("rva address overflow"),
            RvaError::OutOfImage { rva, len } => {
                write!(f, "rva 0x{rva:X} (+{len}) lies outside the image")
            }
        }
    }
}

impl std::error::Error for RvaError {}

impl From<RvaError> for MemError {
    fn from(e: RvaError) -> Self {
        match e {
            RvaError::Overflow => MemError::InvalidAddr(0),
            RvaError::OutOfImage { rva, .. } => MemError::InvalidAddr(u64::from(rva)),
        }
    }
}

/// Absolute address of `rva` inside a module loaded at `base`, or `None` on overflow.
pub fn rva_to_addr(base: u64, rva: u32) -> Option<u64> {
    base.checked_add(u64::from(rva))
}

/// Whether `[addr, addr + len)` lies inside `[base, base + size_of_image)`.
///
/// A zero-length range is contained when `addr == base` or inside the image; an overflowed
/// end is rejected.
pub fn image_contains(base: u64, size_of_image: u32, addr: u64, len: usize) -> bool {
    let Some(end) = base.checked_add(u64::from(size_of_image)) else {
        return false;
    };
    if len == 0 {
        return addr >= base && addr <= end;
    }
    match addr.checked_add(len as u64) {
        Some(range_end) => addr >= base && range_end <= end,
        None => false,
    }
}

/// Read `out.len()` bytes at `base + rva`.
pub fn read_rva<M: Memory + ?Sized>(
    mem: &M,
    base: u64,
    rva: u32,
    out: &mut [u8],
) -> Result<(), MemError> {
    let addr = rva_to_addr(base, rva).ok_or(RvaError::Overflow)?;
    mem.read(addr, out)
}

/// Read `len` bytes at `base + rva` into a new vector.
pub fn read_rva_vec<M: Memory + ?Sized>(
    mem: &M,
    base: u64,
    rva: u32,
    len: usize,
) -> Result<Vec<u8>, MemError> {
    let mut buf = vec![0u8; len];
    read_rva(mem, base, rva, &mut buf)?;
    Ok(buf)
}

/// Write `data` at `base + rva` (the `Memory` implementation decides protection handling).
pub fn write_rva<M: Memory + ?Sized>(
    mem: &M,
    base: u64,
    rva: u32,
    data: &[u8],
) -> Result<(), MemError> {
    let addr = rva_to_addr(base, rva).ok_or(RvaError::Overflow)?;
    mem.write(addr, data)
}

/// Read the bytes at `base + rva` and verify them against `expected`/`mask`
/// ([`patch::verify_masked`]). Empty signatures and mismatched lengths never match.
pub fn verify_rva<M: Memory + ?Sized>(
    mem: &M,
    base: u64,
    rva: u32,
    expected: &[u8],
    mask: &[u8],
) -> Result<bool, MemError> {
    if expected.is_empty() || expected.len() != mask.len() {
        return Ok(false);
    }
    let actual = read_rva_vec(mem, base, rva, expected.len())?;
    Ok(patch::verify_masked(&actual, expected, mask))
}

/// Read the 16 bytes at `base + rva` and check that they lie inside the image described by
/// `size_of_image`; returns the bytes on success.
pub fn read_rva_checked<M: Memory + ?Sized>(
    mem: &M,
    base: u64,
    size_of_image: u32,
    rva: u32,
    len: usize,
) -> Result<Vec<u8>, MemError> {
    let addr = rva_to_addr(base, rva).ok_or(RvaError::Overflow)?;
    if len == 0 || !image_contains(base, size_of_image, addr, len) {
        return Err(RvaError::OutOfImage { rva, len }.into());
    }
    read_rva_vec(mem, base, rva, len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::MockMemory;

    const BASE: u64 = 0x14000_0000;
    const SIZE: u32 = 0x2000;

    #[test]
    fn rva_to_addr_and_overflow() {
        assert_eq!(rva_to_addr(BASE, 0x1000), Some(BASE + 0x1000));
        assert_eq!(rva_to_addr(BASE, 0), Some(BASE));
        assert_eq!(rva_to_addr(u64::MAX, 1), None);
        assert_eq!(rva_to_addr(u64::MAX - 1, 1), Some(u64::MAX));
    }

    #[test]
    fn image_contains_boundaries() {
        assert!(image_contains(BASE, SIZE, BASE, 1));
        assert!(image_contains(BASE, SIZE, BASE + SIZE as u64 - 1, 1));
        assert!(!image_contains(BASE, SIZE, BASE + SIZE as u64, 1));
        assert!(!image_contains(BASE, SIZE, BASE - 1, 1));
        assert!(!image_contains(BASE, SIZE, BASE + SIZE as u64 - 2, 4));
        assert!(image_contains(BASE, SIZE, BASE + SIZE as u64 - 4, 4));
        assert!(image_contains(BASE, SIZE, BASE + 10, 0));
        assert!(!image_contains(BASE, SIZE, BASE + SIZE as u64 + 1, 0));
        assert!(!image_contains(BASE, SIZE, u64::MAX, 2));
        assert!(!image_contains(u64::MAX, 16, u64::MAX, 1));
    }

    #[test]
    fn read_write_and_verify_rva() {
        let mut bytes = vec![0u8; 0x2000];
        bytes[0x100..0x110].copy_from_slice(&[0xAB; 16]);
        let mem = MockMemory::new(BASE, bytes);
        let got = read_rva_vec(&mem, BASE, 0x100, 16).unwrap();
        assert_eq!(got, vec![0xAB; 16]);
        let mut small = [0u8; 4];
        read_rva(&mem, BASE, 0x104, &mut small).unwrap();
        assert_eq!(small, [0xAB; 4]);
        write_rva(&mem, BASE, 0x200, &[1, 2, 3]).unwrap();
        assert_eq!(read_rva_vec(&mem, BASE, 0x200, 3).unwrap(), vec![1, 2, 3]);

        let expected = [0xAB; 16];
        let mask = [1u8; 16];
        assert_eq!(verify_rva(&mem, BASE, 0x100, &expected, &mask), Ok(true));
        assert_eq!(verify_rva(&mem, BASE, 0x101, &expected, &mask), Ok(false));
        assert_eq!(verify_rva(&mem, BASE, 0x200, &expected, &mask), Ok(false));
        // Half-byte mismatch fails.
        let mut exp = [0xAB; 16];
        exp[0] = 0xAA;
        assert_eq!(verify_rva(&mem, BASE, 0x100, &exp, &mask), Ok(false));
        // Empty / mismatched signatures never match, even without touching memory.
        assert_eq!(verify_rva(&mem, BASE, 0x100, &[], &[]), Ok(false));
        assert_eq!(verify_rva(&mem, BASE, 0x100, &[1, 2], &[1]), Ok(false));
        // Mask 0 ignores the byte.
        let mut mask2 = [0u8; 16];
        mask2[0] = 1;
        let mut exp2 = [0u8; 16];
        exp2[0] = 0xAB;
        assert_eq!(verify_rva(&mem, BASE, 0x100, &exp2, &mask2), Ok(true));
    }

    #[test]
    fn rva_errors_and_checked_reads() {
        let mem = MockMemory::new(BASE, vec![0u8; 0x100]);
        assert_eq!(
            read_rva_vec(&mem, BASE, 0x2000, 4),
            Err(MemError::OutOfRange { addr: BASE + 0x2000, len: 4 })
        );
        assert_eq!(
            read_rva_vec(&mem, u64::MAX, 1, 4),
            Err(MemError::InvalidAddr(0))
        );
        // read_rva_checked rejects windows outside the declared image before reading.
        let ok = read_rva_checked(&mem, BASE, SIZE, 0x10, 8).unwrap();
        assert_eq!(ok, vec![0u8; 8]);
        assert_eq!(
            read_rva_checked(&mem, BASE, SIZE, 0x1FF8, 16),
            Err(MemError::InvalidAddr(0x1FF8))
        );
        assert_eq!(
            read_rva_checked(&mem, BASE, SIZE, 0x20, 0),
            Err(MemError::InvalidAddr(0x20))
        );
        assert_eq!(
            read_rva_checked(&mem, u64::MAX, SIZE, 1, 1),
            Err(MemError::InvalidAddr(0))
        );
        assert_eq!(RvaError::Overflow.to_string(), "rva address overflow");
        assert!(RvaError::OutOfImage { rva: 0x10, len: 4 }.to_string().contains("0x10"));
        let _: &dyn std::error::Error = &RvaError::Overflow;
    }
}
