//! Image container appended to the loader by tools/mkcontainer.py.

#![allow(dead_code)]

pub const MAGIC: &[u8; 8] = b"SBLD0001";
const HEADER: usize = 16;
const ENTRY: usize = 64;

#[derive(Copy, Clone)]
pub struct Entry {
    pub name: [u8; 32],
    pub offset: u64,
    pub size: u64,
    pub load_pa: u64,
    pub kind: u32,
    pub flags: u32,
}

impl Entry {
    pub fn name_str(&self) -> &str {
        let end = self.name.iter().position(|&b| b == 0).unwrap_or(32);
        core::str::from_utf8(&self.name[..end]).unwrap_or("?")
    }
    pub fn is_default(&self) -> bool {
        self.flags & 1 != 0
    }
}

pub struct Container {
    base: usize,
    count: usize,
}

impl Container {
    /// Finds the container in memory. The loader scans a bounded window after
    /// its own image, so the packer does not need to patch a pointer.
    pub fn scan(start: usize, limit: usize) -> Option<Self> {
        let mut p = (start + 0xfff) & !0xfff;
        while p + HEADER <= limit {
            let magic = unsafe { core::slice::from_raw_parts(p as *const u8, 8) };
            if magic == MAGIC {
                let count = u32::from_le(unsafe { core::ptr::read_volatile((p + 8) as *const u32) }) as usize;
                if count > 0 && count <= 32 && p + HEADER + count * ENTRY <= limit {
                    return Some(Self { base: p, count });
                }
            }
            p += 8;
        }
        None
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn get(&self, index: usize) -> Option<Entry> {
        if index >= self.count {
            return None;
        }
        let p = self.base + HEADER + index * ENTRY;
        let mut name = [0u8; 32];
        unsafe {
            core::ptr::copy_nonoverlapping(p as *const u8, name.as_mut_ptr(), 32);
        }
        Some(Entry {
            name,
            offset: u64::from_le(unsafe { core::ptr::read_volatile((p + 32) as *const u64) }),
            size: u64::from_le(unsafe { core::ptr::read_volatile((p + 40) as *const u64) }),
            load_pa: u64::from_le(unsafe { core::ptr::read_volatile((p + 48) as *const u64) }),
            kind: u32::from_le(unsafe { core::ptr::read_volatile((p + 56) as *const u32) }),
            flags: u32::from_le(unsafe { core::ptr::read_volatile((p + 60) as *const u32) }),
        })
    }

    pub fn payload(&self, entry: &Entry) -> Option<(usize, usize)> {
        let start = self.base.checked_add(entry.offset as usize)?;
        let end = start.checked_add(entry.size as usize)?;
        if self.base + HEADER > start || end > self.base + (1 << 30) {
            return None;
        }
        Some((start, end))
    }
}
