//! Viva Pinata `.pkg` packages (PC, little-endian).
//!
//! A package is a table of CAFF containers. A CAFF's 120-byte header gives the VREF offset
//! (20), chunk count (28), table entry count (32), section count (byte 0x49), string table
//! size (0x4c), VREF size and packed size (80, 96) and VLUT packed size (116). Its zlib
//! streams follow in order: VREF, VLUT, then one per section.
//!
//! VREF opens with a 33-byte descriptor per section: string-table offset of its name (0),
//! alignment exponent (4), size (9) and packed size (29). The string table follows
//! (".data", ".gpu"), then the name block's size, one name offset per chunk, the names, a
//! zero u32, and 14-byte entries: chunk id, offset, size, 1-based section number, and
//! alignment exponent. A chunk's ".data" entry precedes its ".gpu" entry.

use flate2::read::ZlibDecoder;
use std::io::Read;

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("read past the end at {at:#x} (length {:#x})", b.len()))
}

fn inflate(data: &[u8], expected: usize, what: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(expected);
    ZlibDecoder::new(data).read_to_end(&mut out).map_err(|e| format!("inflating {what} failed: {e}"))?;
    if out.len() != expected {
        return Err(format!("{what} inflated to {} bytes, header says {expected}", out.len()));
    }
    Ok(out)
}

/// The NUL-terminated string at `at` in `table`.
fn c_string(table: &[u8], at: usize) -> Result<String, String> {
    let tail = table.get(at..).ok_or_else(|| format!("string at {at} is past the {}-byte table", table.len()))?;
    let end = tail.iter().position(|&b| b == 0).ok_or_else(|| format!("string at {at} has no terminator"))?;
    Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
}

/// One chunk: its name, id, and where its bytes sit in the VDAT and VGPU streams.
pub struct Chunk {
    pub name: String,
    pub id: u32,
    pub vdat: (usize, usize),
    pub vgpu: Option<(usize, usize)>,
}

/// One CAFF container with its inflated streams and chunk table.
pub struct Caff {
    pub offset: usize,
    pub version: String,
    pub chunk_count: u32,
    pub vdat: Vec<u8>,
    pub vgpu: Vec<u8>,
    pub chunks: Vec<Chunk>,
}

/// Every CAFF in a package file's bytes. A `.bnl` language bundle is one bare CAFF.
pub fn read_pkg(file: &[u8]) -> Result<Vec<Caff>, String> {
    if file.starts_with(b"CAFF") {
        return Ok(vec![read_caff(file, 0).map_err(|e| format!("CAFF at 0: {e}"))?]);
    }
    let version = u32_at(file, 0)?;
    if version > 3 {
        return Err(format!("package version {version}: big-endian (console) packages are not handled"));
    }
    let count = u32_at(file, 4)? as usize;
    (0..count)
        .map(|i| {
            let at = u32_at(file, 8 + 12 * i + 4)? as usize;
            read_caff(file, at).map_err(|e| format!("CAFF {i} at {at:#x}: {e}"))
        })
        .collect()
}

fn read_caff(file: &[u8], at: usize) -> Result<Caff, String> {
    let head = file.get(at..at + 120).ok_or("header runs past the file")?;
    if &head[..4] != b"CAFF" {
        return Err("no CAFF magic".into());
    }
    let version = String::from_utf8_lossy(&head[4..17]).trim_end_matches('\0').to_string();
    let vref_offset = u32_at(head, 20)? as usize;
    let chunk_count = u32_at(head, 28)?;
    let entry_count = u32_at(head, 32)? as usize;
    let sections = usize::from(head[0x49]);
    let strings = u32_at(head, 0x4c)? as usize;
    let vref_size = u32_at(head, 80)? as usize;
    let vref_packed = u32_at(head, 96)? as usize;
    let vlut_packed = u32_at(head, 116)? as usize;
    let stream = |offset: usize, len: usize, what: &str| -> Result<&[u8], String> {
        file.get(at + offset..at + offset + len).ok_or_else(|| format!("{what} stream runs past the file"))
    };
    let vref = inflate(stream(vref_offset, vref_packed, "VREF")?, vref_size, "VREF")?;
    let table = vref.get(33 * sections..33 * sections + strings).ok_or("VREF string table runs past VREF")?;
    let mut names = Vec::with_capacity(sections);
    let mut streams = Vec::with_capacity(sections);
    let mut offset = vref_offset + vref_packed + vlut_packed;
    for k in 0..sections {
        let name = c_string(table, u32_at(&vref, 33 * k)? as usize)?;
        let (size, packed) = (u32_at(&vref, 33 * k + 9)? as usize, u32_at(&vref, 33 * k + 29)? as usize);
        let data = match (size, packed) {
            (0, _) => Vec::new(),
            (_, 0) => return Err(format!("section {name} holds {size} bytes and no packed stream")),
            _ => inflate(stream(offset, packed, &name)?, size, &name)?,
        };
        offset += packed;
        names.push(name);
        streams.push(data);
    }
    let data_section = names.iter().position(|n| n == ".data").ok_or("no .data section")?;
    let gpu_section = names.iter().position(|n| n == ".gpu");
    let chunks = read_chunk_table(&vref, 33 * sections + strings, chunk_count as usize, entry_count, data_section, gpu_section)?;
    let vgpu = match gpu_section {
        Some(g) => std::mem::take(&mut streams[g]),
        None => Vec::new(),
    };
    let vdat = std::mem::take(&mut streams[data_section]);
    Ok(Caff { offset: at, version, chunk_count, vdat, vgpu, chunks })
}

/// The chunk names and table in an inflated VREF stream, whose name block starts at
/// `names_at`. Sections are numbered from 0 here; entries number them from 1.
fn read_chunk_table(
    vref: &[u8],
    names_at: usize,
    count: usize,
    entries: usize,
    data_section: usize,
    gpu_section: Option<usize>,
) -> Result<Vec<Chunk>, String> {
    let block = u32_at(vref, names_at)? as usize;
    let names = names_at + 4 + count * 4;
    let name = |i: usize| -> Result<String, String> {
        let start = u32_at(vref, names_at + 4 + 4 * i)? as usize;
        let end = if i + 1 < count { u32_at(vref, names_at + 4 + 4 * (i + 1))? as usize } else { block };
        let raw = vref.get(names + start..names + end).ok_or_else(|| format!("chunk name {i} runs past VREF"))?;
        Ok(String::from_utf8_lossy(raw).trim_end_matches('\0').to_string())
    };
    let table = names + block + 4;
    let mut chunks: Vec<Chunk> = Vec::with_capacity(count);
    for e in 0..entries {
        let at = table + 14 * e;
        let raw = vref.get(at..at + 14).ok_or_else(|| format!("chunk table ends after {e} of {entries} entries"))?;
        let (id, offset, size) = (u32_at(raw, 0)?, u32_at(raw, 4)? as usize, u32_at(raw, 8)? as usize);
        let section = usize::from(raw[12]).checked_sub(1).ok_or_else(|| format!("entry {e} names section 0"))?;
        if section == data_section {
            let i = chunks.len();
            if i == count {
                return Err(format!("entry {e} starts chunk {} of {count}", i + 1));
            }
            chunks.push(Chunk { name: name(i)?, id, vdat: (offset, size), vgpu: None });
        } else if Some(section) == gpu_section {
            match chunks.last_mut() {
                Some(last) if last.id == id && last.vgpu.is_none() => last.vgpu = Some((offset, size)),
                Some(_) | None => return Err(format!("entry {e} holds GPU data for chunk {id} with no data entry before it")),
            }
        } else {
            return Err(format!("entry {e} names section {}", section + 1));
        }
    }
    if chunks.len() != count {
        return Err(format!("the table holds {} of {count} chunks", chunks.len()));
    }
    Ok(chunks)
}
