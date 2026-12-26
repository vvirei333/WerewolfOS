# PC Alpine desktop stack

WerewolfOS owns the PC Alpine userspace. Silver is its kernel. The package
manifest is `tools/pc-alpine-desktop-packages.txt`; it is checked against the
Alpine v3.24 x86_64 repositories with `python3 tools/check_pc_alpine_desktop.py`
and installed as an optional layer with `python3 tools/build_pc_alpine.py
--with-desktop`.

The manifest covers the Plasma/KWin session, SDDM, Qt Wayland, Xwayland,
portals, Mesa software and virtio userspace, input/session services, audio,
fonts and desktop utilities. Package installation does not enable SDDM or
claim that the session boots. Those services require a real kernel display
interface and device-backed input/audio.

## Installable PC distribution target

The release goal is a public GitHub ISO that a new user can download, verify
with the published checksum, write to a USB stick, boot, and install without
hand-building an image. The USB boots a RAM-resident Alpine Live desktop and
offers a graphical installer, taking some UX cues from Redox's installer.

The installer lists detected disks with model and capacity, requires the user
to select a target, offers automatic and manual EFI/system/root/swap layouts,
shows a final change summary, then installs WerewolfOS, configures the boot
entry and reboots. It must not write any disk before explicit confirmation.
Bring-up and QEMU tests use disposable images. Mobile profiles are outside the
current PC scope.

Installer utilities have their own manifest,
`tools/pc-alpine-installer-packages.txt`, and builder option
`--with-installer`. They provide partition, EFI-media, inventory, network and
recovery tools; they do not themselves implement the SFS1 formatter or perform
an installation. The installation UI and transactional install flow still
need to be built.

Release artifacts include the ISO, SHA-256 checksum, version/release notes,
supported-hardware notes, and a short USB boot/install guide. The acceptance
path is: download -> verify -> USB boot -> Live desktop -> install -> reboot
into the installed system.

## Bring-up order

1. Keep the musl/OpenRC base image reproducible and the desktop package layer
   separately selectable.
2. Provide Silver with a framebuffer/DRM/KMS interface and input event devices.
3. Add QEMU virtio-gpu and virtio-input support, then run the same Alpine image
   with a graphical VM profile.
4. Add physical GPU, USB input and HDA support using the WerewolfOS PC hardware
   profile; do not touch internal storage during first hardware boot.
5. Enable OpenRC services and SDDM only after their kernel interfaces work.
6. Add the RAM Live image and installer after storage discovery, block writes,
   partitioning and reboot paths work on a disposable VM disk.

QEMU and physical hardware are separate acceptance targets. A desktop package
install or a QEMU boot log alone is not evidence that KDE works on the PC.

## Current 12-step tranche

1. Rechecked both repository trees and the existing Limine/Alpine handoff.
2. Built the x86_64 Limine kernel with the Limine configuration selected.
3. Kept Alpine base, desktop, and installer packages in separately selectable
   layers.
4. Added validation of Alpine's published minirootfs SHA-256 before extraction.
5. Made downloads atomic and discard partial or mismatched cached archives.
6. Added the installer package count to the generated rootfs manifest.
7. Added archive byte count and SHA-256 to that manifest.
8. Made the OVMF FAT image size follow the actual kernel and rootfs payload.
9. Added a 128 MiB ESP minimum and an explicit larger-size override.
10. Added recovery-shell `sfs-ls` and `sfs-stat` through Silver's SFS1 reader.
11. Validated SFS1 root inode type and avoided repeated bitmap-sector reads.
12. Kept the live ISO, graphical installer, SFS1 formatter, and disk-install
    transaction marked as incomplete until the needed kernel interfaces exist.

The next gates are to expose a supported block-device/partition API to
userspace, complete Linux process and service lifecycle behavior, implement
the RAM-live image and a non-destructive installer flow, then add graphics
transport and the KDE session. No release ISO or physical PC installation has
been claimed by this tranche.

## Second 12-step tranche

1. Added Limine executable-command-line request/response structures.
2. Read the command line with a bounded 256-byte scan.
3. Match complete space-separated tokens, not substrings.
4. Added `silver`, `alpine-init`, and `recovery` boot modes.
5. Kept `silver` as default and confirmed it still boots embedded `silverd`.
6. Added `SILVER_X86_BOOT_MODE` selection to the OVMF builder.
7. Reject unsupported mode values before creating the image.
8. Routed `alpine-init` through the Alpine module and musl loader.
9. Routed `recovery` directly to the serial recovery shell.
10. Raised default QEMU RAM to 1 GiB for the 77 MiB installer rootfs.
11. Built Alpine/OpenRC plus installer tools: 160 packages, 67.1 MiB rootfs.
12. Confirmed both QEMU paths: `silver` enters `silverd`; `alpine-init`
    executes OpenRC and reads depconfig/deptree, but does not complete a
    verified runlevel service cycle.

The Limine image builder also writes a SHA-256 sidecar. The QEMU result
confirms kernel-to-Alpine init handoff; it does not demonstrate a Live desktop
or a working install transaction.

## Third 12-step tranche

1. Added a bounded RAMFS node table for volatile `/run` state.
2. Rejects parent traversal and overlong RAMFS paths.
3. Creates `/run` and `/run/openrc` directories at runtime initialization.
4. Seeds OpenRC's four expected runtime state files in RAM.
5. Makes `mkdir/mkdirat` validate the parent and return real filesystem errors.
6. Makes `openat` handle existing RAM files plus `O_CREAT` and `O_TRUNC`.
7. Shares RAM file data across open descriptors for read/write/seek.
8. Adds RAM node modes, `fstat`, `fchmod`, and `fchmodat` handling.
9. Returns actual direct children of RAMFS directories through `getdents64`.
10. Adds tar-rootfs directory detection for `open`, access, and `newfstatat`.
11. Adds an opt-in Linux syscall trace including all six argument registers.
12. Removes synthetic clone/wait success; QEMU now exposes the real remaining
    gate: OpenRC's repeated `wait4(-1)` and `rt_sigtimedwait` need child-task
    scheduling and Linux signal delivery.

The RAMFS is deliberately volatile and bounded to 32 nodes with 4 KiB per
file. QEMU confirmed that OpenRC no longer reports the missing depconfig and
deptree files; it still has not reached a verified getty or runlevel session.

## Fourth 12-step tranche

1. Replaced the Limine x86 path's null-only allocator with a bounded heap.
2. Selects backing RAM only from Limine memory-map entries marked usable.
3. Leaves low memory below 16 MiB out of heap selection.
4. Caps the initial heap at 32 MiB for a predictable boot footprint.
5. Accesses the selected physical range through Limine's HHDM response.
6. Initializes the heap once before the Alpine userspace handoff.
7. Makes pre-init allocations and out-of-memory allocations fail closed.
8. Adds deallocation and an atomic allocator lock for shared kernel paths.
9. Prints the chosen physical base, size, and free bytes during boot.
10. Limits repeated unsupported Linux syscall diagnostics to one line per
    syscall number, preserving useful serial output during userspace retries.
11. Builds the release Limine image and boots it under QEMU OVMF; the serial
    log confirms `heap=ready` before rootfs and userspace startup.
12. Confirms the remaining Alpine gate is unchanged: real child tasks,
    scheduling, signals, and wait/reap semantics are still needed for OpenRC.

The heap is kernel memory infrastructure; it does not yet allocate separate
Linux process address spaces and does not establish a completed Alpine boot.

## Fifth 12-step tranche

1. Rebuilt with full Linux syscall tracing for the Alpine init path.
2. Confirmed the loader enters `/sbin/openrc` under the Linux personality.
3. Captured the syscall sequence immediately before OpenRC reports failure.
4. Identified syscall 58 (`vfork`) as the first process creation request.
5. Confirmed `vfork` receives `ENOSYS` because no task context exists.
6. Kept the kernel from returning a fabricated child PID.
7. Added a once-per-number diagnostic naming `vfork` and its reason.
8. Repeated QEMU boot and observed OpenRC's `can't fork` directly after it.
9. Confirmed later socket probes do not create a child task.
10. Confirmed `rt_sigtimedwait` and `wait4(WNOHANG)` happen after the failed
    `vfork`, so they are not the first boot blocker.
11. Recorded the required implementation boundary: saved ring3 register frame,
    independent task stack/address space, scheduler switch, and child reaping.
12. Kept Alpine runlevel startup marked unverified until real process creation
    and parent/child behavior work end to end.

This tranche narrows the boot blocker from “OpenRC stalls” to the missing
Linux process lifecycle. A real `vfork` implementation needs task contexts and
exec address-space separation; returning success without those would corrupt
the parent or misreport a child that never ran.

## Sixth 12-step tranche

1. Added an x86 physical-memory manager separate from the general kernel heap.
2. Uses only physical ranges Limine marks usable.
3. Leaves low memory below 16 MiB outside the allocator.
4. Removes the existing 32 MiB heap range from candidate memory.
5. Tracks discontiguous memory ranges instead of assuming one RAM span.
6. Caps metadata at 64 ranges and physical addresses below the x86 52-bit
   architectural limit.
7. Adds single 4 KiB page allocation from tracked ranges.
8. Adds a bounded recycled-page stack for later `free_page` calls.
9. Rejects unaligned, out-of-range, duplicate, and over-capacity frees.
10. Adds boot diagnostics for region count and total tracked pages.
11. QEMU verifies allocate → HHDM write/read → free → same-page reuse; current
    OVMF reports four ranges and 204,550 pages.
12. Records the next missing layer: task-owned page tables and address-space
    switching; OpenRC still reaches `vfork` and reports `can't fork`.

The physical allocator does not yet back dynamic user mappings or separate
processes. Its QEMU probe validates the RAM map and allocator bookkeeping only.

## Seventh 12-step tranche

1. Added an `AddressSpace` owner using frames from Silver's physical allocator.
2. Allocates a distinct PML4 root for a new address space.
3. Copies the active root so the kernel and HHDM remain mapped.
4. Copies the PDPT that covers the reserved x86 user image window.
5. Copies that window's page directory instead of sharing its mutable entries.
6. Clears the image and stack entries in the new address space.
7. Preserves the active kernel table entries outside that user window.
8. Adds bounds-checked 2 MiB user mapping operations.
9. Adds user-window mapping presence queries for loader setup.
10. Adds explicit CR3 activation and rejects releasing an active root.
11. QEMU activates the private root, keeps kernel serial alive, restores the
    original CR3, and returns all three page-table frames.
12. Leaves OpenRC's process gate honest: no per-task user backing or ring3
    context switch is wired to `vfork` yet.

The initial root-switch probe reported
`aspace-probe=private-user-table-switch-release-ok`; the next tranche adds a
private 4 KiB mapping and data-access check under that root.

## Eighth 12-step tranche

1. Enabled EFER.NXE only after CPUID confirms the processor supports NX.
2. Added 4 KiB leaf page tables inside the private user address space.
3. Bounds-checks each page VA and requires 4 KiB alignment.
4. Allocates a unique physical frame for every mapped user page.
5. Zeroes the frame through HHDM before exposing it to userspace.
6. Supports user, writable, and executable permission selection; non-exec
   mappings use NX and fail closed if NX is unavailable.
7. Rejects duplicate pages and conflicts with existing 2 MiB mappings.
8. Adds a physical-address query for mapped user pages.
9. Adds `unmap_user_page`, invalidates active TLB entries, and returns frames.
10. Extends address-space release to reclaim owned PTE frames and page tables.
11. QEMU maps a private page, switches CR3, writes/reads its user VA, switches
    back, unmaps it, and releases the space successfully.
12. Keeps OpenRC blocked at `vfork`: these mappings are not yet owned by task
    contexts, and no register-frame scheduler has been connected.

The first 4 KiB mapping probe reported `nx=enabled` and
`aspace-probe=user4k-map-access-unmap-release-ok`. This validates one private
page and its permissions path; it does not demonstrate a process fork.

## Ninth 12-step tranche

1. Added an ELF64 loader method owned by the private `AddressSpace`.
2. Accepts only little-endian x86_64 `ET_EXEC` images at this stage.
3. Bounds-checks the ELF header and complete program-header table.
4. Caps program headers at 32 and mapped images at 16 MiB.
5. Validates PT_LOAD file/memory sizes, VA range, offset range, and alignment.
6. Rejects W+X segments and PT_LOAD segments sharing a mapped page.
7. Maps each segment to private, zeroed 4 KiB frames.
8. Copies file bytes through the HHDM and keeps the remaining BSS zero.
9. Derives writable, executable, and NX PTE bits from ELF segment flags.
10. Requires the entry point to lie inside an executable PT_LOAD segment.
11. QEMU loads a two-segment ELF and checks code/data bytes, BSS, RX/RW+NX
    flags, private user-VA access, unmap, and frame cleanup.
12. Leaves ET_DYN relocation, dynamic interpreter launch, and scheduler-backed
    process creation as later layers; OpenRC still reaches `vfork` and fails.

Current QEMU reports `elf-entry=0x40001000 elf-segments=2 elf-pages=2` and
`aspace-probe=elf-load-segment-bss-user-access-release-ok`. This is a kernel
loader probe, not an Alpine process launch.

## Tenth tranche: 24 process-context milestones

### Completed in this tranche

1. Defined a Rust ABI struct for the saved x86 syscall register frame.
2. Preserved all caller-visible registers plus the SysV callee-saved set.
3. Passed the frame pointer as an explicit eighth dispatcher argument.
4. Kept Linux syscall arguments mapped from RDI, RSI, RDX, R10, R8, and R9.
5. Validated those six arguments against the saved register frame.
6. Captured the post-SYSCALL return RIP from RCX.
7. Captured user RFLAGS from R11.
8. Unified assembly and Rust on the same `USER_RSP` storage.
9. Validated the saved user RSP and return RIP before dispatch.
10. Preserved user R10 across return instead of using it as an RSP temporary.
11. Added saved RIP/RSP to opt-in syscall trace records.
12. QEMU reaches musl `arch_prctl`, OpenRC, and the known `vfork` failure
    without the syscall-trampoline #GP seen during the first attempt.

### Remaining scheduler/process gates

13. Add bounded PID allocation and reserve/release task slots safely.
14. Add parent/child ownership and explicit task lifecycle transitions.
15. Associate each task with its own address-space root and kernel stack.
16. Restore a task-owned ring3 frame, including its syscall return value.
17. Switch between tasks at a controlled kernel boundary.
18. Add a ready queue and explicit Ready/Running/Blocked/Zombie transitions.
19. Implement cooperative yield and wakeup before preemption.
20. Add timer-driven preemption only after cooperative switching is stable.
21. Implement fork with private address-space backing and defined memory copy
    semantics.
22. Implement vfork parent suspension and exec/exit wakeup semantics.
23. Implement wait/reap and signal delivery over real task state.
24. Re-run Alpine init and verify actual service children before claiming an
    OpenRC runlevel boot.

The saved frame is stored in PID 1's fixed-capacity task slot, alongside its
parent field, state, and CR3. Each syscall refreshes the saved entry context;
this is not yet a resumable context because the dispatcher does not save the
post-syscall return value or restore the frame. Only PID 1 runs. OpenRC still
returns `can't fork` at syscall 58; items 13–24 remain implementation gates.

## Eleventh tranche: 24 gates from PID 1 metadata to an Alpine service session

1. **Done:** add a fixed-capacity task table with explicit task-state values.
2. **Done:** register the first Linux task as PID 1 with parent 0 and its CR3.
3. **Done:** save the latest syscall-entry frame and expose task identity in
   the QEMU trace (`pid`, `parent`, `state`, `cr3`, and context presence).
4. **Done:** reject duplicate PID 1 initialization instead of overwriting a
   live task slot.
5. **Done:** allocate bounded child PIDs with wraparound and collision checks.
6. **Done:** add reserve, publish, and release operations, validating the
   parent and refusing to release a task with live children.
7. **Done:** enforce valid Reserved/Ready/Running/Blocked/Zombie transitions
   and serialize current-task metadata under the table lock.
8. **Done:** store all user GPRs, user RSP, return flags, and the syscall
   result in the post-dispatch task frame; keep entry values in the local
   diagnostic snapshot.
9. **Done:** allocate a 64 KiB kernel stack per task, check a low-end canary,
   and select its top for SYSCALL and TSS ring3 entry. A hardware-unmapped
   guard page still needs kernel page-table support.
10. **Done:** transfer an owned `AddressSpace` into a published child slot and
    release its user frames/page tables during reaping, with retryable partial
    teardown and active-root protection.
11. **Done:** add a bounded FIFO ready queue with duplicate-enqueue protection
    and stale-state checks.
12. **Done:** add an assembly `iretq` restore trampoline for the saved frame
    and a scheduler handoff helper that selects the CR3 and kernel stack.
13. Add a cooperative switch primitive that preserves kernel callee-saved
    state and stack ownership.
14. Implement `sched_yield` against the ready queue.
15. Add task blocking with an explicit wait reason and no lost wakeups.
16. Add wakeup paths for completed waits and timer deadlines.
17. Implement vfork parent suspension and child return semantics.
18. Implement exec replacement with ELF validation and rollback on failure.
19. Implement fork with private page-table ownership and safe user-page copy.
20. Add clone flags only after process fork semantics are stable.
21. Implement wait4 result delivery, zombie state, and exactly-once reap.
22. Add signal masks, pending signals, and delivery at the user-return boundary.
23. Boot OpenRC with real service children and collect the first failed child
    syscall from the serial trace.
24. Verify one configured OpenRC runlevel reaches a working serial getty in
    QEMU before moving the gate to DRM/KMS, input, and KDE Wayland.

The earlier QEMU trace showed PID 1 reaching OpenRC's `vfork` attempt and
reporting `can't fork`. The PID allocator, slot lifecycle APIs, and expanded
post-syscall frame compile for the Limine target, but have not had a fresh
QEMU runtime pass yet. No service child, getty, graphical stack, or physical
PC boot has been demonstrated. The restore frame covers integer GPRs; x87,
SSE, and AVX state still need an XSAVE policy before switching arbitrary
userspace tasks is safe.
