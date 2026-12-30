//! Null-object guards for the title's mission script interpreter (`LARP_SCRIPT_GUARD=1`; off by
//! default).
//!
//! Missions are bytecode programs that one interpreter runs. When a script accesses a field of an
//! object that does not exist (any more), the interpreter reads an address close to zero, where
//! nothing is ever mapped, and the process ends. Here such a read returns zero, such a write is
//! dropped, and the script continues. Scripts rely on that value elsewhere: zero means "no object",
//! and they test for it. Covered are:
//!
//! - *A field of a null object*, read or written, by every instruction the interpreter has for it.
//! - *A value behind an address derived from such an object* (title+0x3DE5030).
//! - *An element of a null list* (title+0x3DE39F1). The interpreter continues as after any element,
//!   with the list's 0 as the result.
//! - *A search in the world that was given no model* (title+0x4AAD563). It returns through its own
//!   "not found".
//! - *One call in one mission* that queries a missing parachute (title+0x3DE5CEA). The answer is
//!   "no".
//!
//! No title code is changed. A vectored exception handler sees the fault first and answers it only
//! at these sites and with these registers; every other fault goes on to LMB as before. There is no
//! cost until the title would have crashed. Build 1.0.2.1 only.
//!
//! Ported from Tequila by recompdev (`script_guard.rs` and `parachute_guard.rs`, commits 39141592,
//! d91f8815 and 07fdd6c9), which has parts of it from the LinkoArts fork through VODKA by skuza
//! (824373ff, 1d09592f) and from Darner by TrustNo1 (e9f9f360 by trustno1-coder). All
//! GPL-3.0-or-later.

use std::ops::Range;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, CONTEXT, EXCEPTION_POINTERS, EXCEPTION_RECORD, ReadProcessMemory,
    WriteProcessMemory,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const SWITCH: &str = "LARP_SCRIPT_GUARD";
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Title code at an offset in its image.
type Code = (usize, &'static [u8]);

/// The interpreter, from its first instruction to the end of its last.
const INTERPRETER: Range<usize> = 0x3DE_2550..0x3DE_9BAB;
/// One of its field reads: `movzx ecx, byte [rcx+rdx+8]`.
const FIELD: Code = (0x3DE_8E27, &[0x0F, 0xB6, 0x4C, 0x11, 0x08]);
/// `mov edx, [rdx]`, then the jump to the next bytecode instruction.
const THROUGH: Code = (0x3DE_5030, &[0x8B, 0x12, 0xE9]);
/// `cmp edx, [rax+8]; jae +11h; imul edx, [rax+10h]`: reads the length of the list.
const LIST: Code = (
    0x3DE_39F1,
    &[0x3B, 0x50, 0x08, 0x73, 0x11, 0x0F, 0xAF, 0x50, 0x10],
);
/// Where it continues after an element: `add qword [r13], -8; jmp`.
const AFTER_LIST: Code = (
    0x3DE_82F7,
    &[0x49, 0x83, 0x45, 0x00, 0xF8, 0xE9, 0x24, 0x13, 0x00, 0x00],
);
/// A method call on an object: `mov rdi, [r15]; mov rcx, rdi; vzeroupper`.
const CALL: Code = (
    0x3DE_5CEA,
    &[0x49, 0x8B, 0x3F, 0x48, 0x89, 0xF9, 0xC5, 0xF8, 0x77],
);
/// Where it continues after such a call.
const AFTER_CALL: Code = (
    0x3DE_5E47,
    &[
        0x4C, 0x8D, 0x25, 0xB2, 0xDA, 0x76, 0x02, 0xE9, 0xD2, 0x37, 0x00, 0x00,
    ],
);
/// The search: `mov rcx, [r14+8]` and the call behind it, before its loop has acquired anything.
const SEARCH: Code = (
    0x4AA_D563,
    &[0x49, 0x8B, 0x4E, 0x08, 0xE8, 0x14, 0x8D, 0x30, 0x00],
);
/// Its own "not found" epilogue: `xor ebp, ebp; mov eax, ebp; add rsp, 78h; pop ...; ret`.
const NOT_FOUND: Code = (
    0x4AA_D5E9,
    &[
        0x31, 0xED, 0x89, 0xE8, 0x48, 0x83, 0xC4, 0x78, 0x5B, 0x5D, 0x5F, 0x5E, 0x41, 0x5C, 0x41,
        0x5D, 0x41, 0x5E, 0x41, 0x5F, 0xC3,
    ],
);

/// An object begins with an 8-byte header; its fields follow.
const FIRST_FIELD: usize = 8;
/// Nothing is ever mapped below this address.
const NOTHING: usize = 0x1_0000;

/// The one method call: the program, its next instruction and the bytes there, the subject, and the
/// callee in the call's registers. It passes three values.
const PROGRAM: u32 = 0x3F82_5ED2;
const NEXT: (usize, [u8; 8]) = (0x1_D31E, [0x20, 0xA6, 0xC7, 0x7A, 0x08, 0xB2, 0xC9, 0xBD]);
const SUBJECT: usize = 0x8639_39B8;
const CALLED: (u64, u64) = (0x82A6, 40);
const PASSED: usize = 3;
/// The size of an entry on the interpreter's stack.
const PLACE: usize = 8;

static BASE: AtomicUsize = AtomicUsize::new(0);
static TIMES: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    /// Loads a general-purpose register completely.
    Read(usize),
    /// Loads a vector register.
    ReadWide(usize),
    /// Stores, or modifies in place.
    Written,
}

/// A field access: `[object + offset + 8]`, the two registers in either order, by an instruction of
/// `len` bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Field {
    access: Access,
    registers: [usize; 2],
    len: usize,
}

/// The operand register and the two address registers, from the ModRM, SIB and displacement bytes:
/// `[a + b + 8]` only.
fn operand(modrm: u8, sib: u8, displacement: u8, rex: u8) -> Option<(usize, [usize; 2])> {
    if modrm & 0xC7 != 0x44 || sib >> 6 != 0 || usize::from(displacement) != FIRST_FIELD {
        return None;
    }
    let register = |low: u8, high: u8| usize::from(low & 7 | (u8::from(rex & high != 0) << 3));
    let index = register(sib >> 3, 2);
    // 4 encodes "no index".
    (index != 4).then(|| (register(modrm >> 3, 4), [register(sib, 1), index]))
}

/// Decodes the instruction at the start of `code`, if it is one that the interpreter uses for
/// fields.
fn field(code: &[u8]) -> Option<Field> {
    let at = |i: usize| code.get(i).copied();
    // Two-byte VEX: 128 bits, no third operand, no prefix (vmovaps).
    if at(0)? == 0xC5 {
        let vex = at(1)?;
        let (register, registers) =
            operand(at(3)?, at(4)?, at(5)?, if vex & 0x80 == 0 { 4 } else { 0 })?;
        let access = match (vex & 0x7F, at(2)?) {
            (0x78, 0x28) => Access::ReadWide(register),
            (0x78, 0x29) => Access::Written,
            _ => return None,
        };
        return Some(Field {
            access,
            registers,
            len: 6,
        });
    }
    let word = at(0)? == 0x66;
    let mut i = usize::from(word);
    let rex = if at(i)? & 0xF0 == 0x40 {
        at(i)? & 0x0F
    } else {
        0
    };
    i += usize::from(at(i)? & 0xF0 == 0x40);
    let opcode = at(i)?;
    i += 1;
    let read = match opcode {
        // 4 or 8 bytes: the upper half of the register is cleared too.
        0x8B if !word => true,
        0x88 | 0x89 => false,
        // 1 or 2 bytes, zero- or sign-extended.
        0x0F if !word && matches!(at(i)?, 0xB6 | 0xB7 | 0xBE | 0xBF) => {
            i += 1;
            true
        }
        // Increment or decrement in place.
        0xFF if !word && (at(i)? >> 3) & 7 <= 1 => false,
        _ => return None,
    };
    let (register, registers) = operand(at(i)?, at(i + 1)?, at(i + 2)?, rex)?;
    Some(Field {
        access: if read {
            Access::Read(register)
        } else {
            Access::Written
        },
        registers,
        len: i + 3,
    })
}

/// The general registers by their numbers.
fn register(ctx: &mut CONTEXT, number: usize) -> &mut u64 {
    match number {
        0 => &mut ctx.Rax,
        1 => &mut ctx.Rcx,
        2 => &mut ctx.Rdx,
        3 => &mut ctx.Rbx,
        4 => &mut ctx.Rsp,
        5 => &mut ctx.Rbp,
        6 => &mut ctx.Rsi,
        7 => &mut ctx.Rdi,
        8 => &mut ctx.R8,
        9 => &mut ctx.R9,
        10 => &mut ctx.R10,
        11 => &mut ctx.R11,
        12 => &mut ctx.R12,
        13 => &mut ctx.R13,
        14 => &mut ctx.R14,
        _ => &mut ctx.R15,
    }
}

/// Reads title memory that may not be mapped: Windows checks the range.
fn read<const N: usize>(address: usize) -> Option<[u8; N]> {
    let (mut bytes, mut got) = ([0u8; N], 0);
    // SAFETY: the destination is a live array of N bytes; the source is checked by the system.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const _,
            bytes.as_mut_ptr().cast(),
            N,
            &mut got,
        )
    };
    (ok != 0 && got == N).then_some(bytes)
}

fn number(base: usize, offset: usize) -> Option<usize> {
    read(base.checked_add(offset)?).map(usize::from_le_bytes)
}

/// Whether the title's code at `code` matches the code analysed here.
fn there(base: usize, code: Code) -> bool {
    // SAFETY: the retail image (its hash was compared as the guard went on), mapped at `base` for
    // good: a read of its code.
    unsafe { std::slice::from_raw_parts((base + code.0) as *const u8, code.1.len()) == code.1 }
}

/// The kind of fault that was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Read(usize),
    Written(usize),
    Entry(u32),
    Search,
    Parachute,
}

/// Answers a fault at one of the sites by changing the thread's registers so that it continues
/// behind it.
fn answer(base: usize, fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> Option<Asked> {
    let low = fault.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
        && fault.NumberParameters >= 2
        && fault.ExceptionInformation[1] < NOTHING;
    if !low || fault.ExceptionFlags != 0 {
        return None;
    }
    let (kind, address) = (fault.ExceptionInformation[0], fault.ExceptionInformation[1]);
    let at = (ctx.Rip as usize).checked_sub(base)?;
    if at == SEARCH.0 {
        // The registers have the values it sets before its loop, and it holds no resource there.
        let first = (ctx.R14, ctx.R15, ctx.Rbx, ctx.Rbp) == (0, 0x40, 0, 0);
        return ((kind, address) == (0, 8)
            && first
            && there(base, SEARCH)
            && there(base, NOT_FOUND))
        .then(|| {
            ctx.Rip = (base + NOT_FOUND.0) as u64;
            Asked::Search
        });
    }
    if !INTERPRETER.contains(&at) {
        return None;
    }
    if at == LIST.0 {
        // The element's index and the list were popped from the script's stack, where the result
        // goes: a 0 already.
        let place = ctx.Rcx as usize;
        let ours = (kind, address, ctx.Rax) == (0, 8, 0)
            && there(base, LIST)
            && there(base, AFTER_LIST)
            && number(ctx.R13 as usize, 0) == place.checked_add(2 * PLACE)
            && number(place, 0) == Some(0);
        return ours.then(|| {
            ctx.Rip = (base + AFTER_LIST.0) as u64;
            Asked::Entry(ctx.Rdx as u32)
        });
    }
    if at == CALL.0 {
        return ((kind, address) == (0, 0) && parachute(base, ctx)).then_some(Asked::Parachute);
    }
    if address < FIRST_FIELD {
        return None;
    }
    if at == THROUGH.0 && there(base, THROUGH) {
        // The address is that of the field: the object's 0 is already included.
        return (ctx.Rdx as usize == address).then(|| {
            ctx.Rdx = 0;
            ctx.Rip += 2;
            Asked::Read(address - FIRST_FIELD)
        });
    }
    // SAFETY: the instruction that just ran, inside the interpreter: there is as much of the image
    // behind it.
    let code = unsafe { ((base + at) as *const [u8; 8]).read_unaligned() };
    let Field {
        access,
        registers,
        len,
    } = field(&code)?;
    let [a, b] = registers.map(|n| *register(ctx, n));
    if a != 0 && b != 0 {
        return None;
    }
    match access {
        Access::Read(n) => *register(ctx, n) = 0,
        // SAFETY: the context's vector registers, saved with every exception; a number is below 16.
        Access::ReadWide(n) => unsafe {
            ctx.Anonymous.FltSave.XmmRegisters[n] = std::mem::zeroed()
        },
        Access::Written => {}
    }
    ctx.Rip += len as u64;
    Some(if access == Access::Written {
        Asked::Written(address - FIRST_FIELD)
    } else {
        Asked::Read(address - FIRST_FIELD)
    })
}

/// The one mission's call on a missing object: the script takes "no" for an answer and has a branch
/// for it.
fn parachute(base: usize, ctx: &mut CONTEXT) -> bool {
    if (ctx.R15, ctx.R14, ctx.Rbx, ctx.Rbp) != (0, PASSED as u64, CALLED.0, CALLED.1)
        || !there(base, CALL)
        || !there(base, AFTER_CALL)
    {
        return false;
    }
    let Some((machine, top)) = the_call(ctx) else {
        return false;
    };
    let mut put = 0;
    // SAFETY: the interpreter's own stack pointer (`the_call` compared it), checked by the system
    // too. The first of the three values, the missing object's 0, stays as the answer; the other
    // two are dropped.
    let ok = unsafe {
        WriteProcessMemory(
            GetCurrentProcess(),
            ctx.R13 as *const _,
            (&raw const top).cast(),
            PLACE,
            &mut put,
        )
    };
    if ok == 0 || put != PLACE {
        return false;
    }
    ctx.Rbp = machine as u64;
    ctx.Rdi = (PASSED * PLACE) as u64;
    ctx.Rip = (base + AFTER_CALL.0) as u64;
    true
}

/// Whether this is that call, by the program, its position in it and the values it passes. Returns
/// the interpreter's data and the end of its stack with only the answer on it.
fn the_call(ctx: &CONTEXT) -> Option<(usize, usize)> {
    let (program, machine) = (
        number(ctx.Rsp as usize, 0x50)?,
        number(ctx.Rsp as usize, 0x58)?,
    );
    let stack = machine.checked_add(0x90)?;
    if stack != ctx.R13 as usize
        || !stack.is_multiple_of(PLACE)
        || read(program.checked_add(0x10)?)? != PROGRAM.to_le_bytes()
    {
        return None;
    }
    let next = number(program, 0xE8)?.checked_add(NEXT.0)?;
    if next != ctx.Rsi as usize
        || number(number(machine, 0x48)?, 0)? != next
        || read(next)? != NEXT.1
    {
        return None;
    }
    let passed = number(stack, 0)?.checked_sub(PASSED * PLACE)?;
    let same = passed.is_multiple_of(PLACE)
        && number(passed, 0)? == 0
        && number(passed, PLACE)? == SUBJECT
        && number(passed, 2 * PLACE)? == 1;
    same.then_some((machine, passed + PLACE))
}

/// Logs what was answered: the first 16 times, and then with increasing intervals.
#[cold]
fn said(asked: Asked, program: u32) {
    let times = TIMES.fetch_add(1, Ordering::Relaxed).saturating_add(1);
    if times > 16 && !times.is_power_of_two() {
        return;
    }
    let what = match asked {
        Asked::Read(field) => format!("read field {field:#x} of a null object: returned zero"),
        Asked::Written(field) => format!("wrote field {field:#x} of a null object: dropped"),
        Asked::Entry(n) => format!("read element {n} of a null list: returned zero"),
        Asked::Search => "searched the world without a model: returned nothing".to_owned(),
        Asked::Parachute => "queried a missing parachute: returned no".to_owned(),
    };
    tracing::warn!("script guard: script {program:#010x} {what} ({times} so far, {SWITCH})");
}

unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes the fault and the registers of the thread it happened on, for this
    // call.
    let (fault, ctx) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
    let Some(asked) = answer(BASE.load(Ordering::Relaxed), fault, ctx) else {
        return 0;
    };
    // The script's hash, for the log; the search is outside the interpreter and has none.
    let program = match asked {
        Asked::Search => 0,
        _ => number(ctx.Rsp as usize, 0x50)
            .and_then(|p| read(p.checked_add(0x10)?))
            .map_or(0, u32::from_le_bytes),
    };
    said(asked, program);
    -1
}

/// Installs the guard. Called once, before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if std::env::var(SWITCH).ok().as_deref().map(str::trim) != Some("1") {
        return;
    }
    if blake3_hex != RETAIL_BUILD {
        tracing::warn!("script guard: unsupported title build, not installed ({SWITCH})");
        return;
    }
    if ![
        FIELD, THROUGH, LIST, AFTER_LIST, CALL, AFTER_CALL, SEARCH, NOT_FOUND,
    ]
    .iter()
    .all(|&code| there(base, code))
    {
        tracing::warn!("script guard: title code does not match, not installed ({SWITCH})");
        return;
    }
    BASE.store(base, Ordering::Relaxed);
    // SAFETY: a handler with the system's signature that lives as long as the program. It is asked
    // before LMB's own, which writes the report of a crash, and answers only the places above.
    if unsafe { AddVectoredExceptionHandler(1, Some(on_fault)) }.is_null() {
        tracing::warn!("script guard: exception handler not installed ({SWITCH})");
        return;
    }
    tracing::info!("script guard: null-object guards installed ({SWITCH})");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every form the interpreter uses, taken from its code, and its meaning.
    const FORMS: &[(&[u8], Access, [usize; 2])] = &[
        (&[0x0F, 0xB6, 0x4C, 0x11, 0x08], Access::Read(1), [1, 2]),
        (&[0x0F, 0xB7, 0x4C, 0x11, 0x08], Access::Read(1), [1, 2]),
        (&[0x0F, 0xBE, 0x4C, 0x11, 0x08], Access::Read(1), [1, 2]),
        (&[0x0F, 0xBF, 0x4C, 0x11, 0x08], Access::Read(1), [1, 2]),
        (&[0x8B, 0x4C, 0x11, 0x08], Access::Read(1), [1, 2]),
        (&[0x8B, 0x44, 0x10, 0x08], Access::Read(0), [0, 2]),
        (&[0x48, 0x8B, 0x54, 0x01, 0x08], Access::Read(2), [1, 0]),
        (&[0x4F, 0x8B, 0x74, 0x3C, 0x08], Access::Read(14), [12, 15]),
        (&[0x4C, 0x8B, 0x44, 0x01, 0x08], Access::Read(8), [1, 0]),
        (&[0x4B, 0x8B, 0x44, 0x3C, 0x08], Access::Read(0), [12, 15]),
        (&[0x49, 0x8B, 0x54, 0x08, 0x08], Access::Read(2), [8, 1]),
        (&[0x88, 0x4C, 0x10, 0x08], Access::Written, [0, 2]),
        (
            &[0x66, 0x42, 0x89, 0x4C, 0x02, 0x08],
            Access::Written,
            [2, 8],
        ),
        (&[0x42, 0x89, 0x4C, 0x02, 0x08], Access::Written, [2, 8]),
        (&[0x4A, 0x89, 0x54, 0x01, 0x08], Access::Written, [1, 8]),
        (&[0x4D, 0x89, 0x44, 0x0F, 0x08], Access::Written, [15, 1]),
        (&[0xFF, 0x4C, 0x11, 0x08], Access::Written, [1, 2]),
        (&[0xFF, 0x44, 0x11, 0x08], Access::Written, [1, 2]),
        (
            &[0xC5, 0xF8, 0x28, 0x44, 0x11, 0x08],
            Access::ReadWide(0),
            [1, 2],
        ),
        (
            &[0xC5, 0xF8, 0x29, 0x44, 0x08, 0x08],
            Access::Written,
            [0, 1],
        ),
    ];

    #[test]
    fn every_form_of_a_field_is_read_right() {
        for &(code, access, registers) in FORMS {
            let longer = [code, &[0xE9, 0xF8]].concat();
            assert_eq!(
                field(&longer),
                Some(Field {
                    access,
                    registers,
                    len: code.len()
                }),
                "{code:02x?}"
            );
        }
        for other in [
            // The object's header, not a field; a call through a table; a jump by one; no index;
            // another displacement; twice the offset; a 2-byte load that leaves the rest of its
            // register.
            &[0x49, 0x8B, 0x3F, 0x48, 0x89, 0xF9, 0xC5][..],
            &[0xFF, 0x50, 0x28, 0, 0, 0],
            &[0xFF, 0x64, 0x11, 0x08, 0, 0],
            &[0x48, 0x8B, 0x44, 0x24, 0x08, 0],
            &[0x0F, 0xB7, 0x44, 0x10, 0x10, 0],
            &[0x8B, 0x44, 0x50, 0x08, 0, 0],
            &[0x66, 0x8B, 0x4C, 0x11, 0x08, 0],
            &[0x0F],
        ] {
            assert_eq!(field(other), None, "{other:02x?}");
        }
    }

    /// The part of the title's image that holds `codes`, and the base address it would have.
    fn image(codes: &[Code]) -> (Vec<u8>, usize) {
        let first = codes.iter().map(|c| c.0).min().unwrap();
        let end = codes.iter().map(|c| c.0 + c.1.len()).max().unwrap();
        let mut image = vec![0x90; end + 16 - first];
        for (at, code) in codes {
            image[at - first..][..code.len()].copy_from_slice(code);
        }
        let base = image.as_ptr() as usize - first;
        (image, base)
    }

    /// A fault at `at` on `address`, with all registers 0.
    fn asked(base: usize, at: usize, address: usize) -> (EXCEPTION_RECORD, CONTEXT) {
        // SAFETY: Windows' own structures of numbers, pointers and bytes.
        let (mut fault, mut ctx): (EXCEPTION_RECORD, CONTEXT) = unsafe { std::mem::zeroed() };
        (
            fault.ExceptionCode,
            fault.NumberParameters,
            fault.ExceptionInformation[1],
        ) = (EXCEPTION_ACCESS_VIOLATION, 2, address);
        ctx.Rip = (base + at) as u64;
        (fault, ctx)
    }

    #[test]
    fn a_field_of_no_object_is_zero_and_any_other_fault_stays_one() {
        for &(code, access, registers) in FORMS {
            let (_image, base) = image(&[(FIELD.0, code)]);
            for missing in 0..2 {
                let (mut fault, mut ctx) = asked(base, FIELD.0, 0x11D);
                (0..16).for_each(|n| *register(&mut ctx, n) = 0x7000_0000 + n as u64);
                let before = ctx.Rip;
                // Both registers are non-null: not this fault.
                assert_eq!(answer(base, &fault, &mut ctx), None);
                *register(&mut ctx, registers[missing]) = 0;
                *register(&mut ctx, registers[1 - missing]) = 0x115;
                // Outside the interpreter; at an address that may be mapped; at an object's header.
                assert_eq!(answer(base + INTERPRETER.len(), &fault, &mut ctx), None);
                for elsewhere in [NOTHING, usize::MAX, 0, 7] {
                    fault.ExceptionInformation[1] = elsewhere;
                    assert_eq!(answer(base, &fault, &mut ctx), None);
                }
                fault.ExceptionInformation[1] = 0x11D;
                assert_eq!(ctx.Rip, before);
                let want = if access == Access::Written {
                    Asked::Written(0x115)
                } else {
                    Asked::Read(0x115)
                };
                assert_eq!(answer(base, &fault, &mut ctx), Some(want), "{code:02x?}");
                assert_eq!(ctx.Rip, before + code.len() as u64);
                if let Access::Read(n) = access {
                    assert_eq!(*register(&mut ctx, n), 0);
                }
            }
        }
    }

    #[test]
    fn a_value_behind_no_object_is_zero() {
        let (_image, base) = image(&[THROUGH]);
        for address in [0x2C, 0x30] {
            let (fault, mut ctx) = asked(base, THROUGH.0, address);
            ctx.Rdx = address as u64;
            assert_eq!(
                answer(base, &fault, &mut ctx),
                Some(Asked::Read(address - 8))
            );
            assert_eq!((ctx.Rdx, ctx.Rip as usize), (0, base + THROUGH.0 + 2));
            // The address of another register: not this fault.
            ctx.Rip -= 2;
            assert_eq!(answer(base, &fault, &mut ctx), None);
        }
    }

    #[test]
    fn a_search_without_a_model_finds_nothing() {
        let (_image, base) = image(&[SEARCH, NOT_FOUND]);
        let (fault, mut ctx) = asked(base, SEARCH.0, 8);
        ctx.R15 = 0x40;
        // Later in its loop it holds a resource, and that is another fault.
        ctx.Rbx = 1;
        assert_eq!(answer(base, &fault, &mut ctx), None);
        ctx.Rbx = 0;
        assert_eq!(answer(base, &fault, &mut ctx), Some(Asked::Search));
        assert_eq!(ctx.Rip as usize, base + NOT_FOUND.0);
        let (_other, base) = image(&[SEARCH, (NOT_FOUND.0, &[0x90; 21])]);
        ctx.Rip = (base + SEARCH.0) as u64;
        assert_eq!(answer(base, &fault, &mut ctx), None);
    }

    #[test]
    fn an_entry_of_no_list_is_zero() {
        let (_image, base) = image(&[LIST, AFTER_LIST]);
        // The script's stack: its top is behind the element's index.
        for (list, want) in [(1usize, None), (0, Some(Asked::Entry(3)))] {
            let stack = [7usize, list, 3, 9];
            let top = [&raw const stack[3] as usize];
            let (mut fault, mut ctx) = asked(base, LIST.0, 8);
            (ctx.R13, ctx.Rcx, ctx.Rdx) = (top.as_ptr() as u64, &raw const stack[1] as u64, 3);
            for (flags, rax) in [(1, 0), (0, 8)] {
                (fault.ExceptionFlags, ctx.Rax) = (flags, rax);
                assert_eq!(answer(base, &fault, &mut ctx), None);
            }
            (fault.ExceptionFlags, ctx.Rax) = (0, 0);
            assert_eq!(answer(base, &fault, &mut ctx), want);
            assert_eq!(
                ctx.Rip as usize,
                base + if want.is_some() { AFTER_LIST.0 } else { LIST.0 }
            );
        }
    }

    #[test]
    fn only_the_one_missions_call_is_told_no() {
        let (_image, base) = image(&[CALL, AFTER_CALL]);
        // One deviation from the expected call at a time; the last case has none.
        for wrong in 0..=7 {
            let mut code = vec![0u8; NEXT.0 + 8];
            code[NEXT.0..].copy_from_slice(&NEXT.1);
            let mut program = [0usize; 30];
            (program[2], program[0xE8 / 8]) = (PROGRAM as usize, code.as_ptr() as usize);
            let next = [code.as_ptr() as usize + NEXT.0];
            let mut stack = [123usize, 0, SUBJECT, 1];
            let mut machine = [0usize; 19];
            let top = stack.as_ptr() as usize + size_of_val(&stack);
            (machine[0x48 / 8], machine[0x90 / 8]) = (next.as_ptr() as usize, top);
            let mut frame = [0usize; 12];
            (frame[0x50 / 8], frame[0x58 / 8]) =
                (program.as_ptr() as usize, machine.as_ptr() as usize);
            let (mut fault, mut ctx) = asked(base, CALL.0, 0);
            (ctx.Rsp, ctx.R13, ctx.R14, ctx.Rsi) = (
                frame.as_ptr() as u64,
                &raw mut machine[0x90 / 8] as u64,
                PASSED as u64,
                next[0] as u64,
            );
            (ctx.Rbx, ctx.Rbp) = CALLED;
            match wrong {
                0 => ctx.R15 = 1,
                1 => ctx.Rsi += 1,
                2 => fault.ExceptionInformation[0] = 1,
                3 => program[2] ^= 1,
                4 => stack[2] ^= 1,
                5 => code[NEXT.0] ^= 1,
                6 => stack[1] = 1,
                _ => {}
            }
            std::hint::black_box((&mut code, &mut program, &mut stack, &mut machine));
            let done = answer(base, &fault, &mut ctx);
            if wrong < 7 {
                assert_eq!(
                    (done, machine[0x90 / 8], ctx.Rip as usize),
                    (None, top, base + CALL.0),
                    "{wrong}"
                );
                continue;
            }
            assert_eq!(done, Some(Asked::Parachute));
            // The missing object's 0 remains on the script's stack.
            assert_eq!(
                (machine[0x90 / 8], stack),
                (top - 2 * PLACE, [123, 0, SUBJECT, 1])
            );
            assert_eq!(
                (ctx.Rip as usize, ctx.Rbp, ctx.Rdi),
                (base + AFTER_CALL.0, machine.as_ptr() as u64, 24)
            );
        }
    }
}
