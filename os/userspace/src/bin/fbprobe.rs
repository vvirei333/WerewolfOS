#![no_std]
#![no_main]

#[path = "../ipc.rs"]
mod ipc;
#[path = "../syscall.rs"]
mod syscall;

use core::panic::PanicInfo;

const SYS_HOST_DISPLAY_MAP: u64 = 130;
const W: u32 = 16;
const H: u32 = 9;
const PIXELS: u64 = 0x100;
const INPUT_OFF: u64 = 0x80000;
const INPUT_DATA: u64 = 0x80010;
const INPUT_EVENTS: u32 = 256;

unsafe fn host_display_map() -> u64 {
    let result: u64;
    core::arch::asm!(
        "svc #0",
        in("x8") SYS_HOST_DISPLAY_MAP,
        inlateout("x0") 0u64 => result,
        options(nostack),
    );
    result
}

fn bars() -> [u32; 8] {
    [
        0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF,
        0xFFFF00FF, 0xFF00FFFF, 0xFFFFFF00, 0xFF808080,
    ]
}

fn paint(base: u64, phase: u32) {
    let colors = bars();
    for y in 0..H {
        for x in 0..W {
            let idx = (((x / 2) + phase) % 8) as usize;
            let color = colors[idx];
            unsafe {
                core::ptr::write_volatile(((base + PIXELS) as *mut u32).add((y * W + x) as usize), color);
            }
        }
    }
    unsafe {
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        let seq = core::ptr::read_volatile((base + 8) as *const u32).wrapping_add(1);
        core::ptr::write_volatile((base + 8) as *mut u32, seq);
    }
}

#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start(_argument: u64) -> ! {
    let base = unsafe { host_display_map() };
    if base == 0 || base == u64::MAX || base == !0u64 {
        syscall::print("fbprobe: host display device unavailable\r\n");
        syscall::exit();
    }
    syscall::print("fbprobe: mapped shared display device at 0x");
    syscall::print_hex_u64(base);
    syscall::print("\r\n");
    unsafe {
        core::ptr::write_volatile((base + 0) as *mut u32, W);
        core::ptr::write_volatile((base + 4) as *mut u32, H);
    }
    paint(base, 0);
    syscall::print("fbprobe: drew 16x9 color bars\r\n");

    let mut frames = 0u64;
    let mut events = 0u64;
    let mut phase = 0u32;
    for tick in 0..500u32 {
        unsafe {
            let head = core::ptr::read_volatile((base + INPUT_OFF) as *const u32);
            let mut tail = core::ptr::read_volatile((base + INPUT_OFF + 4) as *const u32);
            while tail != head {
                let off = INPUT_DATA + (tail as u64) * 16;
                let kind = core::ptr::read_volatile((base + off) as *const u32);
                let x = core::ptr::read_volatile((base + off + 4) as *const u32);
                let y = core::ptr::read_volatile((base + off + 8) as *const u32);
                let pressure = core::ptr::read_volatile((base + off + 12) as *const u32);
                syscall::print("fbprobe: input type=");
                syscall::print_dec_u64(kind as u64);
                syscall::print(" x=");
                syscall::print_dec_u64(x as u64);
                syscall::print(" y=");
                syscall::print_dec_u64(y as u64);
                syscall::print(" pressure=");
                syscall::print_dec_u64(pressure as u64);
                syscall::print("\r\n");
                events += 1;
                tail = (tail + 1) % INPUT_EVENTS;
                core::ptr::write_volatile((base + INPUT_OFF + 4) as *mut u32, tail);
            }
        }
        if tick % 10 == 0 {
            phase = phase.wrapping_add(1);
            paint(base, phase);
            frames += 1;
        }
        syscall::sleep(20);
    }
    syscall::print("fbprobe: done frames=");
    syscall::print_dec_u64(frames);
    syscall::print(" inputEvents=");
    syscall::print_dec_u64(events);
    syscall::print("\r\n");
    syscall::exit();
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("wfe", options(nomem, nostack)) };
    }
}
