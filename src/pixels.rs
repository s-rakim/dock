//! Looking at an icon to decide how to present it.

/// Premultiplied BGRA, top row first.
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// Already a filled square: round its corners off and use it whole.
    Full,
    /// Anything else sits on a tile, dark if the icon itself is near white.
    Plate { dark: bool },
}

pub struct Trimmed {
    pub image: Image,
    pub look: Look,
}

/// Crops the transparent margin (small icons arrive floating in a 256px canvas).
/// `None` if the icon is entirely transparent.
pub fn trim(img: &Image) -> Option<Trimmed> {
    let (w, h) = (img.width as usize, img.height as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    let (mut solid, mut weight, mut light, mut colour) = (0usize, 0.0f64, 0.0f64, 0.0f64);
    for (i, p) in img.data.chunks_exact(4).enumerate() {
        let a = p[3];
        if a <= 8 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        solid += (a > 200) as usize;
        let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        weight += a as f64;
        light += (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.0;
        colour += (hi - lo) as f64;
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut data = Vec::with_capacity(cw * ch * 4);
    for y in y0..y1 {
        data.extend_from_slice(&img.data[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    let fill = solid as f32 / (cw * ch) as f32;
    let aspect = cw as f32 / ch as f32;
    let look = if fill > 0.93 && (0.95..1.05).contains(&aspect) {
        Look::Full
    } else {
        Look::Plate { dark: light / weight > 0.82 && colour / weight < 0.12 }
    };
    Some(Trimmed { image: Image { width: cw as u32, height: ch as u32, data }, look })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(n: u32, f: impl Fn(i32, i32) -> Option<[u8; 3]>) -> Image {
        let mut data = vec![];
        for y in 0..n as i32 {
            for x in 0..n as i32 {
                match f(x, y) {
                    Some([b, g, r]) => data.extend([b, g, r, 255]),
                    None => data.extend([0; 4]),
                }
            }
        }
        Image { width: n, height: n, data }
    }

    #[test]
    fn crops_and_classifies() {
        let square = paint(100, |x, y| ((20..60).contains(&x) && (30..70).contains(&y)).then_some([200, 80, 10]));
        let t = trim(&square).unwrap();
        assert_eq!((t.image.width, t.image.height, t.look), (40, 40, Look::Full));

        let disc = |c| paint(100, move |x, y| ((x - 50).pow(2) + (y - 50).pow(2) < 1600).then_some(c));
        assert_eq!(trim(&disc([200, 80, 10])).unwrap().look, Look::Plate { dark: false });
        assert_eq!(trim(&disc([250, 250, 250])).unwrap().look, Look::Plate { dark: true });
        assert!(trim(&paint(16, |_, _| None)).is_none());
    }
}
