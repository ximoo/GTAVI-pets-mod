//! Import Address Table (IAT) hooking over any [`Memory`].
//!
//! Walks a loaded PE image's import directory (32- and 64-bit optional header layouts), finds
//! every FirstThunk slot whose current pointer equals a target function pointer, and replaces
//! them with a replacement pointer. [`install_iat_hook`] returns the original pointer of every
//! touched slot; [`remove_iat_hook`] restores them in reverse order. Read and write failures
//! are reported per slot and installation rolls back slots already written.
//!
//! This is the `CreateFileW` save-slot hook plumbing of the design doc §3.4. It is pure logic
//! over [`Memory`] (`MockMemory` offline, [`crate::mem::ProcessMemory`] live) and has not yet
//! been run against the real runtime executable; whether the game exe imports `CreateFileW`
//! directly (and from `kernel32`/`kernelbase`) is 待实机确认 (§6 item 1).

use std::fmt;

use crate::mem::{MemError, Memory};

/// Index of the import directory in the PE optional header data directory table.
pub const IMPORT_DIR_ENTRY: usize = 1;
/// `IMAGE_IMPORT_DESCRIPTOR` size in bytes.
pub const IMPORT_DESCRIPTOR_LEN: usize = 20;
/// Upper bound on import descriptors walked when the directory size is unknown.
pub const MAX_DESCRIPTORS: usize = 4096;
/// Upper bound on thunks walked per descriptor.
pub const MAX_THUNKS: usize = 65_536;

/// Error from the IAT helpers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IatError {
    /// No IAT slot currently holds the requested target pointer.
    NoSlots,
    /// The module headers or import directory are not a valid PE layout.
    BadPe(&'static str),
    /// Reading the image or a slot failed.
    Mem(MemError),
    /// Writing a slot failed; installation/removal reports the failing slot.
    Write { slot: u64, err: MemError },
}

impl fmt::Display for IatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IatError::NoSlots => f.write_str("no matching IAT slot"),
            IatError::BadPe(why) => write!(f, "bad PE image: {why}"),
            IatError::Mem(e) => write!(f, "IAT memory read failed: {e}"),
            IatError::Write { slot, err } => {
                write!(f, "IAT slot write failed at 0x{slot:X}: {err}")
            }
        }
    }
}

impl std::error::Error for IatError {}

impl From<MemError> for IatError {
    fn from(e: MemError) -> Self {
        IatError::Mem(e)
    }
}

/// One patched IAT slot: where it is, what it held, and the pointer width (4 or 8 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IatPatch {
    pub slot: u64,
    pub original: u64,
    pub width: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ImportView {
    pe32_plus: bool,
    import_rva: u32,
    import_size: u32,
}

fn le_u16(bytes: &[u8], off: usize) -> Result<u16, IatError> {
    bytes
        .get(off..off + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or(IatError::BadPe("truncated header"))
}

fn le_u32(bytes: &[u8], off: usize) -> Result<u32, IatError> {
    bytes
        .get(off..off + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(IatError::BadPe("truncated header"))
}

fn add(base: u64, off: u64, what: &'static str) -> Result<u64, IatError> {
    base.checked_add(off).ok_or(IatError::BadPe(what))
}

fn import_directory<M: Memory + ?Sized>(
    mem: &M,
    module_base: u64,
) -> Result<Option<ImportView>, IatError> {
    let dos = mem.read_vec(module_base, 0x40)?;
    if &dos[0..2] != b"MZ" {
        return Err(IatError::BadPe("missing MZ signature"));
    }
    let e_lfanew = u64::from(le_u32(&dos, 0x3C)?);
    let pe_addr = add(module_base, e_lfanew, "e_lfanew overflow")?;
    let pe = mem.read_vec(pe_addr, 24)?;
    if &pe[0..4] != b"PE\0\0" {
        return Err(IatError::BadPe("missing PE signature"));
    }
    let opt_size = usize::from(le_u16(&pe, 20)?);
    let opt_addr = add(pe_addr, 24, "optional header overflow")?;
    let magic = mem.read_u16(opt_addr)?;
    let (pe32_plus, dirs_off) = match magic {
        0x020B => (true, 112usize),
        0x010B => (false, 96usize),
        _ => return Err(IatError::BadPe("unsupported optional header magic")),
    };
    let needed = dirs_off + (IMPORT_DIR_ENTRY + 1) * 8;
    if opt_size < needed {
        return Err(IatError::BadPe("optional header too small for import directory"));
    }
    let num_dirs = mem.read_u32(add(opt_addr, (dirs_off as u64) - 4, "dirs overflow")?)?;
    if (num_dirs as usize) <= IMPORT_DIR_ENTRY {
        return Ok(None);
    }
    let entry = add(
        opt_addr,
        (dirs_off + IMPORT_DIR_ENTRY * 8) as u64,
        "data directory overflow",
    )?;
    let import_rva = mem.read_u32(entry)?;
    let import_size = mem.read_u32(add(entry, 4, "data directory overflow")?)?;
    if import_rva == 0 {
        return Ok(None);
    }
    Ok(Some(ImportView { pe32_plus, import_rva, import_size }))
}

fn read_entry<M: Memory + ?Sized>(
    mem: &M,
    addr: u64,
    pe32_plus: bool,
) -> Result<u64, IatError> {
    Ok(if pe32_plus {
        mem.read_u64(addr)?
    } else {
        u64::from(mem.read_u32(addr)?)
    })
}

fn entry_bytes(value: u64, width: u8) -> Vec<u8> {
    if width == 8 {
        value.to_le_bytes().to_vec()
    } else {
        (value as u32).to_le_bytes().to_vec()
    }
}

fn find_slots<M: Memory + ?Sized>(
    mem: &M,
    module_base: u64,
    target: u64,
) -> Result<(ImportView, Vec<u64>), IatError> {
    let Some(view) = import_directory(mem, module_base)? else {
        return Ok((
            ImportView { pe32_plus: true, import_rva: 0, import_size: 0 },
            Vec::new(),
        ));
    };
    let table = add(module_base, u64::from(view.import_rva), "import table overflow")?;
    let max_desc = if view.import_size as usize >= IMPORT_DESCRIPTOR_LEN {
        (view.import_size as usize / IMPORT_DESCRIPTOR_LEN).min(MAX_DESCRIPTORS)
    } else {
        MAX_DESCRIPTORS
    };
    let width = if view.pe32_plus { 8u64 } else { 4u64 };
    let mut slots = Vec::new();
    for i in 0..max_desc {
        let desc_addr = add(table, (i * IMPORT_DESCRIPTOR_LEN) as u64, "descriptor overflow")?;
        let desc = mem.read_vec(desc_addr, IMPORT_DESCRIPTOR_LEN)?;
        let oft = le_u32(&desc, 0)?;
        let name = le_u32(&desc, 12)?;
        let first_thunk = le_u32(&desc, 16)?;
        if oft == 0 && name == 0 && first_thunk == 0 {
            break;
        }
        if first_thunk == 0 {
            continue;
        }
        let count_rva = if oft != 0 { oft } else { first_thunk };
        let count_base = add(module_base, u64::from(count_rva), "thunk table overflow")?;
        let slot_base = add(module_base, u64::from(first_thunk), "IAT overflow")?;
        for j in 0..MAX_THUNKS {
            let off = (j as u64) * width;
            let entry = read_entry(mem, add(count_base, off, "thunk overflow")?, view.pe32_plus)?;
            if entry == 0 {
                break;
            }
            let slot = add(slot_base, off, "IAT slot overflow")?;
            let pointer = read_entry(mem, slot, view.pe32_plus)?;
            if pointer == target {
                slots.push(slot);
            }
        }
    }
    Ok((view, slots))
}

/// Find every IAT slot in `module_base`'s import table whose current pointer equals `target`.
///
/// Returns the slot addresses in import-table order. A module without an import directory
/// yields an empty list; a corrupt header yields [`IatError::BadPe`].
pub fn find_iat_slots_by_pointer<M: Memory + ?Sized>(
    mem: &M,
    module_base: u64,
    target: u64,
) -> Result<Vec<u64>, IatError> {
    Ok(find_slots(mem, module_base, target)?.1)
}

/// Replace every IAT slot holding `target` with `replacement`.
///
/// Reads all originals before writing; returns one [`IatPatch`] per slot (carrying the
/// original pointer for [`remove_iat_hook`]). A write failure restores the slots already
/// changed and returns [`IatError::Write`]. No matching slot is [`IatError::NoSlots`].
pub fn install_iat_hook<M: Memory + ?Sized>(
    mem: &M,
    module_base: u64,
    target: u64,
    replacement: u64,
) -> Result<Vec<IatPatch>, IatError> {
    let (view, slots) = find_slots(mem, module_base, target)?;
    if slots.is_empty() {
        return Err(IatError::NoSlots);
    }
    let width = if view.pe32_plus { 8u8 } else { 4u8 };
    let mut patches = Vec::with_capacity(slots.len());
    for &slot in &slots {
        let original = read_entry(mem, slot, view.pe32_plus)?;
        patches.push(IatPatch { slot, original, width });
    }
    let new_bytes = entry_bytes(replacement, width);
    for i in 0..patches.len() {
        let slot = patches[i].slot;
        if let Err(err) = mem.write(slot, &new_bytes) {
            for done in &patches[..i] {
                let _ = mem.write(done.slot, &entry_bytes(done.original, done.width));
            }
            return Err(IatError::Write { slot, err });
        }
    }
    Ok(patches)
}

/// Restore every slot in `patches` to its original pointer (reverse order).
///
/// Attempts every slot even if one write fails and returns the first failure; slots that did
/// restore stay restored.
pub fn remove_iat_hook<M: Memory + ?Sized>(
    mem: &M,
    patches: &[IatPatch],
) -> Result<(), IatError> {
    let mut first = None;
    for patch in patches.iter().rev() {
        if let Err(err) = mem.write(patch.slot, &entry_bytes(patch.original, patch.width)) {
            if first.is_none() {
                first = Some(IatError::Write { slot: patch.slot, err });
            }
        }
    }
    match first {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::MockMemory;

    const BASE: u64 = 0x14000_0000;
    const OPT: usize = 0x80 + 24;
    const OPT_SIZE: usize = 240;
    const IMP_RVA: u32 = 0x1000;
    const OFT_RVA: u32 = 0x2000;
    const NAME_RVA: u32 = 0x2100;
    const IAT_RVA: u32 = 0x3000;
    const ORIGINAL_FN: u64 = 0x7FF0_0000_1000;
    const OTHER_FN: u64 = 0x7FF0_0000_2000;
    const REPLACEMENT: u64 = 0x7FF0_0000_3000;

    fn put_u16(buf: &mut [u8], off: usize, v: u16) {
        buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put_u32(buf: &mut [u8], off: usize, v: u32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_u64(buf: &mut [u8], off: usize, v: u64) {
        buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }

    fn put_import_descriptor(buf: &mut [u8], rva: u32, oft: u32, name: u32, ft: u32) {
        let off = rva as usize;
        put_u32(buf, off, oft);
        put_u32(buf, off + 12, name);
        put_u32(buf, off + 16, ft);
    }

    /// Mapped PE32+ image (RVA == offset) with one import descriptor and `pairs` given as
    /// `(iat index -> pointer)` at `IAT_RVA`; also fills the OriginalFirstThunk table.
    fn image_with_iat(iat: &[u64]) -> Vec<u8> {
        let mut b = vec![0u8; 0x4000];
        b[0..2].copy_from_slice(b"MZ");
        put_u32(&mut b, 0x3C, 0x80);
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        put_u16(&mut b, 0x80 + 4, 0x8664);
        put_u16(&mut b, 0x80 + 4 + 16, OPT_SIZE as u16);
        put_u16(&mut b, OPT, 0x020B);
        put_u32(&mut b, OPT + 108, 16);
        let dir = OPT + 112 + IMPORT_DIR_ENTRY * 8;
        put_u32(&mut b, dir, IMP_RVA);
        put_u32(&mut b, dir + 4, (IMPORT_DESCRIPTOR_LEN * 2) as u32);
        put_import_descriptor(&mut b, IMP_RVA, OFT_RVA, NAME_RVA, IAT_RVA);
        // Descriptor at IMP_RVA + 20 is all zeros (terminator).
        for (i, ptr) in iat.iter().enumerate() {
            put_u64(&mut b, OFT_RVA as usize + i * 8, NAME_RVA as u64 + 16 + (i as u64) * 16);
            put_u64(&mut b, IAT_RVA as usize + i * 8, *ptr);
        }
        b
    }

    #[test]
    fn finds_and_patches_every_matching_slot() {
        let mut b = image_with_iat(&[ORIGINAL_FN, OTHER_FN, ORIGINAL_FN, ORIGINAL_FN]);
        let mem = MockMemory::new(BASE, std::mem::take(&mut b));
        let slots = find_iat_slots_by_pointer(&mem, BASE, ORIGINAL_FN).unwrap();
        assert_eq!(
            slots,
            vec![BASE + IAT_RVA as u64, BASE + IAT_RVA as u64 + 16, BASE + IAT_RVA as u64 + 24]
        );
        assert!(find_iat_slots_by_pointer(&mem, BASE, 0xDEAD).unwrap().is_empty());

        let patches = install_iat_hook(&mem, BASE, ORIGINAL_FN, REPLACEMENT).unwrap();
        assert_eq!(patches.len(), 3);
        assert!(patches.iter().all(|p| p.original == ORIGINAL_FN && p.width == 8));
        for &slot in &slots {
            assert_eq!(mem.read_u64(slot).unwrap(), REPLACEMENT);
        }
        // The non-matching slot is untouched.
        assert_eq!(mem.read_u64(BASE + IAT_RVA as u64 + 8).unwrap(), OTHER_FN);

        remove_iat_hook(&mem, &patches).unwrap();
        for &slot in &slots {
            assert_eq!(mem.read_u64(slot).unwrap(), ORIGINAL_FN);
        }
        assert_eq!(mem.read_u64(BASE + IAT_RVA as u64 + 8).unwrap(), OTHER_FN);
        // Removal is idempotent.
        remove_iat_hook(&mem, &patches).unwrap();
        assert_eq!(mem.read_u64(slots[0]).unwrap(), ORIGINAL_FN);
    }

    #[test]
    fn no_slots_and_bad_images() {
        let b = image_with_iat(&[OTHER_FN]);
        let mem = MockMemory::new(BASE, b);
        assert_eq!(
            install_iat_hook(&mem, BASE, ORIGINAL_FN, REPLACEMENT),
            Err(IatError::NoSlots)
        );
        // Not MZ.
        let mem = MockMemory::new(BASE, vec![0u8; 0x400]);
        assert_eq!(
            find_iat_slots_by_pointer(&mem, BASE, ORIGINAL_FN),
            Err(IatError::BadPe("missing MZ signature"))
        );
        // Missing PE signature.
        let mut b = image_with_iat(&[ORIGINAL_FN]);
        b[0x80] = b'X';
        let mem = MockMemory::new(BASE, b);
        assert_eq!(
            find_iat_slots_by_pointer(&mem, BASE, ORIGINAL_FN),
            Err(IatError::BadPe("missing PE signature"))
        );
        // Unsupported magic.
        let mut b = image_with_iat(&[ORIGINAL_FN]);
        put_u16(&mut b, OPT, 0x0307);
        let mem = MockMemory::new(BASE, b);
        assert_eq!(
            find_iat_slots_by_pointer(&mem, BASE, ORIGINAL_FN),
            Err(IatError::BadPe("unsupported optional header magic"))
        );
        // Too small optional header.
        let mut b = image_with_iat(&[ORIGINAL_FN]);
        put_u16(&mut b, 0x80 + 4 + 16, 16);
        let mem = MockMemory::new(BASE, b);
        assert_eq!(
            find_iat_slots_by_pointer(&mem, BASE, ORIGINAL_FN),
            Err(IatError::BadPe("optional header too small for import directory"))
        );
        // No import directory (RVA 0) -> empty list, not an error.
        let mut b = image_with_iat(&[ORIGINAL_FN]);
        put_u32(&mut b, OPT + 112 + IMPORT_DIR_ENTRY * 8, 0);
        let mem = MockMemory::new(BASE, b);
        assert!(find_iat_slots_by_pointer(&mem, BASE, ORIGINAL_FN).unwrap().is_empty());
        assert!(find_slots(&mem, BASE, ORIGINAL_FN).unwrap().1.is_empty());
        // Low NumberOfRvaAndSizes -> no import directory.
        let mut b = image_with_iat(&[ORIGINAL_FN]);
        put_u32(&mut b, OPT + 108, 1);
        let mem = MockMemory::new(BASE, b);
        assert!(find_iat_slots_by_pointer(&mem, BASE, ORIGINAL_FN).unwrap().is_empty());
        // Out-of-range module base -> Mem error.
        let mem = MockMemory::new(BASE, image_with_iat(&[ORIGINAL_FN]));
        assert!(matches!(
            find_iat_slots_by_pointer(&mem, BASE + 0x10_0000, ORIGINAL_FN),
            Err(IatError::Mem(_))
        ));
    }

    #[test]
    fn pe32_layout_uses_four_byte_slots() {
        let mut b = vec![0u8; 0x4000];
        b[0..2].copy_from_slice(b"MZ");
        put_u32(&mut b, 0x3C, 0x80);
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        put_u16(&mut b, 0x80 + 4 + 16, 224);
        put_u16(&mut b, OPT, 0x010B);
        put_u32(&mut b, OPT + 92, 16);
        let dir = OPT + 96 + IMPORT_DIR_ENTRY * 8;
        put_u32(&mut b, dir, IMP_RVA);
        put_u32(&mut b, dir + 4, 40);
        put_import_descriptor(&mut b, IMP_RVA, OFT_RVA, NAME_RVA, IAT_RVA);
        for i in 0..2u32 {
            put_u32(&mut b, OFT_RVA as usize + (i as usize) * 4, NAME_RVA + 16 + i * 16);
            put_u32(&mut b, IAT_RVA as usize + (i as usize) * 4, 0x1000_2000);
        }
        let mem = MockMemory::new(BASE, b);
        let patches = install_iat_hook(&mem, BASE, 0x1000_2000, 0x1000_3000).unwrap();
        assert_eq!(patches.len(), 2);
        assert!(patches.iter().all(|p| p.width == 4 && p.original == 0x1000_2000));
        assert_eq!(mem.read_u32(BASE + IAT_RVA as u64).unwrap(), 0x1000_3000);
        assert_eq!(mem.read_u32(BASE + IAT_RVA as u64 + 4).unwrap(), 0x1000_3000);
        remove_iat_hook(&mem, &patches).unwrap();
        assert_eq!(mem.read_u32(BASE + IAT_RVA as u64).unwrap(), 0x1000_2000);
        assert_eq!(mem.read_u32(BASE + IAT_RVA as u64 + 4).unwrap(), 0x1000_2000);
    }

    /// Memory wrapper that fails writes to one address and forwards the rest.
    struct FailWriteMem {
        inner: MockMemory,
        fail_at: u64,
    }

    impl Memory for FailWriteMem {
        fn read(&self, addr: u64, out: &mut [u8]) -> Result<(), MemError> {
            self.inner.read(addr, out)
        }
        fn write(&self, addr: u64, data: &[u8]) -> Result<(), MemError> {
            if addr == self.fail_at {
                return Err(MemError::Unreadable { addr, len: data.len() });
            }
            self.inner.write(addr, data)
        }
    }

    #[test]
    fn install_rolls_back_written_slots_on_write_failure() {
        let b = image_with_iat(&[ORIGINAL_FN, ORIGINAL_FN, ORIGINAL_FN]);
        let inner = MockMemory::new(BASE, b);
        let fail_at = BASE + IAT_RVA as u64 + 8;
        let mem = FailWriteMem { inner, fail_at };
        let err = install_iat_hook(&mem, BASE, ORIGINAL_FN, REPLACEMENT).unwrap_err();
        assert!(matches!(err, IatError::Write { slot, .. } if slot == fail_at));
        let slot0 = BASE + IAT_RVA as u64;
        assert_eq!(mem.read_u64(slot0).unwrap(), ORIGINAL_FN);
        assert_eq!(mem.read_u64(fail_at).unwrap(), ORIGINAL_FN);
        assert_eq!(mem.read_u64(slot0 + 16).unwrap(), ORIGINAL_FN);
    }

    #[test]
    fn remove_continues_after_failure() {
        let patches = [
            IatPatch { slot: BASE + 0x10, original: 0x1111, width: 8 },
            IatPatch { slot: BASE + 0x20, original: 0x2222, width: 8 },
            IatPatch { slot: BASE + 0x30, original: 0x3333, width: 8 },
        ];
        let inner = MockMemory::new(BASE, vec![0u8; 0x100]);
        inner.write(BASE + 0x10, &0u64.to_le_bytes()).unwrap();
        inner.write(BASE + 0x20, &0u64.to_le_bytes()).unwrap();
        inner.write(BASE + 0x30, &0u64.to_le_bytes()).unwrap();
        let mem = FailWriteMem { inner, fail_at: BASE + 0x20 };
        let err = remove_iat_hook(&mem, &patches).unwrap_err();
        assert!(matches!(err, IatError::Write { slot, .. } if slot == BASE + 0x20));
        // The other two slots were still restored.
        assert_eq!(mem.read_u64(BASE + 0x10).unwrap(), 0x1111);
        assert_eq!(mem.read_u64(BASE + 0x30).unwrap(), 0x3333);
        assert_eq!(mem.read_u64(BASE + 0x20).unwrap(), 0);
    }

    #[test]
    fn error_display_and_traits() {
        assert!(IatError::NoSlots.to_string().contains("no matching IAT slot"));
        assert!(IatError::BadPe("x").to_string().contains("bad PE"));
        assert!(IatError::Mem(MemError::Unsupported).to_string().contains("read failed"));
        assert!(IatError::Write { slot: 0x10, err: MemError::Unsupported }
            .to_string()
            .contains("0x10"));
        let _: &dyn std::error::Error = &IatError::NoSlots;
        assert_eq!(IatError::from(MemError::Unsupported), IatError::Mem(MemError::Unsupported));
    }
}
