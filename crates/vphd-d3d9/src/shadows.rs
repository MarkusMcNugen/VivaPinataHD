//! Soft shadow edges. The game's shadowed pixel shaders compare one sample of the inner or outer
//! shadow map with the pixel's depth from the light, so each shadow-map texel is wholly lit or
//! wholly shadowed and shadow edges step. Three families do it: the objects' (the
//! DefaultWithDualFrustumShadowMapping family; the maps at samplers 15 and 14, read at `t1.wz`
//! and `t1.xy`), the ground's (the pass that writes the screen shadow control map; samplers 1 and
//! 0) and the grass's and a lit surface's (ps_3_0; samplers 4 and 5, read at `v1.xy` and
//! `v1.wz`). `soften` rewrites such a shader's assembly so the comparison is made at nine points a
//! texel apart around that sample, choosing between the maps and comparing with the same depth
//! and constants as the game, and averaged; D3DX assembles the result. A shader whose assembly
//! does not have that shape stays as the game made it, and the log says what was missing.
//!
//! In test mode each softened shader is paired with the game's own, and the script's
//! `set soft_shadows 0` binds the game's in its place (`shown`), for pictures of one view both ways.

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, Ordering};
use std::collections::HashMap;
use std::sync::Mutex;
use windows::core::HRESULT;

use crate::{config, log};

/// One instruction of a disassembly: its line, operation and operands.
struct Instruction<'a> {
    line: usize,
    op: &'a str,
    operands: Vec<&'a str>,
}

fn instructions<'a>(lines: &[&'a str]) -> Vec<Instruction<'a>> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(line, text)| {
            let t = text.trim();
            if t.is_empty() || t.starts_with("//") || t.starts_with('#') {
                return None;
            }
            let code = match t.find("//") {
                Some(at) => t[..at].trim(),
                None => t,
            };
            let (op, rest) = match code.find(' ') {
                Some(at) => (&code[..at], code[at + 1..].trim()),
                None => (code, ""),
            };
            let operands = if rest.is_empty() { Vec::new() } else { rest.split(',').map(str::trim).collect() };
            Some(Instruction { line, op, operands })
        })
        .collect()
}

/// The register an operand names, without negation or swizzle: `r3` for `-r3.y`.
fn register(operand: &str) -> &str {
    let bare = operand.trim_start_matches('-');
    match bare.split_once('.') {
        Some((name, _)) => name,
        None => bare,
    }
}

/// The components an operand selects or masks: `y` for `-r3.y`, all four when it names none.
fn components(operand: &str) -> &str {
    match operand.split_once('.') {
        Some((_, selected)) => selected,
        None => "xyzw",
    }
}

fn is_constant(operand: &str) -> bool {
    let r = register(operand);
    r.len() > 1 && r.starts_with('c') && r[1..].bytes().all(|b| b.is_ascii_digit())
}

/// Whether `i` writes the component of `operand` (its first operand is the destination).
fn writes(i: &Instruction, operand: &str) -> bool {
    if i.op == "def" || i.op.starts_with("dcl") {
        return false;
    }
    let Some(dst) = i.operands.first() else { return false };
    register(dst) == register(operand) && components(operand).chars().any(|c| components(dst).contains(c))
}

/// The highest index of the registers named `<prefix><digits>`, if any is named.
fn highest(instructions: &[Instruction], prefix: char) -> Result<Option<u32>, String> {
    let mut top = None;
    for name in instructions.iter().flat_map(|i| i.operands.iter()).map(|o| register(o)) {
        let Some(digits) = name.strip_prefix(prefix) else { continue };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let n: u32 = digits.parse().map_err(|e| format!("register {name}: {e}"))?;
        top = top.max(Some(n));
    }
    Ok(top)
}

/// Offsets of the eight outer taps as swizzles of `c31 = (texel, -texel, 0, 1/9)`, around the
/// center tap, which reads the game's own coordinates.
const OFFSETS: [Option<&str>; 9] =
    [Some("yyyy"), Some("zyyy"), Some("xyyy"), Some("yzzz"), None, Some("xzzz"), Some("yxxx"), Some("zxxx"), Some("xxxx")];

/// Whether `operand` names an input register (`t1`, `v2.wzzw`), unnegated and unmodified.
fn is_input(operand: &str) -> bool {
    let r = register(operand);
    !operand.starts_with('-') && r.len() > 1 && (r.starts_with('t') || r.starts_with('v')) && r[1..].bytes().all(|b| b.is_ascii_digit())
}

/// The input register, with its swizzle, that the texld at `k` takes its coordinates from: its
/// operand itself, or the source of the `mov <temp>.xy, <input>` that last set the x and y of
/// the temporary it names (a 2D map is read at those two).
fn coordinates<'a>(ins: &[Instruction<'a>], k: usize) -> Result<&'a str, String> {
    let (uv, sampler) = (ins[k].operands[1], ins[k].operands[2]);
    if is_input(uv) {
        return Ok(uv);
    }
    if !uv.starts_with('r') || uv.contains('.') {
        return Err(format!("{sampler} is read at {uv}"));
    }
    let read = format!("{uv}.xy");
    let set = (0..k).rev().find(|&j| writes(&ins[j], &read)).ok_or_else(|| format!("nothing sets {read} before {sampler} is read"))?;
    let m = &ins[set];
    if m.op == "mov" && m.operands.len() == 2 && m.operands[0] == format!("{uv}.xy") && is_input(m.operands[1]) {
        Ok(m.operands[1])
    } else {
        Err(format!("{sampler} is read at {uv}, set by {} {}", m.op, m.operands.join(", ")))
    }
}

/// The assembly of a shadowed pixel shader with its one shadow-map comparison made at nine
/// points `texel` apart (in shadow-map coordinates) and averaged. `outer` and `inner` are the
/// samplers of the outer and inner shadow maps: s14 and s15 in the object shaders, s5 and s4 in
/// the grass and lit-surface shaders.
pub fn rewrite(asm: &str, texel: f32, outer: &str, inner: &str) -> Result<String, String> {
    let lines: Vec<&str> = asm.lines().collect();
    let ins = instructions(&lines);
    let at = |pred: &dyn Fn(&Instruction) -> bool, what: &str| ins.iter().position(pred).ok_or_else(|| format!("no {what}"));
    let outer_at = at(&|i| i.op == "texld" && i.operands.get(2) == Some(&outer), &format!("texld from {outer}"))?;
    let inner_at = at(&|i| i.op == "texld" && i.operands.get(2) == Some(&inner), &format!("texld from {inner}"))?;
    let (outer_uv, inner_uv) = (coordinates(&ins, outer_at)?, coordinates(&ins, inner_at)?);
    let (outer_sample, inner_sample) = (register(ins[outer_at].operands[0]), register(ins[inner_at].operands[0]));
    let select_at = at(
        &|i| {
            i.op == "cmp"
                && i.operands.len() == 4
                && i.operands[2] == format!("{inner_sample}.x")
                && i.operands[3] == format!("{outer_sample}.x")
        },
        "cmp choosing between the inner and outer samples",
    )?;
    let (chosen, condition) = (ins[select_at].operands[0], ins[select_at].operands[1]);
    let negated = format!("-{chosen}");
    let (diff_at, compare_at, depth) = (select_at + 1..ins.len())
        .filter(|&k| ins[k].op == "cmp" && ins[k].operands.len() == 4 && is_constant(ins[k].operands[2]) && is_constant(ins[k].operands[3]))
        .find_map(|k| {
            let difference = ins[k].operands[1];
            if difference.starts_with('-') {
                return None;
            }
            let w = (select_at + 1..k).rev().find(|&j| writes(&ins[j], difference))?;
            let d = &ins[w];
            if d.op != "add" || d.operands.len() != 3 {
                None
            } else if d.operands[1] == negated {
                Some((w, k, d.operands[2]))
            } else if d.operands[2] == negated {
                Some((w, k, d.operands[1]))
            } else {
                None
            }
        })
        .ok_or_else(|| format!("no comparison of {chosen} with the depth (add <depth>, -{chosen}, then cmp with two constants)"))?;
    if let Some(k) = (select_at + 1..diff_at).find(|&k| writes(&ins[k], condition)) {
        return Err(format!("{} changes the choosing condition {condition} before the comparison", ins[k].op));
    }
    let used: Vec<&str> = ins.iter().flat_map(|i| i.operands.iter()).map(|o| register(o)).filter(|r| is_constant(r)).collect();
    let k = (0..32u32).rev().map(|n| format!("c{n}")).find(|c| !used.contains(&c.as_str())).ok_or("no free constant register")?;
    let first = match highest(&ins, 'r')? {
        Some(h) => h + 1,
        None => 0,
    };
    if first + 3 > 31 {
        return Err(format!("no four free temporaries above r{}", first - 1));
    }
    let [coord, out, inn, sum] = [first, first + 1, first + 2, first + 3].map(|n| format!("r{n}"));
    let compare = &ins[compare_at];
    let (if_not_less, if_less) = (compare.operands[2], compare.operands[3]);
    let read = |block: &mut Vec<String>, into: &str, uv: &str, sampler: &str, offset: Option<&str>| match offset {
        Some(swizzle) => {
            block.push(format!("add {coord}.xy, {uv}, {k}.{swizzle}"));
            block.push(format!("texld {into}, {coord}, {sampler}"));
        }
        None if uv.contains('.') => {
            block.push(format!("mov {coord}.xy, {uv}"));
            block.push(format!("texld {into}, {coord}, {sampler}"));
        }
        None => block.push(format!("texld {into}, {uv}, {sampler}")),
    };
    let mut block = Vec::new();
    for (n, offset) in OFFSETS.iter().enumerate() {
        read(&mut block, &out, outer_uv, outer, *offset);
        read(&mut block, &inn, inner_uv, inner, *offset);
        block.push(format!("cmp {inn}.x, {condition}, {inn}.x, {out}.x"));
        block.push(format!("add {inn}.x, {depth}, -{inn}.x"));
        block.push(format!("cmp {inn}.x, {inn}.x, {if_not_less}, {if_less}"));
        block.push(if n == 0 { format!("mov {sum}.x, {inn}.x") } else { format!("add {sum}.x, {sum}.x, {inn}.x") });
    }
    let def = format!("def {k}, {texel:.9}, {:.9}, 0, 0.111111111", -texel);
    let def_after = match ins.iter().filter(|i| i.op == "def").map(|i| i.line).max() {
        Some(line) => line,
        None => ins.first().ok_or("the assembly has no instructions")?.line,
    };
    let diff_line = ins[diff_at].line;
    let mut out_lines = Vec::with_capacity(lines.len() + block.len() + 2);
    for i in &ins {
        if i.line == diff_line {
            out_lines.extend(block.iter().cloned());
        }
        if i.line == compare.line {
            out_lines.push(format!("mul {}, {sum}.x, {k}.w", compare.operands[0]));
        } else if i.operands.is_empty() {
            out_lines.push(i.op.to_string());
        } else {
            out_lines.push(format!("{} {}", i.op, i.operands.join(", ")));
        }
        if i.line == def_after {
            out_lines.push(def.clone());
        }
    }
    Ok(out_lines.join("\n") + "\n")
}

/// The sampler register the shader's constant table gives `name`, as `s4`.
fn sampler_of<'a>(asm: &'a str, name: &str) -> Option<&'a str> {
    asm.lines().find_map(|line| {
        let mut words = line.trim_start().strip_prefix("//")?.split_whitespace();
        if words.next() != Some(name) {
            return None;
        }
        words.next().filter(|r| r.starts_with('s'))
    })
}

/// What `soften` makes of a pixel shader's assembly when it is one of the game's shadowed
/// shaders: its kind, for the log, and its rewrite or why it has none. `None` for any other.
fn rewrite_shader(asm: &str, texel: f32) -> Option<(&'static str, Result<String, String>)> {
    if asm.contains("dcl_2d s14") {
        return Some(("shadowed pixel shader", rewrite(asm, texel, "s14", "s15")));
    }
    let (outer, inner) = (sampler_of(asm, "gOuterShadowTexture")?, sampler_of(asm, "gInnerShadowTexture")?);
    if (outer, inner) == ("s0", "s1") {
        Some(("ground shadow shader", rewrite_ground(asm, texel)))
    } else {
        Some(("other shadowed pixel shader", rewrite(asm, texel, outer, inner)))
    }
}

/// The assembly of one of the game's ground shadow shaders (the runtime-compiled pass that writes
/// shadow amounts into the screen control map: `gOuterShadowTexture` at s0, `gInnerShadowTexture`
/// at s1) with its one comparison made at nine points `texel` apart and averaged, as ps_2_x.
pub fn rewrite_ground(asm: &str, texel: f32) -> Result<String, String> {
    let lines: Vec<&str> = asm.lines().collect();
    let ins = instructions(&lines);
    let at = |pred: &dyn Fn(&Instruction) -> bool, what: &str| ins.iter().position(pred).ok_or_else(|| format!("no {what}"));
    let outer = &ins[at(&|i| i.op == "texld" && i.operands.get(2) == Some(&"s0"), "texld from s0")?];
    let inner = &ins[at(&|i| i.op == "texld" && i.operands.get(2) == Some(&"s1"), "texld from s1")?];
    let (outer_sample, outer_uv) = (register(outer.operands[0]), outer.operands[1]);
    if !outer_uv.starts_with('t') || outer_uv.contains('.') {
        return Err(format!("the outer map is read at {outer_uv}, not at a texture coordinate register"));
    }
    let inner_sample = register(inner.operands[0]);
    let inner_uv = match inner.operands[1] {
        uv if uv.starts_with('t') && !uv.contains('.') => uv.to_string(),
        temp => {
            let reg = register(temp);
            let set = &ins[at(
                &|i| i.op == "mov" && i.operands.len() == 2 && i.operands[0] == format!("{reg}.xy") && i.operands[1].starts_with('t'),
                &format!("mov {reg}.xy, t<n>.<swizzle> for the inner map's coordinates"),
            )?];
            set.operands[1].to_string()
        }
    };
    let select_at = at(
        &|i| i.op == "cmp" && i.operands.len() == 4 && i.operands[0].ends_with(".xy") && !i.operands[2].contains('.') && !i.operands[3].contains('.'),
        "cmp choosing between the inner and outer (distance, sample) pairs",
    )?;
    let select = &ins[select_at];
    let (chosen, condition, inner_pair, outer_pair) = (register(select.operands[0]), select.operands[1], select.operands[2], select.operands[3]);
    at(
        &|i| i.op == "mov" && i.operands.len() == 2 && i.operands[0] == format!("{inner_pair}.y") && i.operands[1] == format!("{inner_sample}.x"),
        &format!("mov {inner_pair}.y, {inner_sample}.x carrying the inner sample"),
    )?;
    let substitute = ins[..select_at].iter().position(|i| {
        i.op == "cmp" && i.operands.len() == 4 && i.operands[0] == format!("{outer_pair}.y") && i.operands[2] == format!("{outer_sample}.x") && is_constant(i.operands[3])
    });
    if substitute.is_none() {
        at(
            &|i| i.op == "mov" && i.operands.len() == 2 && i.operands[0] == format!("{outer_pair}.y") && i.operands[1] == format!("{outer_sample}.x"),
            &format!("mov {outer_pair}.y, {outer_sample}.x carrying the outer sample"),
        )?;
    }
    let diff_at = select_at + 1;
    let d = ins.get(diff_at).ok_or("nothing follows the choice")?;
    let expected = [format!("{chosen}.x"), format!("-{chosen}.x"), format!("{chosen}.y")];
    if d.op != "add" || d.operands.len() != 3 || d.operands.iter().zip(&expected).any(|(have, want)| *have != want.as_str()) {
        return Err(format!("after the choice comes {} {}, not add {chosen}.x, -{chosen}.x, {chosen}.y", d.op, d.operands.join(", ")));
    }
    let compare = ins.get(diff_at + 1).ok_or("nothing follows the difference")?;
    if compare.op != "cmp" || compare.operands.len() != 4 || compare.operands[1] != format!("{chosen}.x") || !is_constant(compare.operands[2]) || !is_constant(compare.operands[3]) {
        return Err(format!("the difference is followed by {} {}, not a comparison with two constants", compare.op, compare.operands.join(", ")));
    }
    let first = match highest(&ins, 'r')? {
        Some(h) => h + 1,
        None => 0,
    };
    if first + 5 > 31 {
        return Err(format!("no six free temporaries above r{}", first - 1));
    }
    let used: Vec<&str> = ins.iter().flat_map(|i| i.operands.iter()).map(|o| register(o)).filter(|r| is_constant(r)).collect();
    let k = (0..31u32).rev().map(|n| format!("c{n}")).find(|c| !used.contains(&c.as_str())).ok_or("no free constant register")?;
    let [coord, out, inn, sum, cond_saved, test_saved] = [0, 1, 2, 3, 4, 5].map(|n| format!("r{}", first + n));
    let saved_condition = if condition.starts_with('-') { format!("-{cond_saved}.x") } else { format!("{cond_saved}.x") };
    let mut block = Vec::new();
    for (n, offset) in OFFSETS.iter().enumerate() {
        match offset {
            None => {
                block.push(format!("texld {out}, {outer_uv}, s0"));
                block.push(format!("mov {coord}.xy, {inner_uv}"));
            }
            Some(swizzle) => {
                block.push(format!("add {coord}.xy, {outer_uv}, {k}.{swizzle}"));
                block.push(format!("texld {out}, {coord}, s0"));
                block.push(format!("add {coord}.xy, {inner_uv}, {k}.{swizzle}"));
            }
        }
        block.push(format!("texld {inn}, {coord}, s1"));
        if let Some(s) = substitute {
            let (subcondition, big) = (ins[s].operands[1], ins[s].operands[3]);
            let saved = if subcondition.starts_with('-') { format!("-{test_saved}.x") } else { format!("{test_saved}.x") };
            block.push(format!("cmp {out}.x, {saved}, {out}.x, {big}"));
        }
        block.push(format!("cmp {inn}.x, {saved_condition}, {inn}.x, {out}.x"));
        block.push(format!("add {inn}.x, {inn}.x, -{chosen}.x"));
        block.push(format!("cmp {inn}.x, {inn}.x, {}, {}", compare.operands[2], compare.operands[3]));
        block.push(if n == 0 { format!("mov {sum}.x, {inn}.x") } else { format!("add {sum}.x, {sum}.x, {inn}.x") });
    }
    let def = format!("def {k}, {texel:.9}, {:.9}, 0, 0.111111111", -texel);
    let def_after = match ins.iter().filter(|i| i.op == "def").map(|i| i.line).max() {
        Some(line) => line,
        None => ins.first().ok_or("the assembly has no instructions")?.line,
    };
    let mut out_lines = Vec::with_capacity(lines.len() + block.len() + 4);
    for (index, i) in ins.iter().enumerate() {
        if Some(index) == substitute {
            out_lines.push(format!("mov {test_saved}.x, {}", ins[index].operands[1].trim_start_matches('-')));
        }
        if index == select_at {
            out_lines.push(format!("mov {cond_saved}.x, {}", condition.trim_start_matches('-')));
        }
        if index == diff_at {
            out_lines.extend(block.iter().cloned());
        }
        if i.line == compare.line {
            out_lines.push(format!("mul {}, {sum}.x, {k}.w", compare.operands[0]));
        } else if i.op == "ps_2_0" {
            out_lines.push("ps_2_x".to_string());
        } else if i.operands.is_empty() {
            out_lines.push(i.op.to_string());
        } else {
            out_lines.push(format!("{} {}", i.op, i.operands.join(", ")));
        }
        if i.line == def_after {
            out_lines.push(def.clone());
        }
    }
    Ok(out_lines.join("\n") + "\n")
}

/// Shader bytecode from D3DX's assembler for `text`.
fn assemble(text: &str) -> Result<Vec<u32>, String> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let d3dx = unsafe { GetModuleHandleW(windows::core::w!("d3dx9_33.dll")) }.map_err(|e| format!("d3dx9_33.dll: {e}"))?;
    let Some(f) = (unsafe { GetProcAddress(d3dx, windows::core::PCSTR(c"D3DXAssembleShader".as_ptr().cast())) }) else {
        return Err("D3DXAssembleShader not found".into());
    };
    type Assemble = unsafe extern "system" fn(*const u8, u32, *const c_void, *mut c_void, u32, *mut *mut c_void, *mut *mut c_void) -> HRESULT;
    let assemble: Assemble = unsafe { core::mem::transmute(f) };
    let (mut shader, mut errors): (*mut c_void, *mut c_void) = (core::ptr::null_mut(), core::ptr::null_mut());
    // D3DX's assembler can read its source to a terminating NUL whatever length it is given.
    let source: Vec<u8> = text.bytes().chain([0]).collect();
    let hr = unsafe { assemble(source.as_ptr(), text.len() as u32, core::ptr::null(), core::ptr::null_mut(), 0, &mut shader, &mut errors) };
    let message = unsafe { take_buffer(errors) };
    let bytes = unsafe { take_buffer(shader) };
    if hr.is_err() {
        let said = match message {
            Some(m) => String::from_utf8_lossy(&m).trim_end_matches('\0').trim().to_string(),
            None => "no message".into(),
        };
        return Err(format!("D3DXAssembleShader {:#010x}: {said}", hr.0));
    }
    let bytes = bytes.ok_or("D3DXAssembleShader gave no bytecode")?;
    let (words, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        return Err(format!("D3DXAssembleShader gave {} bytes, not whole tokens", bytes.len()));
    }
    Ok(words.iter().map(|w| u32::from_le_bytes(*w)).collect())
}

/// The contents of an `ID3DXBuffer`, which is released.
unsafe fn take_buffer(buffer: *mut c_void) -> Option<Vec<u8>> {
    if buffer.is_null() {
        return None;
    }
    let table = unsafe { *(buffer as *const *const usize) };
    let release: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { core::mem::transmute(*table.add(2)) };
    let pointer: unsafe extern "system" fn(*mut c_void) -> *const u8 = unsafe { core::mem::transmute(*table.add(3)) };
    let size: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { core::mem::transmute(*table.add(4)) };
    let bytes = unsafe { core::slice::from_raw_parts(pointer(buffer), size(buffer) as usize) }.to_vec();
    unsafe { release(buffer) };
    Some(bytes)
}

/// The number of whole tokens readable from `at` to the end of the committed memory region
/// holding it; 0 when `at` is not in committed, readable memory.
fn readable_tokens(at: *const u32) -> usize {
    use windows::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
    let mut info = MEMORY_BASIC_INFORMATION::default();
    let got = unsafe { VirtualQuery(Some(at.cast()), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
    if got == 0 || info.State != MEM_COMMIT || info.Protect.0 == 0 || info.Protect.0 & (PAGE_GUARD.0 | PAGE_NOACCESS.0) != 0 {
        return 0;
    }
    (info.BaseAddress as usize + info.RegionSize - at as usize) / 4
}

/// The number of tokens in the pixel shader bytecode at `function`, through its end token, or why
/// it has none: it is not in readable memory, its version token is not a ps_2_0 to ps_3_x
/// pixel shader's (only those carry each instruction's length), or no end token comes before the
/// readable memory holding it ends. Reads nothing past that memory.
unsafe fn token_count(function: *const u32) -> Result<usize, String> {
    let limit = readable_tokens(function);
    let first: Vec<String> = (0..limit.min(12)).map(|i| format!("{:08x}", unsafe { *function.add(i) })).collect();
    if limit == 0 {
        return Err("the bytecode is not in readable memory".into());
    }
    let version = unsafe { *function };
    if version >> 16 != 0xFFFF || !(2..=3).contains(&((version >> 8) & 0xFF)) {
        return Err(format!("version token {version:#010x} is not a ps_2_0 to ps_3_x pixel shader's (first tokens {})", first.join(" ")));
    }
    let mut i = 1usize;
    while i < limit {
        let token = unsafe { *function.add(i) };
        if token == 0x0000_FFFF {
            return Ok(i + 1);
        }
        i += 1 + if token & 0xFFFF == 0xFFFE { ((token >> 16) & 0x7FFF) as usize } else { ((token >> 24) & 0x0F) as usize };
    }
    Err(format!("no end token in the {limit} readable tokens (first tokens {})", first.join(" ")))
}

/// Softened bytecode for the pixel shader the game is creating from `function`, when soft
/// shadows are on and it is a shadowed shader of the expected shape; every outcome but "not a
/// shadowed shader" is logged.
pub fn soften(function: *const u32) -> Option<Vec<u32>> {
    let c = config::get();
    if !c.soft_shadows || function.is_null() {
        return None;
    }
    let count = match unsafe { token_count(function) } {
        Ok(count) => count,
        Err(e) => {
            log::line(&format!("pixel shader at {:#x} left as it was made: {e}", function as usize));
            return None;
        }
    };
    let tokens = unsafe { core::slice::from_raw_parts(function, count) };
    let text = match crate::probe::disassemble(tokens) {
        Ok(text) => text,
        Err(e) => {
            log::line(&format!("pixel shader at {:#x}: disassembly failed ({e}); left as the game made it", function as usize));
            return None;
        }
    };
    let texel = 1.0 / (1344.0 * c.shadow_scale as f32);
    let (kind, rewritten) = rewrite_shader(&text, texel)?;
    let soft = match rewritten {
        Ok(soft) => soft,
        Err(e) => {
            log::line(&format!("{kind} of {count} tokens left as the game made it: {e}"));
            return None;
        }
    };
    match assemble(&soft) {
        Ok(bytecode) => {
            log::line(&format!("{kind} of {count} tokens softened: nine shadow samples, {} tokens", bytecode.len()));
            Some(bytecode)
        }
        Err(e) => {
            log::line(&format!("{kind} of {count} tokens left as the game made it: {e}"));
            None
        }
    }
}

/// The script's `set soft_shadows 0`: bind each softened shader's original in its place.
static SHOW_HARD: AtomicBool = AtomicBool::new(false);
/// Softened shaders and the game's own each replaced, made in test mode only.
static PAIRS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);

fn pairs() -> std::sync::MutexGuard<'static, Option<HashMap<usize, usize>>> {
    match PAIRS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Records that `soft` replaced `original`; the original is kept for the life of the process.
pub fn pair(soft: *mut c_void, original: *mut c_void) {
    pairs().get_or_insert_with(HashMap::new).insert(soft as usize, original as usize);
}

/// Binds the game's own shaders in place of the softened ones (`on`) or the softened ones again.
/// Returns how many softened shaders have their original.
pub fn show_hard(on: bool) -> usize {
    SHOW_HARD.store(on, Ordering::Release);
    match pairs().as_ref() {
        Some(p) => p.len(),
        None => 0,
    }
}

/// The pixel shader to bind in place of `shader`: its original while `show_hard` is on, else
/// `shader` itself.
pub fn shown(shader: *mut c_void) -> *mut c_void {
    if shader.is_null() || !SHOW_HARD.load(Ordering::Acquire) {
        return shader;
    }
    match pairs().as_ref().and_then(|p| p.get(&(shader as usize))) {
        Some(&original) => original as *mut c_void,
        None => shader,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shadow test of the game's ps_main_NBT0PC00000P0000_00_003010101_0115 shader as
    /// D3DXDisassembleShader prints it, cut to the instructions around it.
    const SAMPLE: &str = "    ps_2_x
    def c0, -0, 1, 0.693147182, -400
    dcl t0  // positionAndSpecularPower<0,1,2,3>
    dcl t1  // shadowCoords<0,1,2,3>
    dcl_2d s14
    dcl_2d s15
#line 76 \"x.HLSL\"
    mov r0.xy, t1.wzzw
    texld r2, t1, s14  // PrimarySample<0>
    texld r1, r0, s15  // PrimarySample<0>
    mov_sat r0, t1
    add r0, r0, -t1  // Scratch<0,1,2,3>
    abs r0, r0.xzyw
    add r3.xy, r0.zwzw, r0  // Scratch<0,2>
    mov r0, c13  // ::gInnerShadowBufferZTransform<0,1,2,3>
    cmp r0, -r3.y, r0, c14  // ShadowBufferZTransform<0,1,2,3>
    dp3 r1.z, t0, r0  // Scratch<0>
    cmp r1.w, -r3.y, r1.x, r2.x  // PrimarySample<0>
    add r0.w, r0.w, r1.z  // Scratch<0>
    add r0.w, -r1.w, r0.w
    cmp r0.w, r0.w, c0.x, c0.y  // ShadowMappingResult<3>
    cmp r3.w, -r3.x, r0.w, c9.x  // ShadowMappingResult<3>
    mov oC0, r3.w
";

    #[test]
    fn the_shadow_comparison_becomes_nine_averaged_taps() {
        let soft = match rewrite(SAMPLE, 0.25, "s14", "s15") {
            Ok(soft) => soft,
            Err(e) => panic!("the sample has the expected shape: {e}"),
        };
        let count = |needle: &str| soft.lines().filter(|l| l.contains(needle)).count();
        assert_eq!(count(", s14"), 10, "{soft}");
        assert_eq!(count(", s15"), 10, "{soft}");
        assert!(soft.contains("def c31, 0.250000000, -0.250000000, 0, 0.111111111"), "{soft}");
        assert!(soft.contains("mul r0.w, r7.x, c31.w"), "{soft}");
        assert!(!soft.contains("cmp r0.w, r0.w, c0.x, c0.y"), "{soft}");
        assert!(soft.contains("cmp r6.x, -r3.y, r6.x, r5.x"), "{soft}");
        assert!(soft.contains("add r6.x, r0.w, -r6.x"), "{soft}");
        assert!(soft.contains("cmp r3.w, -r3.x, r0.w, c9.x"), "{soft}");
        let lines: Vec<&str> = soft.lines().collect();
        let first_tap = lines.iter().position(|l| *l == "add r4.xy, t1, c31.yyyy");
        let difference = lines.iter().position(|l| *l == "add r0.w, -r1.w, r0.w");
        assert!(matches!((first_tap, difference), (Some(a), Some(b)) if a < b), "{soft}");
    }

    /// Every distinct shadowed pixel shader a trace run disassembled into
    /// `%LOCALAPPDATA%\VivaPinataHD\trace\shaders` is rewritten and assembled by D3DX; run with
    /// `cargo test -- --ignored` on a machine that has played with trace on.
    #[test]
    #[ignore]
    fn every_saved_shadowed_shader_rewrites_and_assembles() {
        use windows::Win32::System::LibraryLoader::LoadLibraryW;
        let Some(local) = std::env::var_os("LOCALAPPDATA") else { panic!("LOCALAPPDATA is unset") };
        let dir = std::path::Path::new(&local).join("VivaPinataHD").join("trace").join("shaders");
        // D3DX loads "d3d9.dll" by name, which from this test's folder is the mod's own proxy
        // (cargo writes it beside the test); with the system's loaded first, D3DX uses that.
        if !unsafe { crate::load_system_d3d9(None) } {
            panic!("the system d3d9.dll did not load");
        }
        if let Err(e) = unsafe { LoadLibraryW(windows::core::w!("d3dx9_33.dll")) } {
            panic!("d3dx9_33.dll: {e}");
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => panic!("{}: {e}", dir.display()),
        };
        let mut seen = std::collections::HashSet::new();
        let (mut tried, mut failures) = (0, Vec::new());
        for entry in entries {
            let path = match entry {
                Ok(entry) => entry.path(),
                Err(e) => panic!("listing {}: {e}", dir.display()),
            };
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) => panic!("{}: {e}", path.display()),
            };
            let code: Vec<&str> = text.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
            let Some((_, rewritten)) = rewrite_shader(&text, 1.0 / 5376.0) else { continue };
            if !seen.insert(code.join("\n")) {
                continue;
            }
            tried += 1;
            if let Err(e) = rewritten.and_then(|soft| assemble(&soft)) {
                failures.push(format!("{}: {e}", path.display()));
            }
        }
        assert!(tried > 0, "no shadowed shaders in {}", dir.display());
        assert!(failures.is_empty(), "{} of {tried} failed:\n{}", failures.len(), failures.join("\n"));
    }

    /// The game's terrain-chunk ground shadow shader (compiled at run time) as
    /// D3DXDisassembleShader prints it, comments trimmed.
    const GROUND: &str = "    ps_2_0
    def c0, 1, 100000, 0, 0
    dcl t0
    dcl t1.xyz
    dcl t2.xy
    dcl_2d s0
    dcl_2d s1
    texld r0, t1, s0  // PrimaryShadowSample<0>
    texld r1, t2, s1  // PrimaryShadowSample<0>
    mov_sat r2.xy, t1
    add r2.xy, r2, -t1  // ShadowTemp<0,1>
    add r0.y, r2.y, r2.x  // Frustrum<0>
    mul r0.y, r0.y, r0.y
    cmp r0.y, -r0.y, r0.x, c0.y  // PrimaryShadowSample<0>
    mov_sat r2.xy, t2
    add r2.xy, r2, -t2  // ShadowTemp<0,1>
    add r0.z, r2.y, r2.x  // Frustrum<0>
    mul r0.z, r0.z, r0.z
    mov r1.y, r1.x
    mov r2.xyz, t0
    mov r2.w, c0.x
    dp4 r1.x, r2, c16  // FrustrumDist<0>
    dp4 r0.x, r2, c17  // FrustrumDist<0>
    cmp r0.xy, -r0.z, r1, r0  // FrustrumDist<0>, PrimaryShadowSample<0>
    add r0.x, -r0.x, r0.y
    cmp r0.x, r0.x, c0.z, c0.x  // PrimaryShadowSample<0>
    add r1.x, t0.x, -c31.x  // Position<0>
    mul r0.xy, r0.x, r1.x  // Output<0,0>
    mov oC0, r0
";

    #[test]
    fn the_ground_shadow_comparison_becomes_nine_averaged_taps() {
        let soft = match rewrite_ground(GROUND, 0.25) {
            Ok(soft) => soft,
            Err(e) => panic!("the ground sample has the expected shape: {e}"),
        };
        let lines: Vec<&str> = soft.lines().collect();
        let count = |needle: &str| lines.iter().filter(|l| l.contains(needle)).count();
        assert_eq!(lines.first(), Some(&"ps_2_x"), "{soft}");
        assert_eq!(count(", s0"), 10, "{soft}");
        assert_eq!(count(", s1"), 10, "{soft}");
        assert!(soft.contains("def c30, 0.250000000, -0.250000000, 0, 0.111111111"), "{soft}");
        assert!(soft.contains("cmp r4.x, -r8.x, r4.x, c0.y"), "{soft}");
        assert!(soft.contains("cmp r5.x, -r7.x, r5.x, r4.x"), "{soft}");
        assert!(soft.contains("add r5.x, r5.x, -r0.x"), "{soft}");
        assert!(soft.contains("cmp r5.x, r5.x, c0.z, c0.x"), "{soft}");
        assert!(soft.contains("mul r0.x, r6.x, c30.w"), "{soft}");
        let position = |line: &str| lines.iter().position(|l| *l == line);
        let ordered = [
            position("mov r8.x, r0.y"),
            position("cmp r0.y, -r0.y, r0.x, c0.y"),
            position("mov r7.x, r0.z"),
            position("cmp r0.xy, -r0.z, r1, r0"),
            position("add r3.xy, t1, c30.yyyy"),
            position("add r0.x, -r0.x, r0.y"),
        ];
        assert!(ordered.windows(2).all(|w| matches!(w, [Some(a), Some(b)] if a < b)), "{soft}");
    }

    /// The game's grass shader (ps_3_0, compiled at run time) as D3DXDisassembleShader prints it,
    /// cut to most of its constant table's register lines and its instructions.
    const GRASS: &str = "//   Name                Reg   Size
//   ------------------- ----- ----
//   gLightAmbient       c1       1
//   gInnerFrustrum      c16      1
//   gOuterFrustrum      c17      1
//   gGrassAlphaTexture  s0       1
//   gGrassTexture       s1       1
//   gInnerShadowTexture s4       1
//   gOuterShadowTexture s5       1
//   gFogSampler         s14      1
    ps_3_0
    def c0, 0, 1, 0, 0
    def c2, 0.619599998, 0.533299983, 0.411799997, 0
    def c4, 0.332899988, 0.240500003, 0.145300001, 0
    dcl_texcoord v0  // inUV0<0,1,2,3>
    dcl_texcoord1 v1  // inShadowUV<0,1,2,3>
    dcl_texcoord2 v2  // inUV2<0,1,2,3>
    dcl_texcoord3 v3  // inWorldPosition<0,1,2,3>
    dcl_texcoord4 v4  // inFogLookup<0,1,2,3>
    dcl_2d s0
    dcl_2d s1
    dcl_2d s4
    dcl_2d s5
    dcl_cube s14
    dp4 r0.x, v3, c16  // FrustrumDist<0>
    dp4 r0.y, v3, c17  // FrustrumDist<0>
    cmp r0.x, -v2_abs.y, r0.x, r0.y  // FrustrumDist<0>
    texld r1, v1, s4  // PrimaryShadowSample<0>
    texld r2, v1.wzzw, s5  // PrimaryShadowSample<0>
    cmp r0.y, -v2_abs.y, r1.x, r2.x  // PrimaryShadowSample<0>
    add r0.x, r0.x, -r0.y
    cmp r0.x, r0.x, c0.x, c0.y  // PrimaryShadowSample<0>
    mul r0.x, r0.x, v2.x
    mov r1.xyz, c3
    mad r0.xyz, r0.x, r1, c1
    texld r1, v0, s1
    mov r2.xyz, c2
    mad r2.xyz, r1, r2, c4
    lrp r3.xyz, v2.z, r2, r1
    add r1.xyz, r3, v2.w
    texld r2, v4, s14
    mul r0.w, r2.x, v4.w
    mul r2.xyz, r0.w, c3
    mad oC0.xyz, r1, r0, r2
    texld r0, v0.wzzw, s0
    mov oC0.w, r0.w
";

    #[test]
    fn the_grass_shadow_comparison_becomes_nine_averaged_taps() {
        let Some((kind, rewritten)) = rewrite_shader(GRASS, 0.25) else { panic!("the grass shader names both shadow maps") };
        assert_eq!(kind, "other shadowed pixel shader");
        let soft = match rewritten {
            Ok(soft) => soft,
            Err(e) => panic!("the grass shader has the expected shape: {e}"),
        };
        let lines: Vec<&str> = soft.lines().collect();
        let count = |needle: &str| lines.iter().filter(|l| l.contains(needle)).count();
        assert_eq!(lines.first(), Some(&"ps_3_0"), "{soft}");
        assert_eq!(count(", s4"), 10, "{soft}");
        assert_eq!(count(", s5"), 10, "{soft}");
        assert!(soft.contains("def c31, 0.250000000, -0.250000000, 0, 0.111111111"), "{soft}");
        assert!(soft.contains("mov r4.xy, v1.wzzw"), "{soft}");
        assert!(soft.contains("texld r6, v1, s4"), "{soft}");
        assert!(soft.contains("cmp r6.x, -v2_abs.y, r6.x, r5.x"), "{soft}");
        assert!(soft.contains("add r6.x, r0.x, -r6.x"), "{soft}");
        assert!(soft.contains("cmp r6.x, r6.x, c0.x, c0.y"), "{soft}");
        assert!(soft.contains("mul r0.x, r7.x, c31.w"), "{soft}");
        assert!(!soft.contains("cmp r0.x, r0.x, c0.x, c0.y"), "{soft}");
        let position = |line: &str| lines.iter().position(|l| *l == line);
        let ordered = [position("cmp r0.y, -v2_abs.y, r1.x, r2.x"), position("add r4.xy, v1.wzzw, c31.yyyy"), position("add r0.x, r0.x, -r0.y"), position("mul r0.x, r0.x, v2.x")];
        assert!(ordered.windows(2).all(|w| matches!(w, [Some(a), Some(b)] if a < b)), "{soft}");
    }

    #[test]
    fn a_ps_2_0_shader_is_counted_through_its_end_token() {
        let tokens = [0xFFFF_0200u32, 0x0002_FFFE, 0x1234_5678, 0x9ABC_DEF0, 0x0200_001F, 0x9000_0000, 0xA00F_0800, 0x0000_FFFF, 0x5555_5555];
        assert_eq!(unsafe { token_count(tokens.as_ptr()) }, Ok(8));
    }

    #[test]
    fn a_shader_model_1_shader_is_refused_unread() {
        let tokens = [0xFFFF_0101u32, 0x0000_0042, 0x800F_0000, 0x0000_FFFF];
        assert!(matches!(unsafe { token_count(tokens.as_ptr()) }, Err(e) if e.starts_with("version token 0xffff0101")));
    }

    #[test]
    fn a_walk_without_an_end_token_stops_at_the_end_of_readable_memory() {
        use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let page = unsafe { VirtualAlloc(None, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as *mut u32;
        assert!(!page.is_null(), "VirtualAlloc gave no page");
        let tokens = unsafe { core::slice::from_raw_parts_mut(page, 1024) };
        tokens.fill(0x0100_0001);
        tokens[1000] = 0xFFFF_0300;
        let walked = unsafe { token_count(page.add(1000)) };
        let freed = unsafe { VirtualFree(page.cast(), 0, MEM_RELEASE) };
        assert!(freed.is_ok(), "VirtualFree: {freed:?}");
        assert!(matches!(&walked, Err(e) if e.starts_with("no end token in the 24 readable tokens")), "{walked:?}");
    }

    #[test]
    fn a_shader_without_the_shadow_test_is_refused_with_the_reason() {
        let plain = "    ps_2_x\n    dcl_2d s0\n    texld r0, t0, s0\n    mov oC0, r0\n";
        assert_eq!(rewrite(plain, 0.25, "s14", "s15"), Err("no texld from s14".to_string()));
    }
}
