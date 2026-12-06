//! Plain-text boot menu.

#![allow(dead_code)]

use crate::console::Console;
use crate::container::Container;

/// Returns the chosen container index, or the default when the timeout expires.
pub fn run(console: &mut Console, container: &Container, timeout_ms: u64) -> usize {
    let mut default = 0usize;
    console.puts("\r\nsilverboot 0.1\r\n");
    for i in 0..container.len() {
        if let Some(e) = container.get(i) {
            console.puts(if e.is_default() { " * " } else { "   " });
            console.putc(b'1' + i as u8);
            console.puts(") ");
            console.puts(e.name_str());
            console.puts("\r\n");
            if e.is_default() {
                default = i;
            }
        }
    }
    console.puts("Select [");
    console.putc(b'1' + default as u8);
    console.puts("] (5s): ");

    let start = count();
    let timeout = timeout_ms.saturating_mul(freq() / 1000);
    loop {
        if let Some(c) = console.getc() {
            let idx = c.wrapping_sub(b'1') as usize;
            if idx < container.len() {
                console.puts("\r\n");
                return idx;
            }
        }
        if count().saturating_sub(start) >= timeout {
            console.puts("\r\n");
            return default;
        }
    }
}

fn count() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("mrs {}, cntpct_el0", out(reg) v) };
    v
}

fn freq() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("mrs {}, cntfrq_el0", out(reg) v) };
    if v == 0 { 62_500_000 } else { v }
}
