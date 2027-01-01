//! Minimal PE header parsing and image-identity verification.
//!
//! [`parse_pe`] reads the DOS header, `e_lfanew`, `PE\0\0` signature, COFF `TimeDateStamp` and
//! the Optional Header (`PE32` and `PE32+`), extracting only the fields needed to check which
//! game build is loaded: `TimeDateStamp`, `SizeOfImage`, `ImageBase` and
//! `AddressOfEntryPoint`. [`ImageCheck`] compares a parsed header against expected values
//! (empty lists are treated as "no constraint"). [`read_pe_from_memory`] performs the same
//! parse over any [`Memory`] implementation (see [`crate::mem`]).

use crate::mem::{MemError, Memory};
use std::fmt;

const DOS_HEADER_MIN: usize = 0x40;
const PE_SIG_AND_COFF: usize = 24; // "PE\0\0" (4) + COFF file header (20)
const OPT_HEADER_MIN: usize = 60; // through SizeOfImage (+ optional data directories excluded)
const MAX_E_LFANEW: usize = 0x0010_0000; // 1 MiB sanity cap for pointer arithmetic/allocation
const PE32_MAGIC: u16 = 0x010B;
const PE32_PLUS_MAGIC: u16 = 0x020B;

/// The PE fields used to identify a loaded image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeHeaders {
    /// COFF `TimeDateStamp`.
    pub time_date_stamp: u32,
    /// Optional header `SizeOfImage`.
    pub size_of_image: u32,
    /// Optional header `ImageBase` (widened from `u32` for PE32).
    pub image_base: u64,
    /// Optional header `AddressOfEntryPoint` (RVA).
    pub entry_point: u32,
}

/// Error returned by [`parse_pe`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeError {
    /// The image is shorter than the minimal DOS header (0x40 bytes).
    TooShort,
    /// The image does not start with `MZ`.
    NotMZ,
    /// The `PE\0\0` signature was not found at `e_lfanew`.
    NotPE,
    /// A required header field lies past the end of the image (or optional header is too small).
    Truncated,
    /// Optional header magic is neither PE32 (0x010B) nor PE32+ (0x020B).
    UnsupportedMagic(u16),
}

impl fmt::Display for PeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PeError::TooShort => f.write_str("image too short for DOS header"),
            PeError::NotMZ => f.write_str("missing MZ signature"),
            PeError::NotPE => f.write_str("missing PE signature"),
            PeError::Truncated => f.write_str("PE header truncated"),
            PeError::UnsupportedMagic(m) => write!(f, "unsupported optional header magic: 0x{m:04X}"),
        }
    }
}

impl std::error::Error for PeError {}

fn le_u16(buf: &[u8], off: usize) -> Result<u16, PeError> {
    let end = off.checked_add(2).ok_or(PeError::Truncated)?;
    let s = buf.get(off..end).ok_or(PeError::Truncated)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn le_u32(buf: &[u8], off: usize) -> Result<u32, PeError> {
    let end = off.checked_add(4).ok_or(PeError::Truncated)?;
    let s = buf.get(off..end).ok_or(PeError::Truncated)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn le_u64(buf: &[u8], off: usize) -> Result<u64, PeError> {
    let end = off.checked_add(8).ok_or(PeError::Truncated)?;
    let s = buf.get(off..end).ok_or(PeError::Truncated)?;
    Ok(u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

/// Parse the headers of an in-memory PE image (as mapped by the loader, starting at the
/// module base) and return the identity fields.
pub fn parse_pe(image: &[u8]) -> Result<PeHeaders, PeError> {
    if image.len() < DOS_HEADER_MIN {
        return Err(PeError::TooShort);
    }
    if &image[0..2] != b"MZ" {
        return Err(PeError::NotMZ);
    }
    let e_lfanew = le_u32(image, 0x3C)? as usize;
    let pe_off = e_lfanew.checked_add(PE_SIG_AND_COFF).ok_or(PeError::Truncated)?;
    if pe_off > image.len() {
        return Err(PeError::Truncated);
    }
    let sig = image.get(e_lfanew..e_lfanew + 4).ok_or(PeError::Truncated)?;
    if sig != b"PE\0\0" {
        return Err(PeError::NotPE);
    }

    // COFF file header starts right after the 4-byte signature.
    let coff = e_lfanew + 4;
    let time_date_stamp = le_u32(image, coff + 4)?;
    let size_of_optional = le_u16(image, coff + 16)? as usize;

    let opt = e_lfanew.checked_add(PE_SIG_AND_COFF).ok_or(PeError::Truncated)?;
    let magic = le_u16(image, opt)?;
    if magic != PE32_MAGIC && magic != PE32_PLUS_MAGIC {
        return Err(PeError::UnsupportedMagic(magic));
    }
    if size_of_optional < OPT_HEADER_MIN {
        return Err(PeError::Truncated);
    }
    let opt_end = opt.checked_add(OPT_HEADER_MIN).ok_or(PeError::Truncated)?;
    if opt_end > image.len() {
        return Err(PeError::Truncated);
    }

    let entry_point = le_u32(image, opt + 16)?;
    let image_base = match magic {
        PE32_MAGIC => le_u32(image, opt + 28)? as u64,
        PE32_PLUS_MAGIC => le_u64(image, opt + 24)?,
        _ => unreachable!(),
    };
    let size_of_image = le_u32(image, opt + 56)?;

    Ok(PeHeaders { time_date_stamp, size_of_image, image_base, entry_point })
}

/// Expected image identity values. Each non-empty list is a set of acceptable values; an empty
/// list leaves that field unchecked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageCheck {
    pub stamps: Vec<u32>,
    pub sizes: Vec<u32>,
    pub bases: Vec<u64>,
    pub rvas: Vec<u32>,
}

/// First field of a [`PeHeaders`] that did not match its [`ImageCheck`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mismatch {
    TimeDateStamp { expected: u32, actual: u32 },
    SizeOfImage { expected: u32, actual: u32 },
    ImageBase { expected: u64, actual: u64 },
    EntryPoint { expected: u32, actual: u32 },
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mismatch::TimeDateStamp { expected, actual } => {
                write!(f, "TimeDateStamp expected 0x{expected:08X}, actual 0x{actual:08X}")
            }
            Mismatch::SizeOfImage { expected, actual } => {
                write!(f, "SizeOfImage expected 0x{expected:08X}, actual 0x{actual:08X}")
            }
            Mismatch::ImageBase { expected, actual } => {
                write!(f, "ImageBase expected 0x{expected:016X}, actual 0x{actual:016X}")
            }
            Mismatch::EntryPoint { expected, actual } => {
                write!(f, "AddressOfEntryPoint expected 0x{expected:08X}, actual 0x{actual:08X}")
            }
        }
    }
}

impl std::error::Error for Mismatch {}

impl ImageCheck {
    /// Check `pe` against the expectations, returning the first mismatch in field order
    /// (`stamps`, `sizes`, `bases`, `rvas`). `expected` in a [`Mismatch`] is the first entry of
    /// the corresponding list.
    pub fn verify(&self, pe: &PeHeaders) -> Result<(), Mismatch> {
        if !self.stamps.is_empty() && !self.stamps.contains(&pe.time_date_stamp) {
            return Err(Mismatch::TimeDateStamp {
                expected: self.stamps[0],
                actual: pe.time_date_stamp,
            });
        }
        if !self.sizes.is_empty() && !self.sizes.contains(&pe.size_of_image) {
            return Err(Mismatch::SizeOfImage {
                expected: self.sizes[0],
                actual: pe.size_of_image,
            });
        }
        if !self.bases.is_empty() && !self.bases.contains(&pe.image_base) {
            return Err(Mismatch::ImageBase {
                expected: self.bases[0],
                actual: pe.image_base,
            });
        }
        if !self.rvas.is_empty() && !self.rvas.contains(&pe.entry_point) {
            return Err(Mismatch::EntryPoint {
                expected: self.rvas[0],
                actual: pe.entry_point,
            });
        }
        Ok(())
    }
}

/// Error from [`read_pe_from_memory`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeReadError {
    /// Reading the headers from memory failed.
    Mem(MemError),
    /// The bytes read did not form a valid PE header.
    Pe(PeError),
}

impl fmt::Display for PeReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PeReadError::Mem(e) => write!(f, "memory read failed: {e}"),
            PeReadError::Pe(e) => write!(f, "PE parse failed: {e}"),
        }
    }
}

impl std::error::Error for PeReadError {}

impl From<MemError> for PeReadError {
    fn from(e: MemError) -> Self {
        PeReadError::Mem(e)
    }
}

impl From<PeError> for PeReadError {
    fn from(e: PeError) -> Self {
        PeReadError::Pe(e)
    }
}

/// Read PE headers from `mem` at module base `base`: DOS header (0x40 bytes) -> `e_lfanew` ->
/// PE signature + COFF header (24 bytes) -> optional header (60 bytes), then run [`parse_pe`]
/// on the reassembled header bytes. Only the header bytes are read, so a [`Memory`] that holds
/// just a header image (e.g. [`crate::mem::MockMemory`]) works.
pub fn read_pe_from_memory<M: Memory>(mem: &M, base: u64) -> Result<PeHeaders, PeReadError> {
    let dos = mem.read_vec(base, DOS_HEADER_MIN)?;
    if &dos[0..2] != b"MZ" {
        return Err(PeReadError::Pe(PeError::NotMZ));
    }
    let e_lfanew = le_u32(&dos, 0x3C)? as usize;
    if e_lfanew > MAX_E_LFANEW {
        return Err(PeReadError::Pe(PeError::Truncated));
    }
    let pe_addr = base
        .checked_add(e_lfanew as u64)
        .ok_or(PeReadError::Pe(PeError::Truncated))?;
    let pe_hdr = mem.read_vec(pe_addr, PE_SIG_AND_COFF)?;
    if &pe_hdr[0..4] != b"PE\0\0" {
        return Err(PeReadError::Pe(PeError::NotPE));
    }
    let size_of_optional = u16::from_le_bytes([pe_hdr[20], pe_hdr[21]]) as usize;
    let opt_addr = pe_addr
        .checked_add(PE_SIG_AND_COFF as u64)
        .ok_or(PeReadError::Pe(PeError::Truncated))?;
    let magic = mem.read_u16(opt_addr)?;
    match magic {
        PE32_MAGIC | PE32_PLUS_MAGIC => {}
        other => return Err(PeReadError::Pe(PeError::UnsupportedMagic(other))),
    }
    if size_of_optional < OPT_HEADER_MIN {
        return Err(PeReadError::Pe(PeError::Truncated));
    }
    let opt = mem.read_vec(opt_addr, OPT_HEADER_MIN)?;

    // Reassemble a contiguous header image and delegate to `parse_pe`.
    let total = e_lfanew
        .checked_add(PE_SIG_AND_COFF + OPT_HEADER_MIN)
        .ok_or(PeReadError::Pe(PeError::Truncated))?;
    let mut image = vec![0u8; total];
    image[..DOS_HEADER_MIN].copy_from_slice(&dos);
    image[e_lfanew..e_lfanew + PE_SIG_AND_COFF].copy_from_slice(&pe_hdr);
    let opt_start = e_lfanew + PE_SIG_AND_COFF;
    image[opt_start..opt_start + OPT_HEADER_MIN].copy_from_slice(&opt);
    Ok(parse_pe(&image)?)
}

/// Parse the PE headers of a module loaded in the current Windows process at `hmodule` (the
/// module base address, e.g. from `GetModuleHandleW`).
///
/// Compiled on 64-bit Windows only; **not yet verified against a running game process**.
#[cfg(all(windows, target_pointer_width = "64"))]
pub fn module_pe_headers(hmodule: usize) -> Result<PeHeaders, PeReadError> {
    let mem = crate::mem::ProcessMemory::new_current();
    read_pe_from_memory(&mem, hmodule as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::{MemError, MockMemory};

    fn put_u16(buf: &mut [u8], off: usize, v: u16) {
        buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put_u32(buf: &mut [u8], off: usize, v: u32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_u64(buf: &mut [u8], off: usize, v: u64) {
        buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }

    const E_LFANEW: usize = 0x80;

    /// Build a minimal synthetic PE image with the given optional-header magic.
    fn synth_pe(plus: bool, stamp: u32, size_of_image: u32, base: u64, ep: u32) -> Vec<u8> {
        let opt_size: usize = if plus { 240 } else { 224 };
        let opt = E_LFANEW + PE_SIG_AND_COFF;
        let mut b = vec![0u8; opt + opt_size];
        b[0..2].copy_from_slice(b"MZ");
        put_u32(&mut b, 0x3C, E_LFANEW as u32);
        b[E_LFANEW..E_LFANEW + 4].copy_from_slice(b"PE\0\0");
        let coff = E_LFANEW + 4;
        put_u16(&mut b, coff, 0x8664); // Machine: x64
        put_u16(&mut b, coff + 2, 1); // NumberOfSections
        put_u32(&mut b, coff + 4, stamp); // TimeDateStamp
        put_u16(&mut b, coff + 16, opt_size as u16); // SizeOfOptionalHeader
        if plus {
            put_u16(&mut b, opt, PE32_PLUS_MAGIC);
            put_u32(&mut b, opt + 16, ep);
            put_u64(&mut b, opt + 24, base);
            put_u32(&mut b, opt + 56, size_of_image);
        } else {
            put_u16(&mut b, opt, PE32_MAGIC);
            put_u32(&mut b, opt + 16, ep);
            put_u32(&mut b, opt + 28, base as u32);
            put_u32(&mut b, opt + 56, size_of_image);
        }
        b
    }

    #[test]
    fn parse_pe32_minimal() {
        let img = synth_pe(false, 0x6B0A_1C14, 0x0B06_D000, 0x4000_0000, 0x1234_5678);
        let h = parse_pe(&img).unwrap();
        assert_eq!(
            h,
            PeHeaders {
                time_date_stamp: 0x6B0A_1C14,
                size_of_image: 0x0B06_D000,
                image_base: 0x4000_0000,
                entry_point: 0x1234_5678,
            }
        );
    }

    #[test]
    fn parse_pe32plus_minimal() {
        let img = synth_pe(true, 0x1122_3344, 0x2000_0000, 0x7FF6_1234_0000, 0xABCD);
        let h = parse_pe(&img).unwrap();
        assert_eq!(h.time_date_stamp, 0x1122_3344);
        assert_eq!(h.size_of_image, 0x2000_0000);
        assert_eq!(h.image_base, 0x7FF6_1234_0000);
        assert_eq!(h.entry_point, 0xABCD);
    }

    #[test]
    fn too_short() {
        assert_eq!(parse_pe(&[]), Err(PeError::TooShort));
        assert_eq!(parse_pe(&[b'M', b'Z', 0, 0]), Err(PeError::TooShort));
        assert_eq!(parse_pe(&[0u8; 0x3F]), Err(PeError::TooShort));
    }

    #[test]
    fn not_mz() {
        mut_not_mz();
    }

    fn mut_not_mz() {
        let img = synth_pe(false, 1, 2, 3, 4);
        let mut bad = img.clone();
        bad[0] = b'X';
        assert_eq!(parse_pe(&bad), Err(PeError::NotMZ));
    }

    #[test]
    fn not_pe() {
        let mut img = synth_pe(false, 1, 2, 3, 4);
        img[E_LFANEW] = b'X';
        assert_eq!(parse_pe(&img), Err(PeError::NotPE));
    }

    #[test]
    fn truncated_e_lfanew_past_end() {
        let mut img = synth_pe(false, 1, 2, 3, 4);
        put_u32(&mut img, 0x3C, 0x10000);
        assert_eq!(parse_pe(&img), Err(PeError::Truncated));
    }

    #[test]
    fn truncated_missing_optional_header() {
        let img = synth_pe(false, 1, 2, 3, 4);
        // Keep PE sig + COFF, drop most of the optional header.
        let cut = E_LFANEW + PE_SIG_AND_COFF + 10;
        assert_eq!(parse_pe(&img[..cut]), Err(PeError::Truncated));
        let cut_none = E_LFANEW + PE_SIG_AND_COFF;
        assert_eq!(parse_pe(&img[..cut_none]), Err(PeError::Truncated));
    }

    #[test]
    fn truncated_small_size_of_optional_header() {
        let mut img = synth_pe(false, 1, 2, 3, 4);
        put_u16(&mut img, E_LFANEW + 4 + 16, 32);
        assert_eq!(parse_pe(&img), Err(PeError::Truncated));
    }

    #[test]
    fn unsupported_magic() {
        let mut img = synth_pe(false, 1, 2, 3, 4);
        put_u16(&mut img, E_LFANEW + PE_SIG_AND_COFF, 0x0307);
        assert_eq!(parse_pe(&img), Err(PeError::UnsupportedMagic(0x0307)));
        let mut img2 = synth_pe(true, 1, 2, 3, 4);
        put_u16(&mut img2, E_LFANEW + PE_SIG_AND_COFF, 0);
        assert_eq!(parse_pe(&img2), Err(PeError::UnsupportedMagic(0)));
    }

    #[test]
    fn verify_success_and_empty_check() {
        let pe = PeHeaders {
            time_date_stamp: 0x6B0A_1C14,
            size_of_image: 0x0B06_D000,
            image_base: 0x14000_0000,
            entry_point: 0x1000,
        };
        let check = ImageCheck {
            stamps: vec![0x6B0A_1C14],
            sizes: vec![0x0B06_D000],
            bases: vec![0x14000_0000],
            rvas: vec![0x1000],
        };
        assert_eq!(check.verify(&pe), Ok(()));
        assert_eq!(ImageCheck::default().verify(&pe), Ok(()));
        // Lists accept any of the listed values.
        let multi = ImageCheck { stamps: vec![1, 0x6B0A_1C14], ..Default::default() };
        assert_eq!(multi.verify(&pe), Ok(()));
    }

    #[test]
    fn verify_mismatch_each_field() {
        let pe = PeHeaders {
            time_date_stamp: 0x1111_1111,
            size_of_image: 0x2222_2222,
            image_base: 0x3333_3333_4444_4444,
            entry_point: 0x5555_5555,
        };
        assert_eq!(
            ImageCheck { stamps: vec![0xAAAA], ..Default::default() }.verify(&pe),
            Err(Mismatch::TimeDateStamp { expected: 0xAAAA, actual: 0x1111_1111 })
        );
        assert_eq!(
            ImageCheck { sizes: vec![0xBBBB], ..Default::default() }.verify(&pe),
            Err(Mismatch::SizeOfImage { expected: 0xBBBB, actual: 0x2222_2222 })
        );
        assert_eq!(
            ImageCheck { bases: vec![0xCCCC], ..Default::default() }.verify(&pe),
            Err(Mismatch::ImageBase { expected: 0xCCCC, actual: 0x3333_3333_4444_4444 })
        );
        assert_eq!(
            ImageCheck { rvas: vec![0xDDDD], ..Default::default() }.verify(&pe),
            Err(Mismatch::EntryPoint { expected: 0xDDDD, actual: 0x5555_5555 })
        );
    }

    #[test]
    fn verify_reports_first_mismatch_in_field_order() {
        let pe = PeHeaders {
            time_date_stamp: 1,
            size_of_image: 2,
            image_base: 3,
            entry_point: 4,
        };
        let check = ImageCheck {
            stamps: vec![10, 20],
            sizes: vec![30],
            bases: vec![40],
            rvas: vec![50, 60],
        };
        assert_eq!(
            check.verify(&pe),
            Err(Mismatch::TimeDateStamp { expected: 10, actual: 1 })
        );
        let check2 = ImageCheck { stamps: vec![1], ..check.clone() };
        assert_eq!(check2.verify(&pe), Err(Mismatch::SizeOfImage { expected: 30, actual: 2 }));
        let check3 = ImageCheck { sizes: vec![2], ..check2 };
        assert_eq!(check3.verify(&pe), Err(Mismatch::ImageBase { expected: 40, actual: 3 }));
        let check4 = ImageCheck { bases: vec![3], ..check3 };
        assert_eq!(check4.verify(&pe), Err(Mismatch::EntryPoint { expected: 50, actual: 4 }));
    }

    #[test]
    fn read_from_memory_pe32() {
        let img = synth_pe(false, 0x6B0A_1C14, 0x0B06_D000, 0x4000_0000, 0x9ABC);
        let mem = MockMemory::new(0x1000_0000, img);
        let h = read_pe_from_memory(&mem, 0x1000_0000).unwrap();
        assert_eq!(h.time_date_stamp, 0x6B0A_1C14);
        assert_eq!(h.size_of_image, 0x0B06_D000);
        assert_eq!(h.image_base, 0x4000_0000);
        assert_eq!(h.entry_point, 0x9ABC);
    }

    #[test]
    fn read_from_memory_pe32plus_at_offset_base() {
        let img = synth_pe(true, 0x42, 0x9000, 0x7FF6_0123_0000, 0x777);
        // Place the image partway into the mock region to exercise base translation.
        let mut region = vec![0u8; 0x100];
        region.extend_from_slice(&img);
        let mem = MockMemory::new(0x5000_0000, region);
        let h = read_pe_from_memory(&mem, 0x5000_0000 + 0x100).unwrap();
        assert_eq!(h.size_of_image, 0x9000);
        assert_eq!(h.image_base, 0x7FF6_0123_0000);
        assert_eq!(h.entry_point, 0x777);
    }

    #[test]
    fn read_from_memory_errors() {
        // Region too small for the DOS header.
        let mem = MockMemory::new(0x1000, vec![0u8; 0x10]);
        assert_eq!(
            read_pe_from_memory(&mem, 0x1000),
            Err(PeReadError::Mem(MemError::OutOfRange { addr: 0x1000, len: 0x40 }))
        );

        // Not MZ.
        let mut img = synth_pe(false, 1, 2, 3, 4);
        img[0] = 0;
        let mem = MockMemory::new(0x1000, img);
        assert_eq!(read_pe_from_memory(&mem, 0x1000), Err(PeReadError::Pe(PeError::NotMZ)));

        // Not PE (DOS-only image truncated at e_lfanew -> memory read fails).
        let dos_only = vec![0u8; E_LFANEW + 16];
        let mut dos_only = dos_only;
        dos_only[0..2].copy_from_slice(b"MZ");
        put_u32(&mut dos_only, 0x3C, E_LFANEW as u32);
        let mem = MockMemory::new(0x1000, dos_only);
        assert_eq!(
            read_pe_from_memory(&mem, 0x1000),
            Err(PeReadError::Mem(MemError::OutOfRange {
                addr: 0x1000 + E_LFANEW as u64,
                len: PE_SIG_AND_COFF,
            }))
        );

        // Optional header cut off (one byte past magic) -> memory error on magic read.
        let img = synth_pe(false, 1, 2, 3, 4);
        let cut = E_LFANEW + PE_SIG_AND_COFF + 1;
        let mem = MockMemory::new(0x1000, img[..cut].to_vec());
        assert_eq!(
            read_pe_from_memory(&mem, 0x1000),
            Err(PeReadError::Mem(MemError::OutOfRange {
                addr: 0x1000 + (E_LFANEW as u64) + PE_SIG_AND_COFF as u64,
                len: 2,
            }))
        );

        // Unsupported magic.
        let mut img = synth_pe(false, 1, 2, 3, 4);
        put_u16(&mut img, E_LFANEW + PE_SIG_AND_COFF, 0x0307);
        let mem = MockMemory::new(0x1000, img);
        assert_eq!(
            read_pe_from_memory(&mem, 0x1000),
            Err(PeReadError::Pe(PeError::UnsupportedMagic(0x0307)))
        );

        // Bad e_lfanew (huge) is rejected before any allocation.
        let mut img = synth_pe(false, 1, 2, 3, 4);
        put_u32(&mut img, 0x3C, 0x7FFF_FFFF);
        let mem = MockMemory::new(0x1000, img);
        assert_eq!(read_pe_from_memory(&mem, 0x1000), Err(PeReadError::Pe(PeError::Truncated)));

        // addr == 0 is an invalid address.
        let img = synth_pe(false, 1, 2, 3, 4);
        let mem = MockMemory::new(0x1000, img);
        assert!(matches!(read_pe_from_memory(&mem, 0), Err(PeReadError::Mem(_))));
    }

    #[test]
    fn error_display_formats() {
        assert!(PeError::TooShort.to_string().contains("too short"));
        assert!(PeError::UnsupportedMagic(0x307).to_string().contains("0x0307"));
        assert!(Mismatch::ImageBase { expected: 1, actual: 2 }.to_string().contains("ImageBase"));
        assert!(PeReadError::Pe(PeError::NotPE).to_string().contains("PE parse failed"));
    }
}
