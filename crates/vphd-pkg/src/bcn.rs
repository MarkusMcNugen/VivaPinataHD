//! Block-compressed texture decoding as Direct3D 9 defines it: DXT1 (BC1) with its third
//! mode of three colors and transparent black, DXT2 to DXT5 (BC2, BC3) whose color blocks
//! always hold four colors, and ATI2 (BC5). Texels come out as 0xAARRGGBB.

/// A block-compression scheme for 4x4 texel blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Bc1,
    Bc2,
    Bc3,
    Bc5,
}

fn expand565(c: u16) -> [u32; 3] {
    let (r, g, b) = (u32::from(c >> 11), u32::from((c >> 5) & 63), u32::from(c & 31));
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

fn argb(a: u32, c: [u32; 3]) -> u32 {
    (a << 24) | (c[0] << 16) | (c[1] << 8) | c[2]
}

/// The 16 texels of a color block, row by row. A DXT1 block whose first endpoint is not
/// above the second holds three colors and transparent black; a `four_color` block always
/// holds four opaque colors.
fn color_block(b: &[u8], four_color: bool) -> [u32; 16] {
    let (q0, q1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let (c0, c1) = (expand565(q0), expand565(q1));
    let mix = |w0: u32, w1: u32| -> [u32; 3] { std::array::from_fn(|i| (c0[i] * w0 + c1[i] * w1) / (w0 + w1)) };
    let palette = if four_color || q0 > q1 {
        [argb(255, c0), argb(255, c1), argb(255, mix(2, 1)), argb(255, mix(1, 2))]
    } else {
        [argb(255, c0), argb(255, c1), argb(255, mix(1, 1)), 0]
    };
    let indices = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    std::array::from_fn(|i| palette[((indices >> (2 * i)) & 3) as usize])
}

/// The 16 values of a single-channel block: two 8-bit endpoints, then sixteen 3-bit indices
/// in the following 48 bits.
fn channel_block(b: &[u8]) -> [u32; 16] {
    let (a0, a1) = (u32::from(b[0]), u32::from(b[1]));
    let palette = if a0 > a1 {
        [a0, a1, (6 * a0 + a1) / 7, (5 * a0 + 2 * a1) / 7, (4 * a0 + 3 * a1) / 7, (3 * a0 + 4 * a1) / 7, (2 * a0 + 5 * a1) / 7, (a0 + 6 * a1) / 7]
    } else {
        [a0, a1, (4 * a0 + a1) / 5, (3 * a0 + 2 * a1) / 5, (2 * a0 + 3 * a1) / 5, (a0 + 4 * a1) / 5, 0, 255]
    };
    let indices = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
    std::array::from_fn(|i| palette[((indices >> (3 * i)) & 7) as usize])
}

impl Codec {
    pub fn block_size(self) -> usize {
        match self {
            Codec::Bc1 => 8,
            Codec::Bc2 | Codec::Bc3 | Codec::Bc5 => 16,
        }
    }

    /// The texels of one 4x4 block, row by row.
    pub fn block(self, b: &[u8]) -> [u32; 16] {
        match self {
            Codec::Bc1 => color_block(b, false),
            Codec::Bc2 => {
                let alpha = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
                let color = color_block(&b[8..], true);
                std::array::from_fn(|i| (color[i] & 0x00FF_FFFF) | ((((alpha >> (4 * i)) & 15) as u32 * 17) << 24))
            }
            Codec::Bc3 => {
                let (alpha, color) = (channel_block(&b[..8]), color_block(&b[8..], true));
                std::array::from_fn(|i| (color[i] & 0x00FF_FFFF) | (alpha[i] << 24))
            }
            Codec::Bc5 => {
                let (red, green) = (channel_block(&b[..8]), channel_block(&b[8..]));
                std::array::from_fn(|i| 0xFF00_0000 | (red[i] << 16) | (green[i] << 8))
            }
        }
    }

    /// The texels of a w x h image, row by row, from its 4x4 blocks in row order.
    pub fn decode(self, blocks: &[u8], w: u32, h: u32) -> Result<Vec<u32>, String> {
        let (w, h) = (w as usize, h as usize);
        let across = w.div_ceil(4);
        let need = across * h.div_ceil(4) * self.block_size();
        let data = blocks.get(..need).ok_or_else(|| format!("{w}x{h} needs {need} bytes of blocks, there are {}", blocks.len()))?;
        let mut out = vec![0u32; w * h];
        for (n, block) in data.chunks_exact(self.block_size()).enumerate() {
            let (bx, by) = ((n % across) * 4, (n / across) * 4);
            for (i, texel) in self.block(block).into_iter().enumerate() {
                let (x, y) = (bx + (i & 3), by + (i >> 2));
                if x < w && y < h {
                    out[y * w + x] = texel;
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::Codec;

    #[test]
    fn bc3_alpha_reads_all_48_index_bits() {
        let block = [0xff, 0x00, 0x49, 0x92, 0x24, 0x49, 0x92, 0x24, 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(Codec::Bc3.block(&block).iter().all(|t| t >> 24 == 0));
    }

    #[test]
    fn bc3_alpha_palette_follows_each_index() {
        let bits = (0..16u64).fold(0u64, |acc, i| acc | ((i % 8) << (3 * i))).to_le_bytes();
        let block = [200, 60, bits[0], bits[1], bits[2], bits[3], bits[4], bits[5], 0, 0, 0, 0, 0, 0, 0, 0];
        let want = [200, 60, 180, 160, 140, 120, 100, 80];
        for (i, t) in Codec::Bc3.block(&block).iter().enumerate() {
            assert_eq!(t >> 24, want[i % 8], "texel {i}");
        }
    }

    #[test]
    fn dxt1_third_mode_index_3_is_transparent_black() {
        let block = [0xff; 8];
        assert!(Codec::Bc1.block(&block).iter().all(|&t| t == 0));
    }

    #[test]
    fn dxt5_color_block_always_holds_four_colors() {
        let mut block = [0xffu8; 16];
        block[2..8].fill(0);
        assert!(Codec::Bc3.block(&block).iter().all(|&t| t == 0xFFFF_FFFF));
    }

    #[test]
    fn dxt3_alpha_nibbles_scale_to_bytes() {
        let block = [0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0];
        for (i, t) in Codec::Bc2.block(&block).iter().enumerate() {
            assert_eq!(t >> 24, i as u32 * 17, "texel {i}");
        }
    }

    #[test]
    fn rgb565_endpoints_and_thirds() {
        let block = [0x00, 0xf8, 0x1f, 0x00, 0xe4, 0xe4, 0xe4, 0xe4];
        let t = Codec::Bc1.block(&block);
        assert_eq!(t[..4], [0xFFFF_0000, 0xFF00_00FF, 0xFFAA_0055, 0xFF55_00AA]);
    }

    #[test]
    fn images_smaller_than_a_block_keep_its_corner() -> Result<(), String> {
        let block = [0x00, 0xf8, 0x1f, 0x00, 0xe4, 0xe4, 0xe4, 0xe4];
        assert_eq!(Codec::Bc1.decode(&block, 2, 2)?, vec![0xFFFF_0000, 0xFF00_00FF, 0xFFFF_0000, 0xFF00_00FF]);
        Ok(())
    }
}
