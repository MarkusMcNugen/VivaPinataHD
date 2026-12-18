//! Pointer patching: COM vtable slots and the game's import address table.

use core::ffi::c_void;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};

/// Writes `new` into a pointer-sized slot and returns the value it held. Returns `None`, writing
/// nothing, when the slot already holds `new` or its page cannot be made writable.
pub unsafe fn swap_slot(slot: *mut usize, new: usize) -> Option<usize> {
    let prev = unsafe { slot.read() };
    if prev == new {
        return None;
    }
    let mut old = PAGE_PROTECTION_FLAGS(0);
    if let Err(e) = unsafe { VirtualProtect(slot as *const c_void, size_of::<usize>(), PAGE_READWRITE, &mut old) } {
        crate::log::line(&format!("VirtualProtect on slot {slot:p} failed: {e}"));
        return None;
    }
    unsafe { slot.write(new) };
    let mut restored = PAGE_PROTECTION_FLAGS(0);
    if let Err(e) = unsafe { VirtualProtect(slot as *const c_void, size_of::<usize>(), old, &mut restored) } {
        crate::log::line(&format!("restoring protection on slot {slot:p} failed: {e}"));
    }
    Some(prev)
}

/// The vtable slot at byte `offset` of the COM object `object`.
pub unsafe fn vtable_slot(object: *mut c_void, offset: usize) -> *mut usize {
    let vtable = unsafe { *(object as *const *mut u8) };
    unsafe { vtable.add(offset) as *mut usize }
}

unsafe fn c_str<'a>(p: *const u8) -> &'a [u8] {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    unsafe { core::slice::from_raw_parts(p, n) }
}

/// An import of the executable: by name, or by ordinal for DLLs it imports that way.
#[derive(Clone, Copy)]
pub enum Import<'a> {
    Name(&'a str),
    Ordinal(u16),
}

/// Points the executable's import of `name` from `dll` at `new` and returns the address it
/// held, or `None` when the executable does not import it by name.
pub unsafe fn patch_import(dll: &str, name: &str, new: usize) -> Option<usize> {
    unsafe { patch(dll, Import::Name(name), new) }
}

/// Points the executable's import `which` from `dll` at `new` and returns the address it held,
/// or `None` when the executable does not import it that way or the slot already holds `new`.
pub unsafe fn patch(dll: &str, which: Import, new: usize) -> Option<usize> {
    let base = match unsafe { GetModuleHandleW(None) } {
        Ok(m) => m.0 as *const u8,
        Err(e) => {
            crate::log::line(&format!("GetModuleHandleW(None) failed: {e}"));
            return None;
        }
    };
    let read = |p: *const u8| unsafe { (p as *const u32).read_unaligned() } as usize;
    let nt = unsafe { base.add(read(base.add(0x3C))) };
    // PE32: the optional header follows the 4-byte signature and 20-byte file header; its data
    // directory starts at byte 96 and entry 1 is the import table.
    let import_rva = read(unsafe { nt.add(24 + 96 + 8) });
    if import_rva == 0 {
        return None;
    }
    let mut desc = unsafe { base.add(import_rva) };
    loop {
        let name_rva = read(unsafe { desc.add(12) });
        if name_rva == 0 {
            return None;
        }
        if unsafe { c_str(base.add(name_rva)) }.eq_ignore_ascii_case(dll.as_bytes()) {
            let (lookup, iat) = (read(desc), read(unsafe { desc.add(16) }));
            let names = unsafe { base.add(if lookup != 0 { lookup } else { iat }) } as *const u32;
            let slots = unsafe { base.add(iat) } as *mut usize;
            let mut i = 0;
            loop {
                let entry = unsafe { names.add(i).read_unaligned() } as usize;
                if entry == 0 {
                    break;
                }
                let found = match which {
                    Import::Name(name) => entry & 0x8000_0000 == 0 && unsafe { c_str(base.add(entry + 2)) } == name.as_bytes(),
                    Import::Ordinal(ordinal) => entry & 0x8000_0000 != 0 && entry & 0xFFFF == usize::from(ordinal),
                };
                if found {
                    return unsafe { swap_slot(slots.add(i), new) };
                }
                i += 1;
            }
        }
        desc = unsafe { desc.add(20) };
    }
}
