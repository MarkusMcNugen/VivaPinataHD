//! The HD texture pack. `export` writes every distinct texture once, as a PNG named by the key
//! the d3d9.dll swap looks it up by, with a manifest; `pack` turns upscaled PNGs back into DDS
//! files in each texture's original format with a mip chain.
//!
//! A DDS texture's key is XXH3-64 of the bytes the game hands D3DX: the slice after its
//! four-byte ".dds" tag. An Xbox-layout slice's key is XXH3-64 of all its bytes.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::pkg;

/// How a texture uses its alpha channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alpha {
    Opaque,
    Cutout,
    Blend,
}

impl Alpha {
    fn of(rgba: &[u8]) -> Alpha {
        let (mut opaque, mut cutout) = (true, true);
        for &a in rgba.iter().skip(3).step_by(4) {
            opaque &= a == 255;
            cutout &= a == 0 || a == 255;
        }
        match (opaque, cutout) {
            (true, _) => Alpha::Opaque,
            (false, true) => Alpha::Cutout,
            (false, false) => Alpha::Blend,
        }
    }

    fn parse(text: &str) -> Result<Alpha, String> {
        match text {
            "Opaque" => Ok(Alpha::Opaque),
            "Cutout" => Ok(Alpha::Cutout),
            "Blend" => Ok(Alpha::Blend),
            other => Err(format!("alpha {other:?} is not Opaque, Cutout or Blend")),
        }
    }
}

/// The mip count in a DDS file's header, 1 when it names none.
fn dds_levels(dds: &[u8]) -> u32 {
    let field = |at: usize| dds.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if field(8) & 0x2_0000 != 0 { field(28).max(1) } else { 1 }
}

/// Writes each distinct texture slice in the packages as `<key>.png` in `out` when `images` is
/// set, and `manifest.tsv`: key, kind, width, height, mip levels, alpha use, chunk name,
/// package.
pub fn export(packages: &[PathBuf], out: &Path, images: bool) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let mut seen = HashSet::new();
    let mut manifest = String::from("key\tkind\twidth\theight\tlevels\talpha\tname\tpackage\n");
    let (mut written, mut failed) = (0usize, 0usize);
    for file in packages {
        let package = file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned());
        let caffs = match std::fs::read(file).map_err(|e| e.to_string()).and_then(|bytes| pkg::read_pkg(&bytes)) {
            Ok(caffs) => caffs,
            Err(e) => {
                failed += 1;
                println!("UNREAD {package}: {e}");
                continue;
            }
        };
        for c in &caffs {
            for ch in c.chunks.iter().filter(|ch| crate::is_texture(&ch.name)) {
                let slices = match crate::decode_chunk(c, ch) {
                    Ok(slices) => slices,
                    Err(e) => {
                        failed += 1;
                        println!("FAILED {package} {}: {e}", ch.name);
                        continue;
                    }
                };
                for (k, slice) in slices.iter().enumerate() {
                    let slice = match slice {
                        Ok(slice) => slice,
                        Err(e) => {
                            failed += 1;
                            println!("FAILED {package} {} slice {k}: {e}", ch.name);
                            continue;
                        }
                    };
                    let key = xxhash_rust::xxh3::xxh3_64(slice.dds.unwrap_or(slice.bytes));
                    if !seen.insert(key) {
                        continue;
                    }
                    let img = &slice.img;
                    let levels = slice.dds.map_or(slice.levels.max(1), dds_levels);
                    if images {
                        let png = out.join(format!("{key:016x}.png"));
                        image::save_buffer(&png, &img.rgba, img.width, img.height, image::ExtendedColorType::Rgba8)
                            .map_err(|e| format!("writing {} failed: {e}", png.display()))?;
                    }
                    writeln!(
                        manifest,
                        "{key:016x}\t{}\t{}\t{}\t{levels}\t{:?}\t{}\t{package}",
                        img.kind,
                        img.width,
                        img.height,
                        Alpha::of(&img.rgba),
                        ch.name
                    )
                    .map_err(|e| e.to_string())?;
                    written += 1;
                }
            }
        }
    }
    let list = out.join("manifest.tsv");
    std::fs::write(&list, manifest).map_err(|e| format!("writing {} failed: {e}", list.display()))?;
    println!("{written} distinct textures written to {}; {failed} failures", out.display());
    Ok(())
}

/// Format, width and height of each Xbox-layout texture the dump logged, by key, read from log
/// lines `texture <key>: <n> bytes, Xbox format <f> <w>x<h> slice <k> of <n>`.
fn xbox_shapes(log: &str) -> HashMap<String, (u32, u32, u32)> {
    let mut shapes = HashMap::new();
    for line in log.lines() {
        let Some((_, rest)) = line.split_once("] texture ") else { continue };
        let Some((key, desc)) = rest.split_once(": ") else { continue };
        let Some((_, shape)) = desc.split_once("Xbox format ") else { continue };
        let mut words = shape.split_whitespace();
        let (Some(format), Some(size)) = (words.next(), words.next()) else { continue };
        let Some((w, h)) = size.split_once('x') else { continue };
        let number = |text: &str| match text.parse::<u32>() {
            Ok(n) => Some(n),
            Err(e) => {
                println!("log line {line:?}: {text:?} is not a number ({e})");
                None
            }
        };
        if let (Some(f), Some(w), Some(h)) = (number(format), number(w), number(h)) {
            shapes.insert(key.to_owned(), (f, w, h));
        }
    }
    shapes
}

/// Writes each texture the d3d9.dll texture dump left in `dump` as `<key>.png` in `out`, with
/// manifest.tsv rows as `export` writes them, unless `have` already holds `<key>.dds`. DDS files
/// decode on their own; Xbox-layout `.x360` captures take their format and size from the dump's
/// log, `log`. Cube maps are left out: an HD file for one must be a cube map too.
pub fn ingest(dump: &Path, have: &Path, out: &Path, log: &Path) -> Result<(), String> {
    let shapes = xbox_shapes(&std::fs::read_to_string(log).map_err(|e| format!("reading {} failed: {e}", log.display()))?);
    std::fs::create_dir_all(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let mut manifest = String::from("key\tkind\twidth\theight\tlevels\talpha\tname\tpackage\n");
    let (mut written, mut had, mut cubes, mut failed) = (0usize, 0usize, 0usize, 0usize);
    for entry in std::fs::read_dir(dump).map_err(|e| format!("cannot list {}: {e}", dump.display()))? {
        let path = entry.map_err(|e| format!("cannot list {}: {e}", dump.display()))?.path();
        let ext = path.extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase);
        let (Some(ext), Some(key)) = (ext, path.file_stem().and_then(|s| s.to_str()).map(str::to_owned)) else { continue };
        if ext != "dds" && ext != "x360" {
            continue;
        }
        if have.join(format!("{key}.dds")).exists() {
            had += 1;
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("reading {} failed: {e}", path.display()))?;
        let decoded = if ext == "dds" {
            if bytes.get(112..116).is_some_and(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & 0x200 != 0) {
                cubes += 1;
                continue;
            }
            crate::texture::decode_dds(&bytes).map(|img| (img, dds_levels(&bytes)))
        } else {
            match shapes.get(&key) {
                Some(&(format, width, height)) => {
                    let t = crate::texture::Texture { format, width, height, levels: 1, slices: 1, data_size: bytes.len() as u32 };
                    crate::texture::decode_xbox(&t, &bytes).map(|img| (img, 1))
                }
                None => Err(format!("the log gives no format for {key}.x360")),
            }
        };
        match decoded {
            Ok((img, levels)) => {
                let png = out.join(format!("{key}.png"));
                image::save_buffer(&png, &img.rgba, img.width, img.height, image::ExtendedColorType::Rgba8)
                    .map_err(|e| format!("writing {} failed: {e}", png.display()))?;
                writeln!(manifest, "{key}\t{}\t{}\t{}\t{levels}\t{:?}\tdump\tdump", img.kind, img.width, img.height, Alpha::of(&img.rgba))
                    .map_err(|e| e.to_string())?;
                written += 1;
            }
            Err(e) => {
                failed += 1;
                println!("FAILED {key}: {e}");
            }
        }
    }
    let list = out.join("manifest.tsv");
    std::fs::write(&list, manifest).map_err(|e| format!("writing {} failed: {e}", list.display()))?;
    println!("{written} textures written to {}; {had} already have HD files; {cubes} cube maps left out; {failed} failed", out.display());
    Ok(())
}

/// The format an HD texture is written in, chosen from the original texture's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    Dxt1,
    Dxt2,
    Dxt3,
    Dxt4,
    Dxt5,
    Bgra8,
}

impl Output {
    fn for_kind(kind: &str) -> Result<Output, String> {
        match kind.trim_start_matches("xbox_") {
            "DXT1" => Ok(Output::Dxt1),
            "DXT2" => Ok(Output::Dxt2),
            "DXT3" => Ok(Output::Dxt3),
            "DXT4" => Ok(Output::Dxt4),
            "DXT5" => Ok(Output::Dxt5),
            "BGRA8" | "BGR8" | "ARGB" | "ARGBlinear" => Ok(Output::Bgra8),
            other => Err(format!("no HD output format for {other}")),
        }
    }

    fn codec(self) -> Option<texpresso::Format> {
        match self {
            Output::Dxt1 => Some(texpresso::Format::Bc1),
            Output::Dxt2 | Output::Dxt3 => Some(texpresso::Format::Bc2),
            Output::Dxt4 | Output::Dxt5 => Some(texpresso::Format::Bc3),
            Output::Bgra8 => None,
        }
    }

    fn fourcc(self) -> Option<&'static [u8; 4]> {
        match self {
            Output::Dxt1 => Some(b"DXT1"),
            Output::Dxt2 => Some(b"DXT2"),
            Output::Dxt3 => Some(b"DXT3"),
            Output::Dxt4 => Some(b"DXT4"),
            Output::Dxt5 => Some(b"DXT5"),
            Output::Bgra8 => None,
        }
    }

    fn premultiplied(self) -> bool {
        matches!(self, Output::Dxt2 | Output::Dxt4)
    }
}

fn to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(l: f32) -> u8 {
    let c = if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    (c * 255.0).round().clamp(0.0, 255.0) as u8
}

/// One mip level: size and RGBA8 texels with straight alpha.
struct Level {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Fraction of texels whose alpha, scaled by `scale`, passes a 50% alpha test.
fn coverage(alpha: &[f32], scale: f32) -> f32 {
    alpha.iter().filter(|&&a| a * scale >= 0.5).count() as f32 / alpha.len().max(1) as f32
}

/// `levels` mip levels from `top`: each a 2x2 average of the one above, weighted by alpha and
/// taken in linear light. A cutout texture's alpha is rescaled in each level so as many texels
/// pass the alpha test as in the top level.
fn mip_chain(top: Level, levels: u32, alpha: Alpha) -> Vec<Level> {
    let (mut w, mut h) = (top.width as usize, top.height as usize);
    let mut lin: Vec<[f32; 4]> = top
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let a = f32::from(p[3]) / 255.0;
            [to_linear(p[0]) * a, to_linear(p[1]) * a, to_linear(p[2]) * a, a]
        })
        .collect();
    let target = coverage(&lin.iter().map(|p| p[3]).collect::<Vec<_>>(), 1.0);
    let mut chain = vec![top];
    while chain.len() < levels as usize && (w > 1 || h > 1) {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![[0f32; 4]; nw * nh];
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0f32; 4];
                let (xs, ys) = (if w > 1 { [2 * x, 2 * x + 1] } else { [x, x] }, if h > 1 { [2 * y, 2 * y + 1] } else { [y, y] });
                for sy in ys {
                    for sx in xs {
                        let p = lin[sy * w + sx];
                        for (s, v) in sum.iter_mut().zip(p) {
                            *s += v;
                        }
                    }
                }
                next[y * nw + x] = sum.map(|v| v / 4.0);
            }
        }
        let scale = if alpha == Alpha::Cutout {
            let a: Vec<f32> = next.iter().map(|p| p[3]).collect();
            let (mut lo, mut hi) = (0.0f32, 8.0f32);
            for _ in 0..24 {
                let mid = (lo + hi) / 2.0;
                if coverage(&a, mid) < target { lo = mid } else { hi = mid }
            }
            if (coverage(&a, lo) - target).abs() < (coverage(&a, hi) - target).abs() { lo } else { hi }
        } else {
            1.0
        };
        let rgba = next
            .iter()
            .flat_map(|p| {
                let a = p[3];
                let straight = |c: f32| if a > 0.0 { to_srgb(c / a) } else { 0 };
                [straight(p[0]), straight(p[1]), straight(p[2]), ((a * scale).min(1.0) * 255.0).round() as u8]
            })
            .collect();
        chain.push(Level { width: nw as u32, height: nh as u32, rgba });
        (lin, w, h) = (next, nw, nh);
    }
    chain
}

/// A DDS file: magic, 124-byte header, then `body` holding every level.
fn dds(width: u32, height: u32, levels: u32, format: Output, top_size: u32, body: &[u8]) -> Vec<u8> {
    let mut head = [0u32; 31];
    let compressed = format.codec().is_some();
    head[0] = 124;
    head[1] = 0x1 | 0x2 | 0x4 | 0x1000 | if levels > 1 { 0x2_0000 } else { 0 } | if compressed { 0x8_0000 } else { 0x8 };
    head[2] = height;
    head[3] = width;
    head[4] = if compressed { top_size } else { width * 4 };
    head[6] = levels;
    head[18] = 32;
    match format.fourcc() {
        Some(code) => {
            head[19] = 0x4;
            head[20] = u32::from_le_bytes(*code);
        }
        None => {
            head[19] = 0x41;
            head[21] = 32;
            head[22] = 0x00FF_0000;
            head[23] = 0x0000_FF00;
            head[24] = 0x0000_00FF;
            head[25] = 0xFF00_0000;
        }
    }
    head[26] = 0x1000 | if levels > 1 { 0x8 | 0x40_0000 } else { 0 };
    let mut file = Vec::with_capacity(128 + body.len());
    file.extend_from_slice(b"DDS ");
    for v in head {
        file.extend_from_slice(&v.to_le_bytes());
    }
    file.extend_from_slice(body);
    file
}

/// One manifest row to pack.
struct Job {
    key: String,
    kind: String,
    /// The original texture's width and mip levels.
    width: u32,
    levels: u32,
    alpha: Alpha,
}

/// Encodes `<hd>/<key>.png` as `<out>/<key>.dds` in the original texture's format. An
/// Xbox-layout texture gets as many levels as end at the original's smallest size (the game
/// creates those with the chunk's own count, and caps some, such as grass shells at 64x64); a
/// DDS texture gets a full chain when the original had mips.
fn pack_one(job: &Job, hd: &Path, out: &Path) -> Result<(), String> {
    let png = hd.join(format!("{}.png", job.key));
    let img = image::open(&png).map_err(|e| format!("reading {} failed: {e}", png.display()))?.to_rgba8();
    let (width, height) = img.dimensions();
    let format = Output::for_kind(&job.kind)?;
    let levels = hd_levels(&job.kind, job.width, job.levels, width, height);
    let file = out.join(format!("{}.dds", job.key));
    let bytes = encode(Level { width, height, rgba: img.into_raw() }, format, levels, job.alpha);
    std::fs::write(&file, bytes).map_err(|e| format!("writing {} failed: {e}", file.display()))
}

/// Mip levels for an HD texture `width` by `height` replacing one of `kind`, `original_width`
/// wide with `original_levels`: an Xbox-layout texture ends at the original's smallest size, a
/// DDS texture gets a full chain when the original had mips.
fn hd_levels(kind: &str, original_width: u32, original_levels: u32, width: u32, height: u32) -> u32 {
    let full = width.max(height).ilog2() + 1;
    if kind.starts_with("xbox_") {
        let scale = (width / original_width.max(1)).max(1);
        (original_levels.max(1) + scale.ilog2()).min(full)
    } else if original_levels > 1 {
        full
    } else {
        1
    }
}

/// A DDS file holding `top` and the levels below it, `levels` in all, in `format`.
fn encode(top: Level, format: Output, levels: u32, alpha: Alpha) -> Vec<u8> {
    let (width, height) = (top.width, top.height);
    let chain = mip_chain(top, levels, alpha);
    let params = texpresso::Params {
        algorithm: texpresso::Algorithm::IterativeClusterFit,
        weigh_colour_by_alpha: alpha == Alpha::Blend,
        ..Default::default()
    };
    let mut body = Vec::new();
    let mut top_size = 0;
    for (n, level) in chain.iter().enumerate() {
        let mut px = level.rgba.clone();
        if format.premultiplied() {
            for p in px.as_chunks_mut::<4>().0 {
                let a = u32::from(p[3]);
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * a + 127) / 255) as u8;
                }
            }
        }
        let start = body.len();
        match format.codec() {
            Some(codec) => {
                let (w, h) = (level.width as usize, level.height as usize);
                let mut blocks = vec![0u8; codec.compressed_size(w, h)];
                codec.compress(&px, w, h, params, &mut blocks);
                body.extend_from_slice(&blocks);
            }
            None => body.extend(px.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]])),
        }
        if n == 0 {
            top_size = (body.len() - start) as u32;
        }
    }
    dds(width, height, chain.len() as u32, format, top_size, &body)
}

/// Packs every manifest row whose `<key>.png` is in `hd` into `<out>/<key>.dds`, using every
/// core; rows without an HD image are counted and left alone.
pub fn pack(manifest: &Path, hd: &Path, out: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(manifest).map_err(|e| format!("reading {} failed: {e}", manifest.display()))?;
    let mut jobs = Vec::new();
    let mut without = 0usize;
    for (n, line) in text.lines().enumerate().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        let [key, kind, width, _, levels, alpha, ..] = cols.as_slice() else {
            return Err(format!("manifest line {} has {} columns", n + 1, cols.len()));
        };
        if !hd.join(format!("{key}.png")).exists() {
            without += 1;
            continue;
        }
        let levels = levels.parse().map_err(|e| format!("manifest line {}: levels {levels:?}: {e}", n + 1))?;
        let width = width.parse().map_err(|e| format!("manifest line {}: width {width:?}: {e}", n + 1))?;
        jobs.push(Job { key: key.to_string(), kind: kind.to_string(), width, levels, alpha: Alpha::parse(alpha)? });
    }
    std::fs::create_dir_all(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let (next, failed) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else { break };
                    match pack_one(job, hd, out) {
                        Ok(()) => println!("packed {}.dds ({})", job.key, job.kind),
                        Err(e) => {
                            failed.fetch_add(1, Ordering::Relaxed);
                            println!("FAILED {}: {e}", job.key);
                        }
                    }
                }
            });
        }
    });
    println!(
        "{} packed, {} failed, {without} manifest rows without an HD image, {threads} threads",
        jobs.len() - failed.load(Ordering::Relaxed),
        failed.load(Ordering::Relaxed)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Alpha, Level, Output, coverage, dds_levels, encode, hd_levels, mip_chain};

    #[test]
    fn xbox_textures_end_at_the_originals_smallest_level() {
        assert_eq!(hd_levels("xbox_DXT1", 512, 4, 1024, 1024), 5, "grass shells: 1024 down to 64");
        assert_eq!(hd_levels("xbox_DXT3", 128, 1, 512, 512), 3, "an unmipped 4x icon keeps 512, 256 and 128");
        assert_eq!(hd_levels("xbox_ARGB", 256, 9, 512, 512), 10, "a full original chain stays full");
        assert_eq!(hd_levels("DXT1", 512, 4, 1024, 1024), 11, "DDS textures get a full chain");
        assert_eq!(hd_levels("DXT3", 128, 1, 256, 256), 1, "an unmipped DDS stays unmipped");
    }

    fn solid(width: u32, height: u32, texel: [u8; 4]) -> Level {
        Level { width, height, rgba: texel.repeat((width * height) as usize) }
    }

    /// About three texels in ten opaque, the rest transparent, from a fixed xorshift.
    fn noise(width: u32, height: u32) -> Level {
        let mut s = 0x2545_f491u32;
        let rgba = (0..width * height)
            .flat_map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                [255, 255, 255, if s % 10 < 3 { 255 } else { 0 }]
            })
            .collect();
        Level { width, height, rgba }
    }

    fn level_coverage(level: &Level) -> f32 {
        let a: Vec<f32> = level.rgba.as_chunks::<4>().0.iter().map(|p| f32::from(p[3]) / 255.0).collect();
        coverage(&a, 1.0)
    }

    #[test]
    fn dxt1_file_decodes_back_through_our_reader() -> Result<(), String> {
        let file = encode(solid(16, 8, [200, 100, 40, 255]), Output::Dxt1, 5, Alpha::Opaque);
        assert_eq!(dds_levels(&file), 5);
        let img = crate::texture::decode_dds(&file)?;
        assert_eq!((img.width, img.height, img.kind.as_str()), (16, 8, "DXT1"));
        for p in img.rgba.as_chunks::<4>().0 {
            assert!(p[0].abs_diff(200) <= 8 && p[1].abs_diff(100) <= 8 && p[2].abs_diff(40) <= 8 && p[3] == 255, "texel {p:?}");
        }
        Ok(())
    }

    #[test]
    fn bgra8_file_keeps_texels_exactly() -> Result<(), String> {
        let mut top = solid(4, 4, [10, 20, 30, 255]);
        top.rgba[4..8].copy_from_slice(&[250, 128, 3, 77]);
        let img = crate::texture::decode_dds(&encode(top, Output::Bgra8, 1, Alpha::Blend))?;
        assert_eq!(img.rgba[..8], [10, 20, 30, 255, 250, 128, 3, 77]);
        Ok(())
    }

    #[test]
    fn cutout_mips_keep_alpha_test_coverage() {
        let target = level_coverage(&noise(64, 64));
        let kept = mip_chain(noise(64, 64), 5, Alpha::Cutout);
        let plain = mip_chain(noise(64, 64), 5, Alpha::Blend);
        for (k, (with, without)) in kept.iter().zip(&plain).enumerate().skip(2) {
            let (c, p) = (level_coverage(with), level_coverage(without));
            assert!((c - target).abs() < 0.1, "level {k}: coverage {c}, top level {target}");
            assert!(p < target - 0.15, "level {k}: plain averaging should thin it ({p} vs {target})");
        }
    }
}
