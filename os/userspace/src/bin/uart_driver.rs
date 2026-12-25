#![no_std]
#![no_main]

#[path = "../ipc.rs"]
mod ipc;
#[path = "../syscall.rs"]
mod syscall;

use core::panic::PanicInfo;

/// Console kinds reported by `SYS_UART_INFO(3)`.
const KIND_PL011: u64 = 1;
const KIND_NS16550: u64 = 3;
const UART_DR: usize = 0x00;
const UART_FR: usize = 0x18;
const UART_ICR: usize = 0x44;
const UART_FR_RXFE: u32 = 1 << 4;
const UART_FR_TXFF: u32 = 1 << 5;
/// ICR bits: RXIC (bit 4) and RTIC (bit 6). The receive-timeout flag is raised
/// even when no byte is left in the FIFO, so acknowledging only RXIC leaves the
/// interrupt asserted and the driver spins on it forever.
const UART_RX_RT_CLEAR: u32 = 0x50;
const IPC_INPUT: u8 = 0;
const IPC_OUTPUT: u8 = 1;
const CTRL_Z: u8 = 0x1A;

#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start(target_task_id: u64) -> ! {
    if target_task_id == 0 {
        fail("UART DRIVER INVALID TARGET\r\n");
    }
    // Bind from the live console description, never a per-board constant.
    // Only the PL011 register layout is implemented here; other consoles keep
    // working through the kernel's polling path (Howl falls back to `SYS_READ`).
    let kind = syscall::uart_info(3).unwrap_or(0);
    if kind == KIND_NS16550 {
        // x86_64 PC console: 16550 on a port range. Ring3 reaches it via
        // in/out (the kernel grants IOPL3 to this stage's tasks; per-task
        // IOPB in the TSS replaces that later).
        #[cfg(target_arch = "x86_64")]
        ns16550_loop(target_task_id);
        #[cfg(not(target_arch = "x86_64"))]
        unreachable!()
    }
    if kind != KIND_PL011 {
        syscall::print("UART DRIVER: no PL011 console, kernel handles input\r\n");
        syscall::exit_with_status(syscall::STATUS_NOT_APPLICABLE);
    }
    let Some(phys) = syscall::uart_info(0) else {
        fail("UART DRIVER: no console range\r\n");
    };
    let size = syscall::uart_info(1).unwrap_or(4096).clamp(4096, 0x10000);
    let Some(irq) = syscall::uart_info(2) else {
        fail("UART DRIVER: no console INTID\r\n");
    };
    let Some(base) = syscall::map_phys(phys, size) else {
        fail("UART DRIVER MAP FAILED\r\n");
    };
    if !syscall::bind_irq(irq) {
        fail("UART DRIVER IRQ BIND FAILED\r\n");
    }

    syscall::print("UART DRIVER STARTED\r\n");
    let base = base as usize;
    loop {
        drain_output(base);
        syscall::wait_irq();
        // Drain the whole FIFO: several bytes can arrive between two wakeups and
        // every one of them has to reach the console owner.
        while read32(base + UART_FR) & UART_FR_RXFE == 0 {
            let byte = read32(base + UART_DR) as u8;
            if byte == CTRL_Z {
                syscall::stop_console();
            } else {
                let message = ipc::Message::new(0, &[IPC_INPUT, byte]);
                let _ = syscall::try_send(target_task_id, &message);
            }
        }
        // Acknowledged unconditionally: an RT interrupt may arrive with no byte
        // left to read, and clearing ICR only inside the read branch would leave
        // it pending. The GIC then re-delivers the same event on every unmask.
        write32(base + UART_ICR, UART_RX_RT_CLEAR);
    }
}

fn drain_output(base: usize) {
    loop {
        let mut message = ipc::Message::new(0, &[]);
        if syscall::receive_timeout(&mut message, 0).is_err() {
            return;
        }
        if message.payload[0] != IPC_OUTPUT {
            continue;
        }
        let len = usize::from(message.payload[1]).min(ipc::PAYLOAD_SIZE - 2);
        for &byte in &message.payload[2..2 + len] {
            write_byte(base, byte);
        }
    }
}

fn write_byte(base: usize, byte: u8) {
    while read32(base + UART_FR) & UART_FR_TXFF != 0 {
        core::hint::spin_loop();
    }
    write32(base + UART_DR, u32::from(byte));
}

fn read32(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}

fn write32(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

fn fail(message: &str) -> ! {
    syscall::print(message);
    syscall::exit_with_status(1)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        syscall::park_cpu();
    }
}

/// 16550 polling loop (x86_64): output drains from the IPC queue, input is
/// polled from RBR and forwarded exactly like the PL011 path. `wait_irq`
/// is a plain spin here until the x86_64 kernel wires COM1 IRQ4.
#[cfg(target_arch = "x86_64")]
fn ns16550_loop(target_task_id: u64) -> ! {
    let base = syscall::uart_info(0).unwrap_or(0x3F8) as u16;
    // Enable received-data-available interrupts so a future IRQ4 path has
    // the UART side ready; polling works regardless.
    unsafe { outb(base + 1, 0x01) };
    syscall::print("UART DRIVER STARTED (16550)\r\n");
    loop {
        // Drain pending output messages.
        loop {
            let mut message = ipc::Message::new(0, &[]);
            if syscall::receive_timeout(&mut message, 0).is_err() {
                break;
            }
            if message.payload[0] != IPC_OUTPUT {
                continue;
            }
            let len = usize::from(message.payload[1]).min(ipc::PAYLOAD_SIZE - 2);
            for &byte in &message.payload[2..2 + len] {
                while unsafe { inb(base + 5) } & 0x20 == 0 {
                    core::hint::spin_loop();
                }
                unsafe { outb(base, byte) };
            }
        }
        while unsafe { inb(base + 5) } & 0x01 != 0 {
            let byte = unsafe { inb(base) };
            if byte == CTRL_Z {
                syscall::stop_console();
            } else {
                let message = ipc::Message::new(0, &[IPC_INPUT, byte]);
                let _ = syscall::try_send(target_task_id, &message);
            }
        }
        syscall::wait_irq();
    }
}

#[cfg(target_arch = "x86_64")]
unsafe fn outb(port: u16, value: u8) {
    unsafe {
        core::arch::asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack));
    }
}

#[cfg(target_arch = "x86_64")]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
        core::arch::asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack));
    }
    value
}
