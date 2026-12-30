//! A small picture buffer: shapes, text in our own font, and PNG output.

use e5_display::font::{HEIGHT, glyph};

/// An RGB picture, one `0x00RRGGBB` value a pixel.
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

impl Canvas {
    pub fn new(width: usize, height: usize, colour: u32) -> Self {
        Self { width, height, pixels: vec![colour; width * height] }
    }

    /// Mixes `colour` over a pixel. `alpha` is 0.0 to 1.0.
    fn blend(&mut self, x: i32, y: i32, colour: u32, alpha: f32) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height || alpha <= 0.0 {
            return;
        }
        let pixel = &mut self.pixels[y as usize * self.width + x as usize];
        let mix = |shift: u32| {
            let (old, new) = ((*pixel >> shift & 255) as f32, (colour >> shift & 255) as f32);
            ((old + (new - old) * alpha.min(1.0)).round() as u32) << shift
        };
        *pixel = mix(16) | mix(8) | mix(0);
    }

    pub fn rect(&mut self, (x, y, w, h): (i32, i32, i32, i32), colour: u32) {
        for py in y..y + h {
            for px in x..x + w {
                self.blend(px, py, colour, 1.0);
            }
        }
    }

    /// A filled ellipse with a soft edge.
    pub fn ellipse(&mut self, (cx, cy): (f32, f32), (rx, ry): (f32, f32), colour: u32, alpha: f32) {
        for y in (cy - ry - 1.0) as i32..=(cy + ry + 1.0) as i32 {
            for x in (cx - rx - 1.0) as i32..=(cx + rx + 1.0) as i32 {
                let (dx, dy) = ((x as f32 - cx) / rx, (y as f32 - cy) / ry);
                let inside = (1.0 - (dx * dx + dy * dy).sqrt()) * rx.min(ry) + 0.5;
                self.blend(x, y, colour, alpha * inside.clamp(0.0, 1.0));
            }
        }
    }

    /// Light that fades out from a point.
    pub fn glow(&mut self, (cx, cy): (f32, f32), radius: f32, colour: u32, strength: f32) {
        for y in (cy - radius) as i32..=(cy + radius) as i32 {
            for x in (cx - radius) as i32..=(cx + radius) as i32 {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() / radius;
                self.blend(x, y, colour, strength * (1.0 - d).max(0.0).powi(2));
            }
        }
    }

    pub fn text(&mut self, (x, y): (i32, i32), scale: i32, text: &str, colour: u32) {
        let mut x = x;
        for c in text.chars() {
            let g = glyph(c);
            for gx in 0..usize::from(g.width) {
                for gy in (0..HEIGHT).filter(|gy| g.lit(gx, *gy)) {
                    self.rect((x + gx as i32 * scale, y + gy as i32 * scale, scale, scale), colour);
                }
            }
            x += (i32::from(g.width) + 1) * scale;
        }
    }

    /// The picture as an uncompressed PNG file.
    pub fn to_png(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity((self.width * 3 + 1) * self.height);
        for row in self.pixels.chunks_exact(self.width) {
            raw.push(0);
            raw.extend(row.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
        }
        // zlib stream made of stored blocks.
        let mut z = vec![0x78, 0x01];
        let mut blocks = raw.chunks(65_535).peekable();
        while let Some(block) = blocks.next() {
            let length = block.len() as u16;
            z.push(u8::from(blocks.peek().is_none()));
            z.extend(length.to_le_bytes());
            z.extend((!length).to_le_bytes());
            z.extend(block);
        }
        let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), byte| {
            let a = (a + u32::from(*byte)) % 65_521;
            (a, (b + a) % 65_521)
        });
        z.extend((b << 16 | a).to_be_bytes());

        let mut header = Vec::new();
        header.extend((self.width as u32).to_be_bytes());
        header.extend((self.height as u32).to_be_bytes());
        header.extend([8, 2, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in [(b"IHDR", &header), (b"IDAT", &z), (b"IEND", &Vec::new())] {
            png.extend((data.len() as u32).to_be_bytes());
            let start = png.len();
            png.extend(kind);
            png.extend(data);
            let crc = crc32(&png[start..]);
            png.extend(crc.to_be_bytes());
        }
        png
    }
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn drawing_outside_is_ignored() {
        let mut c = Canvas::new(4, 4, 0);
        c.rect((-10, -10, 100, 5), 0xff_ffff);
        c.ellipse((100.0, 100.0), (5.0, 5.0), 0xff_ffff, 1.0);
        c.text((-3, 3), 9, "W", 0xff_ffff);
        assert_eq!(c.pixels.len(), 16);
    }
}
