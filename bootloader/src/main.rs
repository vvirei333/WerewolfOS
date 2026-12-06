#![no_std]
#![no_main]

core::arch::global_asm!(include_str!("entry.S"));

mod console;
mod container;
mod fdt;
mod menu;

use core::panic::PanicInfo;

extern "C" {
    static __image_end: u8;
}

#[no_mangle]
pub extern "C" fn silverboot_entry(dtb: u64) -> ! {
    // QEMU passes x0=0 for ELF payloads; find the generated tree in RAM.
    let dtb = if dtb != 0 { dtb } else { find_fdt(0x4000_0000, 0x4800_0000).unwrap_or(0) };
    let fdt = fdt::Fdt::new(dtb);
    let uart = fdt.as_ref().and_then(|f| f.uart());
    // QEMU virt always has a PL011 at 0x0900_0000; use it if the tree parse
    // failed so the loader is never silent on the reference machine.
    let mut con = console::Console::init(uart.or(Some(fdt::Uart { base: 0x0900_0000, geni: false })));

    con.puts("\r\nsilverboot 0.1  dtb=");
    con.hex(dtb);
    if let Some(f) = &fdt {
        if let Some(m) = f.memory() {
            con.puts("  mem=");
            con.hex(m.base);
            con.puts("+");
            con.hex(m.size);
        }
    }
    con.puts("\r\n");

    let start = unsafe { &__image_end as *const u8 as usize };
    let limit = start.saturating_add(64 << 20);
    let Some(container) = container::Container::scan(start, limit) else {
        con.puts("no payload container found\r\n");
        halt();
    };

    let index = menu::run(&mut con, &container, 5000);
    let Some(entry) = container.get(index) else {
        con.puts("bad selection\r\n");
        halt();
    };
    let Some((src, _end)) = container.payload(&entry) else {
        con.puts("bad payload\r\n");
        halt();
    };

    let dst = if entry.load_pa != 0 {
        entry.load_pa as usize
    } else {
        src
    };
    if dst != src {
        unsafe {
            core::ptr::copy(src as *const u8, dst as *mut u8, entry.size as usize);
            core::arch::asm!("dsb sy", "ic iallu", "dsb sy", "isb");
        }
    }

    con.puts("boot: ");
    con.puts(entry.name_str());
    con.puts("\r\n");

    unsafe {
        core::arch::asm!(
            "mov x0, {dtb}",
            "br {entry}",
            dtb = in(reg) dtb,
            entry = in(reg) dst,
            options(noreturn)
        );
    }
}

fn find_fdt(start: usize, end: usize) -> Option<u64> {
    let mut p = start;
    while p + 8 <= end {
        let magic = unsafe { core::ptr::read_volatile(p as *const u32) };
        if u32::from_be(magic) == fdt::MAGIC {
            return Some(p as u64);
        }
        p += 8;
    }
    None
}

fn halt() -> ! {
    loop {
        unsafe { core::arch::asm!("wfe") }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    halt()
}
