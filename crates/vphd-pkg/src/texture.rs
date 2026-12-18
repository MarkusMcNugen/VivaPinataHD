//! Texture chunks: an 80-byte VDAT header, and VGPU bytes in one of two layouts.
//!
//! Most VGPU data is the four bytes ".dds" followed by a complete DDS file (magic "DDS ",
//! 124-byte header, then the mip chain). The rest is Xbox 360 texture memory: the top level
//! comes first, elements sit in tiles of 32x32, DXT data is byte-swapped in 16-bit words,
//! and 32-bit texels are big-endian ARGB.
//!
//! VDAT header: u32 format at 0, u32 0x1c at 4, u16 width at 8, u16 height at 10, u8 mip
//! levels at 15, u8 slices at 17, u32 bytes per slice at 24. Most headers are little-endian;
//! a big-endian one shows as 0x1c in byte 7. VGPU stores the slices back to back, each a DDS
//! file or Xbox texture memory. Xbox formats: 1 DXT1, 2 DXT2/3, 3 DXT4/5, 4 ARGB8, all
//! tiled; and 6 ARGB8 in plain rows padded to 256 bytes.

use crate::bcn::Codec;

pub struct Texture {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    pub slices: u32,
    pub data_size: u32,
}

/// A decoded top mip level as RGBA8 with straight alpha.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub kind: String,
    pub rgba: Vec<u8>,
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The texture header in a chunk's VDAT bytes, in the byte order of the 0x1c at byte 4.
pub fn header(vdat: &[u8]) -> Result<Texture, String> {
    let head = vdat.get(..28).ok_or_else(|| format!("texture header is {} bytes, expected at least 28", vdat.len()))?;
    let big = match head[4..8] {
        [0x1c, 0, 0, 0] => false,
        [0, 0, 0, 0x1c] => true,
        _ => return Err(format!("texture header holds {:02x?} at byte 4, expected 0x1c in either byte order", &head[4..8])),
    };
    let half = |at: usize| u32::from(if big { u16::from_be_bytes([head[at], head[at + 1]]) } else { u16::from_le_bytes([head[at], head[at + 1]]) });
    let word = |at: usize| {
        let b = [head[at], head[at + 1], head[at + 2], head[at + 3]];
        if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) }
    };
    Ok(Texture {
        format: word(0),
        width: half(8),
        height: half(10),
        levels: u32::from(head[15]),
        slices: u32::from(head[17]),
        data_size: word(24),
    })
}

/// The DDS file inside a texture chunk's VGPU bytes, when they hold one.
pub fn dds_file(vgpu: &[u8]) -> Option<&[u8]> {
    vgpu.starts_with(b".ddsDDS ").then(|| &vgpu[4..])
}

/// RGBA8 bytes from 0xAARRGGBB texels, divided out of premultiplied alpha when asked.
fn to_rgba(bgra: &[u32], premultiplied: bool) -> Vec<u8> {
    bgra.iter()
        .flat_map(|&p| {
            let [b, g, r, a] = p.to_le_bytes();
            if premultiplied && a > 0 {
                let straight = |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
                [straight(r), straight(g), straight(b), a]
            } else {
                [r, g, b, a]
            }
        })
        .collect()
}

/// Decodes the top mip level of a DDS file.
pub fn decode_dds(dds: &[u8]) -> Result<Image, String> {
    if dds.len() < 128 {
        return Err(format!("a DDS file needs a 128-byte header, this one is {} bytes", dds.len()));
    }
    let (height, width) = (u32_at(dds, 12), u32_at(dds, 16));
    let (fourcc, bits) = (&dds[84..88], u32_at(dds, 88));
    let data = &dds[128..];
    let (kind, codec, premultiplied) = match fourcc {
        b"DXT1" => ("DXT1", Some(Codec::Bc1), false),
        b"DXT2" => ("DXT2", Some(Codec::Bc2), true),
        b"DXT3" => ("DXT3", Some(Codec::Bc2), false),
        b"DXT4" => ("DXT4", Some(Codec::Bc3), true),
        b"DXT5" => ("DXT5", Some(Codec::Bc3), false),
        b"ATI2" => ("ATI2", Some(Codec::Bc5), false),
        [0, 0, 0, 0] if bits == 32 => ("BGRA8", None, false),
        [0, 0, 0, 0] if bits == 24 => ("BGR8", None, false),
        other => return Err(format!("DDS pixel format {:?} ({bits} bits) is not decoded yet", String::from_utf8_lossy(other))),
    };
    let bgra = match codec {
        Some(c) => c.decode(data, width, height)?,
        None => {
            let size = (bits / 8) as usize;
            let n = width as usize * height as usize * size;
            let texels = data.get(..n).ok_or_else(|| format!("{width}x{height} needs {n} bytes, the file has {}", data.len()))?;
            match size {
                4 => texels.as_chunks::<4>().0.iter().map(|&c| u32::from_le_bytes(c)).collect(),
                _ => texels.as_chunks::<3>().0.iter().map(|&[b, g, r]| u32::from_le_bytes([b, g, r, 255])).collect(),
            }
        }
    };
    Ok(Image { width, height, kind: kind.into(), rgba: to_rgba(&bgra, premultiplied) })
}

/// Where tiled element `i` of an Xbox 360 surface `width` elements wide sits, as (x, y).
/// `size` is the element's byte count: a texel's, or a DXT block's.
fn tiled_xy(i: u32, width: u32, size: u32) -> (u32, u32) {
    let aligned = (width + 31) & !31;
    let log_bpp = (size >> 2) + ((size >> 1) >> (size >> 2));
    let offset_b = i << log_bpp;
    let offset_t = ((offset_b & !4095) >> 3) + ((offset_b & 1792) >> 2) + (offset_b & 63);
    let offset_m = offset_t >> (7 + log_bpp);
    let macro_x = (offset_m % (aligned >> 5)) << 2;
    let tile_x = (((offset_t >> (5 + log_bpp)) & 2) + (offset_b >> 6)) & 3;
    let micro_x = ((((offset_t >> 1) & !15) + (offset_t & 15)) & ((size << 3) - 1)) >> log_bpp;
    let macro_y = (offset_m / (aligned >> 5)) << 2;
    let tile_y = ((offset_t >> (6 + log_bpp)) & 1) + ((offset_b & 2048) >> 10);
    let micro_y = (((offset_t & (((size << 6) - 1) & !31)) + ((offset_t & 15) << 1)) >> (3 + log_bpp)) & !1;
    (((macro_x + tile_x) << 3) + micro_x, ((macro_y + tile_y) << 3) + micro_y + ((offset_t & 16) >> 4))
}

/// Where the top level of an Xbox 360 texture with a mip chain sits in its first tile, in
/// texels. A level 16 texels or fewer on a side shares the tile with the smaller levels,
/// 16 texels down the long side. A texture with one level starts at the tile's corner.
fn packed_offset(w: u32, h: u32) -> (u32, u32) {
    let (lw, lh) = (w.next_power_of_two().ilog2(), h.next_power_of_two().ilog2());
    match (lw.min(lh) > 4, lw > lh) {
        (true, _) => (0, 0),
        (false, true) => (0, 16),
        (false, false) => (16, 0),
    }
}

/// Rows of `w` x `h` elements of `size` bytes, read from Xbox 360 tiled memory where the
/// image starts `at` elements into the surface.
fn untile(data: &[u8], w: u32, h: u32, size: usize, at: (u32, u32)) -> Result<Vec<u8>, String> {
    let (pitch, rows) = ((at.0 + w).next_multiple_of(32), (at.1 + h).next_multiple_of(32));
    let mut out = vec![0u8; w as usize * h as usize * size];
    for i in 0..pitch * rows {
        let (sx, sy) = tiled_xy(i, pitch, size as u32);
        let (x, y) = (sx.wrapping_sub(at.0), sy.wrapping_sub(at.1));
        if x < w && y < h {
            let from = i as usize * size;
            let element = data
                .get(from..from + size)
                .ok_or_else(|| format!("tiled element {i} at byte {from} is past the {} bytes of data", data.len()))?;
            let to = (y as usize * w as usize + x as usize) * size;
            out[to..to + size].copy_from_slice(element);
        }
    }
    Ok(out)
}

/// Decodes the top mip level of Xbox 360 texture memory, laid out as the VDAT format says.
pub fn decode_xbox(t: &Texture, data: &[u8]) -> Result<Image, String> {
    enum Layout {
        Blocks(Codec),
        Argb,
        LinearArgb,
    }
    let argb = |texels: &[u8]| -> Vec<u32> { texels.as_chunks::<4>().0.iter().map(|&c| u32::from_be_bytes(c)).collect() };
    let (width, height) = (t.width, t.height);
    let (kind, layout) = match t.format {
        1 => ("xbox_DXT1", Layout::Blocks(Codec::Bc1)),
        2 => ("xbox_DXT3", Layout::Blocks(Codec::Bc2)),
        3 => ("xbox_DXT5", Layout::Blocks(Codec::Bc3)),
        4 => ("xbox_ARGB", Layout::Argb),
        6 => ("xbox_ARGBlinear", Layout::LinearArgb),
        other => return Err(format!("Xbox texture format {other} is not decoded yet")),
    };
    let (ox, oy) = if t.levels > 1 { packed_offset(width, height) } else { (0, 0) };
    let bgra = match layout {
        Layout::Blocks(c) => {
            let mut blocks = untile(data, width.div_ceil(4), height.div_ceil(4), c.block_size(), (ox / 4, oy / 4))?;
            for word in blocks.as_chunks_mut::<2>().0 {
                word.swap(0, 1);
            }
            c.decode(&blocks, width, height)?
        }
        Layout::Argb => argb(&untile(data, width, height, 4, (ox, oy))?),
        Layout::LinearArgb => {
            let (row, pitch) = (width as usize * 4, (width as usize * 4).next_multiple_of(256));
            let mut texels = Vec::with_capacity(row * height as usize);
            for y in 0..height as usize {
                let line = data
                    .get(y * pitch..y * pitch + row)
                    .ok_or_else(|| format!("row {y} at byte {} is past the {} bytes of data", y * pitch, data.len()))?;
                texels.extend_from_slice(line);
            }
            argb(&texels)
        }
    };
    Ok(Image { width, height, kind: kind.into(), rgba: to_rgba(&bgra, false) })
}
