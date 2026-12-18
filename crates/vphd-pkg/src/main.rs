//! vphd-pkg: inspects Viva Pinata `.pkg` packages.
//!
//!   vphd-pkg list <file.pkg> [max-textures] [names=<caff>]
//!     Prints each CAFF and, for texture chunks (names ending ",2.42"), their 80-byte VDAT
//!     header beside their VGPU size; names=<caff> lists every chunk of one CAFF instead.
//!   vphd-pkg extract <file.pkg> <out-dir> [name-part] [max]
//!     Decodes the top mip level of each texture whose name contains name-part to PNG, one
//!     image per slice, and writes the slice's DDS file, or its Xbox 360 texture memory as
//!     .x360, beside it.
//!   vphd-pkg check <file.pkg or folder>...
//!     Decodes every texture of every package named, or of every .pkg in a folder, writes
//!     nothing, and reports failures and totals.
//!   vphd-pkg find <text> <file.pkg or folder>...
//!     Lists every chunk whose name contains the text, with its package, CAFF and id.
//!   vphd-pkg export <out-dir> <file.pkg or folder>...
//!     Writes each distinct texture slice once as <key>.png, keyed as the d3d9.dll swap looks
//!     it up, with manifest.tsv describing each.
//!   vphd-pkg ingest <dump-dir> <hd-dds-dir> <out-dir> <vphd.log>
//!     Writes each texture the d3d9.dll dump captured, and the HD folder lacks, as <key>.png
//!     with manifest.tsv, ready for the upscaler and pack; the log gives Xbox-layout shapes.
//!   vphd-pkg pack <manifest.tsv> <hd-png-dir> <out-dir>
//!     Encodes each upscaled <key>.png as <key>.dds in its original format, with mips.
//!   list and extract say how many textures they left out.

use std::collections::{BTreeMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

mod bcn;
mod hd;
mod pkg;
mod texture;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

fn fail(text: String) -> ! {
    eprintln!("{text}");
    std::process::exit(1);
}

fn is_texture(name: &str) -> bool {
    name.ends_with(",2.42") || name.contains(",2.42(")
}

fn number(arg: Option<&String>, what: &str) -> usize {
    match arg.map(|s| s.parse::<usize>()) {
        None => usize::MAX,
        Some(Ok(n)) => n,
        Some(Err(e)) => fail(format!("{what} must be a number: {e}")),
    }
}

fn load(path: &str) -> Vec<pkg::Caff> {
    let file = std::fs::read(path).unwrap_or_else(|e| fail(format!("cannot read {path}: {e}")));
    pkg::read_pkg(&file).unwrap_or_else(|e| fail(format!("{path}: {e}")))
}

fn list(args: &[String]) {
    let caffs = load(&args[2]);
    let max = number(args.get(3), "max-textures");
    if let Some(n) = args.get(4).and_then(|s| s.strip_prefix("names=")) {
        let index: usize = n.parse().unwrap_or_else(|e| fail(format!("names= needs a CAFF number: {e}")));
        let c = caffs.get(index).unwrap_or_else(|| fail(format!("names={index}: the package has {} CAFFs", caffs.len())));
        for ch in &c.chunks {
            println!("{:>5} {:<70} vdat {:>8} vgpu {:?}", ch.id, ch.name, ch.vdat.1, ch.vgpu.map(|v| v.1));
        }
        return;
    }
    let (mut shown, mut textures) = (0, 0);
    for (n, c) in caffs.iter().enumerate() {
        println!(
            "CAFF {n} at {:#x} \"{}\": {} of {} chunks read, VDAT {} bytes, VGPU {} bytes",
            c.offset,
            c.version,
            c.chunks.len(),
            c.chunk_count,
            c.vdat.len(),
            c.vgpu.len()
        );
        for ch in c.chunks.iter().filter(|ch| is_texture(&ch.name)) {
            textures += 1;
            if shown >= max {
                continue;
            }
            shown += 1;
            let head = match c.vdat.get(ch.vdat.0..(ch.vdat.0 + ch.vdat.1.min(80))) {
                Some(b) => hex(b),
                None => format!("(VDAT range {}+{} is outside the {}-byte stream)", ch.vdat.0, ch.vdat.1, c.vdat.len()),
            };
            println!("  {} id {} vgpu {:?}\n    {}", ch.name, ch.id, ch.vgpu.map(|(o, s)| format!("{o}+{s}")), head);
        }
    }
    println!("{textures} texture chunks; showed {shown}");
}

/// One decoded slice of a texture chunk, with the bytes it came from.
struct Slice<'a> {
    img: texture::Image,
    dds: Option<&'a [u8]>,
    bytes: &'a [u8],
    /// Mip levels the chunk header gives; the game creates Xbox-layout textures with this many.
    levels: u32,
}

/// Decodes one slice of a texture chunk: a DDS file, or Xbox texture memory laid out as the
/// header says.
fn decode_slice<'a>(t: &texture::Texture, bytes: &'a [u8]) -> Result<Slice<'a>, String> {
    let dds = texture::dds_file(bytes);
    let img = match dds {
        Some(dds) => {
            let img = texture::decode_dds(dds)?;
            let padded = (t.width.next_multiple_of(4), t.height.next_multiple_of(4));
            if (img.width, img.height) != (t.width, t.height) && (img.width, img.height) != padded {
                return Err(format!(
                    "VDAT header (format {}) says {}x{}, the DDS says {}x{}",
                    t.format, t.width, t.height, img.width, img.height
                ));
            }
            img
        }
        None => texture::decode_xbox(t, bytes)
            .map_err(|e| format!("{e}; VDAT format {} {}x{}, {} bytes", t.format, t.width, t.height, bytes.len()))?,
    };
    Ok(Slice { img, dds, bytes, levels: t.levels })
}

/// Checks a texture chunk's header against its table entry, then decodes each slice on its
/// own, so one bad slice leaves the others readable.
fn decode_chunk<'a>(c: &'a pkg::Caff, ch: &pkg::Chunk) -> Result<Vec<Result<Slice<'a>, String>>, String> {
    let vdat = c.vdat.get(ch.vdat.0..ch.vdat.0 + ch.vdat.1).ok_or("VDAT range outside the stream")?;
    let t = texture::header(vdat)?;
    let (o, s) = ch.vgpu.ok_or("texture chunk without VGPU data")?;
    if t.data_size == 0 || t.data_size as usize * t.slices as usize != s {
        return Err(format!("header says {} slices of {} bytes, chunk table says {s} bytes", t.slices, t.data_size));
    }
    let pixels = c.vgpu.get(o..o + s).ok_or("VGPU range outside the stream")?;
    Ok(pixels.chunks_exact(t.data_size as usize).map(|bytes| decode_slice(&t, bytes)).collect())
}

/// Writes a slice as `<base>_<kind>_<w>x<h>.png`, beside its DDS file or Xbox texture memory
/// under the same name.
fn save_slice(slice: &Slice, base: &Path) -> Result<PathBuf, String> {
    let img = &slice.img;
    let mut name = base.as_os_str().to_owned();
    name.push(format!("_{}_{}x{}", img.kind, img.width, img.height));
    let stem = PathBuf::from(name);
    match slice.dds {
        Some(dds) => std::fs::write(stem.with_extension("dds"), dds).map_err(|e| format!("writing the DDS failed: {e}"))?,
        None => std::fs::write(stem.with_extension("x360"), slice.bytes).map_err(|e| format!("writing the Xbox data failed: {e}"))?,
    }
    let file = stem.with_extension("png");
    image::save_buffer(&file, &img.rgba, img.width, img.height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("writing {} failed: {e}", file.display()))?;
    Ok(file)
}

fn extract(args: &[String]) {
    let caffs = load(&args[2]);
    let out = Path::new(&args[3]);
    std::fs::create_dir_all(out).unwrap_or_else(|e| fail(format!("cannot create {}: {e}", out.display())));
    let filter = args.get(4).map_or("", String::as_str);
    let max = number(args.get(5), "max");
    let stem = Path::new(&args[2]).file_stem().map_or("pkg".into(), |s| s.to_string_lossy().into_owned());
    let (mut saved, mut matched, mut failed) = (0, 0, 0);
    for (n, c) in caffs.iter().enumerate() {
        for ch in c.chunks.iter().filter(|ch| is_texture(&ch.name) && ch.name.contains(filter)) {
            matched += 1;
            if saved >= max {
                continue;
            }
            let safe: String = ch.name.chars().map(|x| if x.is_ascii_alphanumeric() || x == '_' { x } else { '_' }).collect();
            let base = format!("{stem}_c{n}_{}_{safe}", ch.id);
            match decode_chunk(c, ch) {
                Ok(slices) => {
                    let (many, mut bad) = (slices.len() > 1, 0);
                    for (k, slice) in slices.iter().enumerate() {
                        let name = if many { format!("{base}_s{k:02}") } else { base.clone() };
                        match slice.as_ref().map_err(String::clone).and_then(|s| save_slice(s, &out.join(name))) {
                            Ok(file) => println!("saved {}", file.display()),
                            Err(e) => {
                                bad += 1;
                                println!("FAILED {} (CAFF {n} id {}) slice {k}: {e}", ch.name, ch.id);
                            }
                        }
                    }
                    if bad == 0 {
                        saved += 1;
                    } else {
                        failed += 1;
                    }
                }
                Err(e) => {
                    failed += 1;
                    println!("FAILED {} (CAFF {n} id {}): {e}", ch.name, ch.id);
                }
            }
        }
    }
    println!("{matched} matching textures; saved {saved}, failed {failed}, left out {}", matched - saved - failed);
}

/// The packages named on the command line, with each folder standing for its .pkg packages
/// and .bnl language bundles.
fn packages(args: &[String]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for arg in args {
        let path = Path::new(arg);
        if path.is_dir() {
            let entries = std::fs::read_dir(path).unwrap_or_else(|e| fail(format!("cannot list {arg}: {e}")));
            for entry in entries {
                let file = entry.unwrap_or_else(|e| fail(format!("cannot list {arg}: {e}"))).path();
                if file.extension().is_some_and(|x| x.eq_ignore_ascii_case("pkg") || x.eq_ignore_ascii_case("bnl")) {
                    files.push(file);
                }
            }
        } else {
            files.push(path.to_path_buf());
        }
    }
    files.sort();
    files
}

fn check(args: &[String]) {
    let files = packages(&args[2..]);
    let (mut chunks, mut images, mut failed, mut bad_slices, mut unread) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut kinds: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    let (mut names, mut contents) = (HashSet::new(), HashSet::new());
    for file in &files {
        let caffs = match std::fs::read(file).map_err(|e| e.to_string()).and_then(|bytes| pkg::read_pkg(&bytes)) {
            Ok(caffs) => caffs,
            Err(e) => {
                unread += 1;
                println!("UNREAD {}: {e}", file.display());
                continue;
            }
        };
        for (n, c) in caffs.iter().enumerate() {
            for ch in c.chunks.iter().filter(|ch| is_texture(&ch.name)) {
                chunks += 1;
                names.insert(ch.name.clone());
                match decode_chunk(c, ch) {
                    Ok(slices) => {
                        for (k, slice) in slices.iter().enumerate() {
                            match slice {
                                Ok(slice) => {
                                    images += 1;
                                    let mut h = DefaultHasher::new();
                                    slice.bytes.hash(&mut h);
                                    let fresh = contents.insert(h.finish());
                                    let tally = kinds.entry(slice.img.kind.clone()).or_default();
                                    tally.0 += 1;
                                    if fresh {
                                        tally.1 += 1;
                                        tally.2 += slice.bytes.len();
                                    }
                                }
                                Err(e) => {
                                    bad_slices += 1;
                                    println!("FAILED {} CAFF {n} id {} {} slice {k}: {e}", file.display(), ch.id, ch.name);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        failed += 1;
                        println!("FAILED {} CAFF {n} id {} {}: {e}", file.display(), ch.id, ch.name);
                    }
                }
            }
        }
    }
    println!(
        "{} packages ({unread} unread): {chunks} texture chunks, {failed} failed; {} distinct names; {images} images, {bad_slices} failed slices, {} distinct",
        files.len(),
        names.len(),
        contents.len()
    );
    println!("   images distinct  distinct MB kind");
    for (kind, (count, distinct, bytes)) in &kinds {
        println!("  {count:>7} {distinct:>8} {:>12.1} {kind}", *bytes as f64 / 1048576.0);
    }
}

/// Prints every chunk whose name contains the text, case ignored, with its package, CAFF and
/// id, and once per CAFF its chunk and texture counts.
fn find(args: &[String]) {
    let needle = args[2].to_ascii_lowercase();
    let (mut hits, mut unread) = (0usize, 0usize);
    for file in packages(&args[3..]) {
        let caffs = match std::fs::read(&file).map_err(|e| e.to_string()).and_then(|bytes| pkg::read_pkg(&bytes)) {
            Ok(caffs) => caffs,
            Err(e) => {
                unread += 1;
                println!("UNREAD {}: {e}", file.display());
                continue;
            }
        };
        for (n, c) in caffs.iter().enumerate() {
            let matches: Vec<_> = c.chunks.iter().filter(|ch| ch.name.to_ascii_lowercase().contains(&needle)).collect();
            if matches.is_empty() {
                continue;
            }
            let textures = c.chunks.iter().filter(|ch| is_texture(&ch.name)).count();
            println!("{} CAFF {n}: {} chunks, {textures} textures", file.display(), c.chunks.len());
            for ch in matches {
                hits += 1;
                println!("  {:>5} {}", ch.id, ch.name);
            }
        }
    }
    println!("{hits} chunks match; {unread} packages unread");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match (args.get(1).map(String::as_str), args.len()) {
        (Some("list"), 3..) => list(&args),
        (Some("extract"), 4..) => extract(&args),
        (Some("check"), 3..) => check(&args),
        (Some("find"), 4..) => find(&args),
        (Some("export"), 4..) => hd::export(&packages(&args[3..]), Path::new(&args[2]), true).unwrap_or_else(|e| fail(e)),
        (Some("manifest"), 4..) => hd::export(&packages(&args[3..]), Path::new(&args[2]), false).unwrap_or_else(|e| fail(e)),
        (Some("ingest"), 6..) => {
            hd::ingest(Path::new(&args[2]), Path::new(&args[3]), Path::new(&args[4]), Path::new(&args[5])).unwrap_or_else(|e| fail(e))
        }
        (Some("pack"), 5..) => hd::pack(Path::new(&args[2]), Path::new(&args[3]), Path::new(&args[4])).unwrap_or_else(|e| fail(e)),
        _ => fail(
            "usage: vphd-pkg list <file.pkg> [max-textures] [names=<caff>] | vphd-pkg extract <file.pkg> <out-dir> [name-part] [max] | vphd-pkg check <file.pkg or folder>... | vphd-pkg find <text> <file.pkg or folder>... | vphd-pkg export <out-dir> <file.pkg or folder>... | vphd-pkg manifest <out-dir> <file.pkg or folder>... |vphd-pkg ingest <dump-dir> <hd-dds-dir> <out-dir> <vphd.log> |vphd-pkg pack <manifest.tsv> <hd-png-dir> <out-dir>"
                .into(),
        ),
    }
}
