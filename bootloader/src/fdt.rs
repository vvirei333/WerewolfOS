//! Minimal flattened-device-tree reader for the loader.
//!
//! No allocation, no trust: every offset is bounds-checked against the blob's
//! `totalsize`. Only the facts the menu needs are extracted: the debug UART and
//! the first memory region.

#![allow(dead_code)]

pub const MAGIC: u32 = 0xd00d_feed;

#[derive(Copy, Clone)]
pub struct Fdt {
    base: usize,
    size: usize,
    struct_off: usize,
    strings_off: usize,
    struct_size: usize,
}

#[derive(Copy, Clone)]
pub struct Uart {
    pub base: u64,
    pub geni: bool,
}

#[derive(Copy, Clone)]
pub struct Memory {
    pub base: u64,
    pub size: u64,
}

fn be32(p: usize) -> u32 {
    unsafe { core::ptr::read_volatile(p as *const u32) }.to_be()
}

fn cstr(p: usize, end: usize) -> Option<&'static str> {
    if p >= end {
        return None;
    }
    let mut q = p;
    while q < end && unsafe { core::ptr::read_volatile(q as *const u8) } != 0 {
        q += 1;
    }
    if q >= end {
        return None;
    }
    core::str::from_utf8(unsafe { core::slice::from_raw_parts(p as *const u8, q - p) }).ok()
}

fn align4(x: usize) -> usize {
    (x + 3) & !3
}

fn cells_to_u64(data: usize, cells: u32) -> u64 {
    if cells >= 2 {
        ((be32(data) as u64) << 32) | be32(data + 4) as u64
    } else {
        be32(data) as u64
    }
}

impl Fdt {
    pub fn new(pa: u64) -> Option<Self> {
        let base = pa as usize;
        if be32(base) != MAGIC {
            return None;
        }
        let size = be32(base + 4) as usize;
        if size < 40 || size > 16 << 20 {
            return None;
        }
        let struct_off = be32(base + 8) as usize;
        let strings_off = be32(base + 12) as usize;
        let struct_size = be32(base + 36) as usize;
        if struct_off >= size || strings_off >= size || struct_size > size {
            return None;
        }
        Some(Self { base, size, struct_off, strings_off, struct_size })
    }

    pub fn memory(&self) -> Option<Memory> {
        let end = self.base + self.size;
        let mut p = self.base + self.struct_off;
        let struct_end = p + self.struct_size;
        let mut depth = 0i32;
        let mut name = "";
        let mut is_memory = false;
        let mut reg: Option<(u64, u64)> = None;
        let mut found = None;
        while p + 4 <= struct_end && p < end {
            let tok = be32(p);
            p += 4;
            match tok {
                1 => {
                    let n = cstr(p, end)?;
                    p = align4(p + n.len() + 1);
                    depth += 1;
                    name = n;
                    is_memory = n == "memory" || n.starts_with("memory@");
                    reg = None;
                }
                2 => {
                    if depth == 2 && is_memory {
                        if let Some((a, s)) = reg {
                            found = Some(Memory { base: a, size: s });
                        }
                    }
                    depth -= 1;
                }
                3 => {
                    let len = be32(p) as usize;
                    let nameoff = be32(p + 4) as usize;
                    let data = p + 8;
                    p = align4(data + len);
                    if p > end {
                        return None;
                    }
                    let prop = cstr(self.base + self.strings_off + nameoff, end)?;
                    if prop == "device_type" {
                        // is_memory already set by the node name
                    }
                    if prop == "reg" && len >= 16 {
                        let addr = cells_to_u64(data, 2);
                        let size = cells_to_u64(data + 8, 2);
                        reg = Some((addr, size));
                    }
                }
                9 => break,
                _ => {}
            }
        }
        found
    }

    pub fn uart(&self) -> Option<Uart> {
        let end = self.base + self.size;
        let mut p = self.base + self.struct_off;
        let struct_end = p + self.struct_size;
        let mut depth = 0i32;
        let mut compatible = "";
        let mut reg: Option<u64> = None;
        let mut found = None;
        while p + 4 <= struct_end && p < end {
            let tok = be32(p);
            p += 4;
            match tok {
                1 => {
                    let n = cstr(p, end)?;
                    p = align4(p + n.len() + 1);
                    depth += 1;
                    compatible = "";
                    reg = None;
                }
                2 => {
                    if depth == 2 && !compatible.is_empty() {
                        if let Some(base) = reg {
                            if compatible.contains("pl011") {
                                found = Some(Uart { base, geni: false });
                            } else if compatible.contains("geni") {
                                found = Some(Uart { base, geni: true });
                            }
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                    depth -= 1;
                }
                3 => {
                    let len = be32(p) as usize;
                    let nameoff = be32(p + 4) as usize;
                    let data = p + 8;
                    p = align4(data + len);
                    if p > end {
                        return None;
                    }
                    let prop = cstr(self.base + self.strings_off + nameoff, end)?;
                    if prop == "compatible" && len > 0 {
                        compatible = cstr(data, data + len).unwrap_or("");
                    }
                    if prop == "reg" && len >= 16 {
                        reg = Some(cells_to_u64(data, 2));
                    }
                }
                9 => break,
                _ => {}
            }
        }
        found
    }
}
