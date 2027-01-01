//! Process-memory abstraction: a safe read/write trait, an in-memory mock and a Windows
//! `ReadProcessMemory`/`VirtualQuery` backend for the current process.
//!
//! [`Memory`] is object-safe and read-first: implementors provide [`Memory::read`], and the
//! typed little-endian helpers (`read_u8`, `read_u16`, `read_u32`, `read_u64`, `read_i32`,
//! `read_f32`) are default methods on top of it. The default [`Memory::write`] returns
//! [`MemError::Unsupported`]; [`MockMemory`] and the Windows [`ProcessMemory`] override it.
//!
//! An empty slice (`len == 0`) reads/writes nothing and returns `Ok(())` without touching
//! memory; `addr == 0` or an `addr + len` overflow is reported as [`MemError::InvalidAddr`].
//!
//! # Verification status
//!
//! [`MockMemory`] is covered by unit tests. The Windows [`ProcessMemory`] backend compiles on
//! `cfg(all(windows, target_pointer_width = "64"))` but has **not been exercised against a real
//! game process**; only its pure protection-mapping helper has unit tests.

use std::cell::{Ref, RefCell};
use std::fmt;

/// Page protection of a memory region, normalised across platforms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protect {
    NoAccess,
    ReadOnly,
    ReadWrite,
    Execute,
    ExecuteRead,
    ExecuteReadWrite,
    Other,
}

/// Error returned by [`Memory`] operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemError {
    /// The requested range lies outside the readable/writable region.
    OutOfRange { addr: u64, len: usize },
    /// The range exists but the page is not committed/accessible, or the OS read/write failed.
    Unreadable { addr: u64, len: usize },
    /// The implementation does not support this operation (e.g. writing on a read-only backend).
    Unsupported,
    /// `addr` was zero or `addr + len` overflowed `u64`.
    InvalidAddr(u64),
}

impl fmt::Display for MemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MemError::OutOfRange { addr, len } => {
                write!(f, "range out of bounds: addr=0x{addr:X} len={len}")
            }
            MemError::Unreadable { addr, len } => {
                write!(f, "memory unreadable: addr=0x{addr:X} len={len}")
            }
            MemError::Unsupported => f.write_str("operation unsupported"),
            MemError::InvalidAddr(addr) => write!(f, "invalid address: 0x{addr:X}"),
        }
    }
}

impl std::error::Error for MemError {}

/// Validate a range against `addr == 0` and overflow. Empty ranges are always valid here.
fn check_range(addr: u64, len: usize) -> Result<(), MemError> {
    if len == 0 {
        return Ok(());
    }
    if addr == 0 {
        return Err(MemError::InvalidAddr(addr));
    }
    addr.checked_add(len as u64)
        .map(|_| ())
        .ok_or(MemError::InvalidAddr(addr))
}

/// Read-mostly abstraction over a process or mock address space.
pub trait Memory {
    /// Copy `out.len()` bytes starting at `addr` into `out`.
    fn read(&self, addr: u64, out: &mut [u8]) -> Result<(), MemError>;

    /// Copy `data` to `addr`. Default implementations reject writes with
    /// [`MemError::Unsupported`].
    fn write(&self, _addr: u64, _data: &[u8]) -> Result<(), MemError> {
        Err(MemError::Unsupported)
    }

    /// Protection of the region containing `addr`, when known.
    fn region_protection(&self, _addr: u64) -> Option<Protect> {
        None
    }

    /// Read `out.len()` bytes into a fresh buffer.
    fn read_vec(&self, addr: u64, len: usize) -> Result<Vec<u8>, MemError> {
        let mut buf = vec![0u8; len];
        self.read(addr, &mut buf)?;
        Ok(buf)
    }

    /// Read one byte.
    fn read_u8(&self, addr: u64) -> Result<u8, MemError> {
        let mut b = [0u8; 1];
        self.read(addr, &mut b)?;
        Ok(b[0])
    }

    /// Read a little-endian `u16`.
    fn read_u16(&self, addr: u64) -> Result<u16, MemError> {
        let mut b = [0u8; 2];
        self.read(addr, &mut b)?;
        Ok(u16::from_le_bytes(b))
    }

    /// Read a little-endian `u32`.
    fn read_u32(&self, addr: u64) -> Result<u32, MemError> {
        let mut b = [0u8; 4];
        self.read(addr, &mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    /// Read a little-endian `u64`.
    fn read_u64(&self, addr: u64) -> Result<u64, MemError> {
        let mut b = [0u8; 8];
        self.read(addr, &mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    /// Read a little-endian `i32`.
    fn read_i32(&self, addr: u64) -> Result<i32, MemError> {
        self.read_u32(addr).map(|v| v as i32)
    }

    /// Read a little-endian IEEE-754 `f32`.
    fn read_f32(&self, addr: u64) -> Result<f32, MemError> {
        self.read_u32(addr).map(f32::from_bits)
    }
}

/// In-memory address space backed by a `Vec<u8>` placed at `base`. Used for offline tests.
///
/// Uses `RefCell` so [`Memory::write`] (`&self`) can mutate the backing bytes safely; this
/// makes the type `!Sync`, which is fine for a test double.
#[derive(Clone, Debug)]
pub struct MockMemory {
    base: u64,
    bytes: RefCell<Vec<u8>>,
}

impl MockMemory {
    /// Create a mock region covering `[base, base + bytes.len())`.
    pub fn new(base: u64, bytes: Vec<u8>) -> Self {
        Self { base, bytes: RefCell::new(bytes) }
    }

    /// Base address of the mock region.
    pub fn base(&self) -> u64 {
        self.base
    }

    /// Backing bytes (immutable borrow), e.g. to inspect writes.
    pub fn slice(&self) -> Ref<'_, [u8]> {
        Ref::map(self.bytes.borrow(), Vec::as_slice)
    }

    /// Backing bytes (mutable), e.g. to simulate game-side writes.
    pub fn slice_mut(&mut self) -> &mut [u8] {
        self.bytes.get_mut().as_mut_slice()
    }

    fn range(&self, addr: u64, len: usize) -> Result<(usize, usize), MemError> {
        if len == 0 {
            return Ok((0, 0));
        }
        if addr < self.base {
            return Err(MemError::OutOfRange { addr, len });
        }
        let off = (addr - self.base) as usize;
        let end = off
            .checked_add(len)
            .ok_or(MemError::OutOfRange { addr, len })?;
        if end > self.bytes.borrow().len() {
            return Err(MemError::OutOfRange { addr, len });
        }
        Ok((off, end))
    }
}

impl Memory for MockMemory {
    fn read(&self, addr: u64, out: &mut [u8]) -> Result<(), MemError> {
        let (start, end) = self.range(addr, out.len())?;
        out.copy_from_slice(&self.bytes.borrow()[start..end]);
        Ok(())
    }

    fn write(&self, addr: u64, data: &[u8]) -> Result<(), MemError> {
        let (start, end) = self.range(addr, data.len())?;
        if !data.is_empty() {
            self.bytes.borrow_mut()[start..end].copy_from_slice(data);
        }
        Ok(())
    }

    fn region_protection(&self, addr: u64) -> Option<Protect> {
        if addr >= self.base && addr < self.base.saturating_add(self.bytes.borrow().len() as u64) {
            Some(Protect::ReadWrite)
        } else {
            None
        }
    }
}

/// Map a Windows `PAGE_*` protection value (low byte, ignoring `PAGE_GUARD`/`PAGE_NOCACHE`) to
/// [`Protect`]. `PAGE_GUARD` (0x100) and `PAGE_NOACCESS` (0x01) both map to
/// [`Protect::NoAccess`].
#[cfg(windows)]
pub fn map_windows_protect(raw: u32) -> Protect {
    const PAGE_NOACCESS: u32 = 0x01;
    const PAGE_READONLY: u32 = 0x02;
    const PAGE_READWRITE: u32 = 0x04;
    const PAGE_WRITECOPY: u32 = 0x08;
    const PAGE_EXECUTE: u32 = 0x10;
    const PAGE_EXECUTE_READ: u32 = 0x20;
    const PAGE_EXECUTE_READWRITE: u32 = 0x40;
    const PAGE_EXECUTE_WRITECOPY: u32 = 0x80;
    const PAGE_GUARD: u32 = 0x100;

    if raw & PAGE_GUARD != 0 {
        return Protect::NoAccess;
    }
    match raw & 0xFF {
        PAGE_NOACCESS => Protect::NoAccess,
        PAGE_READONLY | PAGE_WRITECOPY => Protect::ReadOnly,
        PAGE_READWRITE => Protect::ReadWrite,
        PAGE_EXECUTE => Protect::Execute,
        PAGE_EXECUTE_READ => Protect::ExecuteRead,
        PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY => Protect::ExecuteReadWrite,
        _ => Protect::Other,
    }
}

/// Windows backend for the current process (`GetCurrentProcess` + `ReadProcessMemory` /
/// `VirtualQuery` / `VirtualProtect`). No external crate is used; the few Win32 entry points
/// are declared locally.
///
/// Only built for 64-bit Windows, where `MEMORY_BASIC_INFORMATION` has a known layout.
///
/// **Not yet verified against a running game process** (compile-checked and unit-tested only
/// for the pure protection mapping).
#[cfg(all(windows, target_pointer_width = "64"))]
pub mod windows {
    use super::{check_range, map_windows_protect, MemError, Memory, Protect};
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::mem::size_of;

    type Handle = *mut c_void;
    type Bool = i32;

    const MEM_COMMIT: u32 = 0x1000;
    const PAGE_READWRITE: u32 = 0x04;

    /// Upper bound of the per-thread validated-region cache used by [`ProcessMemory::read`].
    const READABLE_REGIONS_MAX: usize = 128;

    thread_local! {
        /// `[start, end)` regions of the current process this thread already validated through
        /// `VirtualQuery` (committed, readable protection). Inside them a read is a plain copy,
        /// which is what makes the hold layer's per-control reads cheap enough to run every
        /// frame (upstream reads game memory by direct pointer dereference).
        static READABLE_REGIONS: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
    }

    /// Whether cached validation covers `[addr, addr+len)`.
    fn cached_readable(addr: u64, len: usize) -> bool {
        let end = addr.saturating_add(len as u64);
        READABLE_REGIONS.with(|regions| {
            let regions = regions.borrow();
            regions.iter().any(|&(start, stop)| addr >= start && end <= stop)
        })
    }

    /// Caches a region as readable for the current thread.
    fn remember_readable(start: u64, end: u64) {
        READABLE_REGIONS.with(|regions| {
            let mut regions = regions.borrow_mut();
            if regions.iter().any(|&(s, e)| s == start && e == end) {
                return;
            }
            if regions.len() >= READABLE_REGIONS_MAX {
                regions.remove(0);
            }
            regions.push((start, end));
        });
    }

    /// Whether `PAGE_*` protection permits a plain in-process read (guard and execute-only
    /// pages do not; those still go through `ReadProcessMemory`, which reports the failure).
    pub(crate) fn readable_protection(prot: u32) -> bool {
        !matches!(
            map_windows_protect(prot),
            Protect::NoAccess | Protect::Execute | Protect::Other
        )
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct MemoryBasicInformation {
        pub(crate) base_address: *mut c_void,
        pub(crate) allocation_base: *mut c_void,
        pub(crate) allocation_protect: u32,
        _pad0: u32,
        pub(crate) region_size: usize,
        pub(crate) state: u32,
        pub(crate) protect: u32,
        _type_: u32,
        _pad1: u32,
    }

    extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn VirtualQuery(address: *const c_void, buffer: *mut MemoryBasicInformation, length: usize) -> usize;
        fn ReadProcessMemory(
            process: Handle,
            base_address: *const c_void,
            buffer: *mut c_void,
            size: usize,
            bytes_read: *mut usize,
        ) -> Bool;
        fn WriteProcessMemory(
            process: Handle,
            base_address: *mut c_void,
            buffer: *const c_void,
            size: usize,
            bytes_written: *mut usize,
        ) -> Bool;
        fn VirtualProtect(
            address: *mut c_void,
            size: usize,
            new_protect: u32,
            old_protect: *mut u32,
        ) -> Bool;
        fn FlushInstructionCache(process: Handle, base_address: *const c_void, size: usize) -> Bool;
    }

    /// Current-process memory access.
    #[derive(Clone, Copy, Debug)]
    pub struct ProcessMemory {
        handle: Handle,
    }

    // SAFETY: the pseudo-handle from `GetCurrentProcess()` is process-wide and valid for the
    // lifetime of the process; all methods are stateless syscalls.
    unsafe impl Send for ProcessMemory {}
    unsafe impl Sync for ProcessMemory {}

    impl ProcessMemory {
        /// Handle to the calling process.
        pub fn new_current() -> Self {
            Self { handle: unsafe { GetCurrentProcess() } }
        }

        fn query(&self, addr: u64) -> Option<MemoryBasicInformation> {
            let mut mbi = MemoryBasicInformation::default();
            let n = unsafe {
                VirtualQuery(addr as *const c_void, &mut mbi, size_of::<MemoryBasicInformation>())
            };
            if n == size_of::<MemoryBasicInformation>() {
                Some(mbi)
            } else {
                None
            }
        }

    }

    impl Memory for ProcessMemory {
        fn read(&self, addr: u64, out: &mut [u8]) -> Result<(), MemError> {
            if out.is_empty() {
                return Ok(());
            }
            check_range(addr, out.len())?;
            if cached_readable(addr, out.len()) {
                // SAFETY: the range lies inside a region this thread validated through
                // `VirtualQuery` as committed with a readable protection.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        addr as *const u8,
                        out.as_mut_ptr(),
                        out.len(),
                    );
                }
                return Ok(());
            }
            let mut cur = addr;
            let mut done = 0usize;
            while done < out.len() {
                let remaining = out.len() - done;
                let mbi = self
                    .query(cur)
                    .ok_or(MemError::Unreadable { addr: cur, len: remaining })?;
                if mbi.state != MEM_COMMIT || mbi.region_size == 0 {
                    return Err(MemError::Unreadable { addr: cur, len: remaining });
                }
                let region_start = mbi.base_address as usize as u64;
                let region_end = region_start.saturating_add(mbi.region_size as u64);
                if cur < region_start || cur >= region_end {
                    return Err(MemError::Unreadable { addr: cur, len: remaining });
                }
                let chunk = (region_end - cur).min(remaining as u64) as usize;
                if readable_protection(mbi.protect) {
                    // SAFETY: `VirtualQuery` just reported this region committed and readable.
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            cur as *const u8,
                            out[done..].as_mut_ptr(),
                            chunk,
                        );
                    }
                    remember_readable(region_start, region_end);
                } else {
                    let mut got = 0usize;
                    let ok = unsafe {
                        ReadProcessMemory(
                            self.handle,
                            cur as *const c_void,
                            out[done..].as_mut_ptr() as *mut c_void,
                            chunk,
                            &mut got,
                        )
                    };
                    if ok == 0 || got != chunk {
                        return Err(MemError::Unreadable { addr: cur, len: chunk });
                    }
                }
                cur += chunk as u64;
                done += chunk;
            }
            Ok(())
        }

        fn write(&self, addr: u64, data: &[u8]) -> Result<(), MemError> {
            if data.is_empty() {
                return Ok(());
            }
            check_range(addr, data.len())?;
            let mut cur = addr;
            let mut done = 0usize;
            while done < data.len() {
                let remaining = data.len() - done;
                let mbi = self
                    .query(cur)
                    .ok_or(MemError::Unreadable { addr: cur, len: remaining })?;
                if mbi.state != MEM_COMMIT || mbi.region_size == 0 {
                    return Err(MemError::Unreadable { addr: cur, len: remaining });
                }
                let region_start = mbi.base_address as usize as u64;
                let region_end = region_start.saturating_add(mbi.region_size as u64);
                if cur < region_start || cur >= region_end {
                    return Err(MemError::Unreadable { addr: cur, len: remaining });
                }
                let chunk = (region_end - cur).min(remaining as u64) as usize;
                let mut old = 0u32;
                let prot_ok = unsafe {
                    VirtualProtect(cur as *mut c_void, chunk, PAGE_READWRITE, &mut old)
                };
                if prot_ok == 0 {
                    return Err(MemError::Unreadable { addr: cur, len: chunk });
                }
                let mut written = 0usize;
                let write_ok = unsafe {
                    WriteProcessMemory(
                        self.handle,
                        cur as *mut c_void,
                        data[done..].as_ptr() as *const c_void,
                        chunk,
                        &mut written,
                    )
                };
                let mut ignored = 0u32;
                unsafe {
                    VirtualProtect(cur as *mut c_void, chunk, old, &mut ignored);
                }
                if write_ok == 0 || written != chunk {
                    return Err(MemError::Unreadable { addr: cur, len: chunk });
                }
                unsafe {
                    FlushInstructionCache(self.handle, cur as *const c_void, chunk);
                }
                cur += chunk as u64;
                done += chunk;
            }
            Ok(())
        }

        fn region_protection(&self, addr: u64) -> Option<Protect> {
            if addr == 0 {
                return None;
            }
            let mbi = self.query(addr)?;
            if mbi.state != MEM_COMMIT {
                return Some(Protect::NoAccess);
            }
            Some(map_windows_protect(mbi.protect))
        }
    }
}

#[cfg(all(windows, target_pointer_width = "64"))]
pub use windows::ProcessMemory;

#[cfg(test)]
mod tests {
    use super::*;

    fn mock() -> MockMemory {
        MockMemory::new(0x1000, vec![1, 2, 3, 4, 5, 6, 7, 8])
    }

    #[test]
    fn read_whole_and_subrange() {
        let m = mock();
        let mut all = [0u8; 8];
        m.read(0x1000, &mut all).unwrap();
        assert_eq!(all, [1, 2, 3, 4, 5, 6, 7, 8]);
        let mut mid = [0u8; 3];
        m.read(0x1003, &mut mid).unwrap();
        assert_eq!(mid, [4, 5, 6]);
        assert_eq!(m.read_vec(0x1006, 2).unwrap(), vec![7, 8]);
    }

    #[test]
    fn read_cross_region_within_bounds() {
        let m = MockMemory::new(0x2000, (0u8..64).collect());
        let mut buf = [0u8; 16];
        m.read(0x2004, &mut buf).unwrap();
        assert_eq!(buf, [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19]);
    }

    #[test]
    fn addr_below_base_is_out_of_range() {
        let m = mock();
        let mut b = [0u8; 1];
        assert_eq!(m.read(0x0FFF, &mut b), Err(MemError::OutOfRange { addr: 0x0FFF, len: 1 }));
        assert_eq!(m.read(0x0, &mut b), Err(MemError::OutOfRange { addr: 0, len: 1 }));
    }

    #[test]
    fn addr_plus_len_beyond_end_is_out_of_range() {
        let m = mock();
        let mut b = [0u8; 1];
        assert_eq!(m.read(0x1008, &mut b), Err(MemError::OutOfRange { addr: 0x1008, len: 1 }));
        let mut b2 = [0u8; 2];
        assert_eq!(m.read(0x1007, &mut b2), Err(MemError::OutOfRange { addr: 0x1007, len: 2 }));
        // Exact last byte is fine.
        m.read(0x1007, &mut b).unwrap();
        assert_eq!(b[0], 8);
    }

    #[test]
    fn empty_read_is_noop() {
        let m = mock();
        let mut none: [u8; 0] = [];
        m.read(0x9999, &mut none).unwrap();
        m.read(0, &mut none).unwrap();
    }

    #[test]
    fn typed_reads_little_endian() {
        let mut bytes = vec![0u8; 16];
        bytes[0] = 0x78;
        bytes[1] = 0x56;
        bytes[2] = 0x34;
        bytes[3] = 0x12;
        bytes[4..8].copy_from_slice(&(-5i32).to_le_bytes());
        bytes[8..12].copy_from_slice(&1.5f32.to_le_bytes());
        bytes[12..16].copy_from_slice(&0xDEAD_BEEF_u32.to_le_bytes());
        let m = MockMemory::new(0x4000, bytes);
        assert_eq!(m.read_u32(0x4000).unwrap(), 0x1234_5678);
        assert_eq!(m.read_i32(0x4004).unwrap(), -5);
        assert_eq!(m.read_f32(0x4008).unwrap(), 1.5);
        assert_eq!(m.read_u8(0x4003).unwrap(), 0x12);
        assert_eq!(m.read_u16(0x4000).unwrap(), 0x5678);
        assert_eq!(m.read_u64(0x4000).unwrap(), 0xFFFF_FFFB_1234_5678);
        assert_eq!(m.read_u32(0x400C).unwrap(), 0xDEAD_BEEF);
    }

    #[test]
    fn typed_read_out_of_range() {
        let m = MockMemory::new(0x4000, vec![0u8; 4]);
        assert_eq!(m.read_u64(0x4000), Err(MemError::OutOfRange { addr: 0x4000, len: 8 }));
        assert_eq!(m.read_u32(0x4002), Err(MemError::OutOfRange { addr: 0x4002, len: 4 }));
    }

    #[test]
    fn slice_mut_then_read_back() {
        let mut m = mock();
        m.slice_mut()[2] = 0xAA;
        m.slice_mut()[3] = 0xBB;
        assert_eq!(m.read_u16(0x1002).unwrap(), 0xBBAA);
        assert_eq!(&*m.slice(), &[1, 2, 0xAA, 0xBB, 5, 6, 7, 8]);
    }

    #[test]
    fn write_then_read_back() {
        let m = mock();
        m.write(0x1004, &[0x50, 0x60, 0x70]).unwrap();
        assert_eq!(m.read_u32(0x1004).unwrap(), 0x0870_6050);
        assert_eq!(&*m.slice(), &[1, 2, 3, 4, 0x50, 0x60, 0x70, 8]);
        // Writes are bounds-checked like reads.
        assert_eq!(m.write(0x1007, &[1, 2]), Err(MemError::OutOfRange { addr: 0x1007, len: 2 }));
        assert_eq!(m.write(0x0FFF, &[1]), Err(MemError::OutOfRange { addr: 0x0FFF, len: 1 }));
        assert_eq!(&*m.slice(), &[1, 2, 3, 4, 0x50, 0x60, 0x70, 8]);
    }

    #[test]
    fn empty_write_is_noop() {
        let m = mock();
        m.write(0x9999, &[]).unwrap();
        m.write(0, &[]).unwrap();
        assert_eq!(&*m.slice(), &[1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn region_protection_mock() {
        let m = mock();
        assert_eq!(m.region_protection(0x1000), Some(Protect::ReadWrite));
        assert_eq!(m.region_protection(0x1007), Some(Protect::ReadWrite));
        assert_eq!(m.region_protection(0x1008), None);
        assert_eq!(m.region_protection(0x0FFF), None);
    }

    #[test]
    fn default_memory_impl_region_protection_is_none() {
        struct ReadOnly;
        impl Memory for ReadOnly {
            fn read(&self, _addr: u64, out: &mut [u8]) -> Result<(), MemError> {
                out.fill(0xCC);
                Ok(())
            }
        }
        let r = ReadOnly;
        assert_eq!(r.region_protection(0x1000), None);
        assert_eq!(r.read_u32(0x1000).unwrap(), 0xCCCC_CCCC);
        assert_eq!(r.write(0x1000, &[1]), Err(MemError::Unsupported));
    }

    #[test]
    fn mem_error_display() {
        assert!(MemError::Unsupported.to_string().contains("unsupported"));
        assert!(MemError::InvalidAddr(0).to_string().contains("invalid address"));
        assert!(MemError::OutOfRange { addr: 1, len: 2 }.to_string().contains("out of bounds"));
        assert!(MemError::Unreadable { addr: 1, len: 2 }.to_string().contains("unreadable"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_protect_mapping() {
        assert_eq!(map_windows_protect(0x01), Protect::NoAccess);
        assert_eq!(map_windows_protect(0x02), Protect::ReadOnly);
        assert_eq!(map_windows_protect(0x08), Protect::ReadOnly);
        assert_eq!(map_windows_protect(0x04), Protect::ReadWrite);
        assert_eq!(map_windows_protect(0x10), Protect::Execute);
        assert_eq!(map_windows_protect(0x20), Protect::ExecuteRead);
        assert_eq!(map_windows_protect(0x40), Protect::ExecuteReadWrite);
        assert_eq!(map_windows_protect(0x80), Protect::ExecuteReadWrite);
        // PAGE_GUARD forces NoAccess even on readable pages.
        assert_eq!(map_windows_protect(0x104), Protect::NoAccess);
        // Unknown bits fall into Other.
        assert_eq!(map_windows_protect(0x00), Protect::Other);
        assert_eq!(map_windows_protect(0x0100_0000), Protect::Other);
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn direct_read_protections() {
        use windows::readable_protection;
        for prot in [0x02u32, 0x04, 0x08, 0x20, 0x40, 0x80] {
            assert!(readable_protection(prot), "PAGE 0x{prot:02X} is readable");
        }
        for prot in [0x00u32, 0x01, 0x10, 0x104] {
            assert!(!readable_protection(prot), "PAGE 0x{prot:02X} is not direct-readable");
        }
    }
}
