//! Icons on tiles, painted once per size on the CPU so that the dock and its
//! settings window show exactly the same thing.
//!
//! The measuring, colour and compositing code is adapted from Muelle
//! (https://github.com/crafter-station/muelle), MIT, see THIRD-PARTY.md.
//! The tile shape, the styles offered and the dock's own icons are this project's.

use crate::pixels::Image;

/// Space around a tile inside its picture, relative to the tile. Holds the
/// shadow, and lets a tile grow past its normal size.
pub const MARGIN: f32 = 0.1;
pub const SCALE: std::ops::RangeInclusive<u32> = 75..=125;

/// The art's longer side on its tile: a white glyph, then art in colour.
const GLYPH_ART: f32 = 0.62;
const COLOR_ART: f32 = 0.74;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Style {
    /// Icons as their makers drew them.
    Original,
    /// Only the logos. A soft shadow keeps them apart from whatever is behind.
    Bare,
    /// White tiles.
    #[default]
    Light,
    /// One-colour icons turn white on a tile of their colour, as on a Mac.
    Vivid,
    Dark,
    /// Glass of one colour.
    Tinted([u8; 3]),
}

/// What the user chose for one icon.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Choice {
    #[default]
    Auto,
    /// No tile at all.
    None,
    Color([u8; 3]),
}

impl Choice {
    pub fn parse(s: &str) -> Self {
        if s.eq_ignore_ascii_case("none") { Self::None } else { hex(s).map_or(Self::Auto, Self::Color) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub style: Style,
    /// Tile size in percent.
    pub scale: u32,
}

/// `#rrggbb`
pub fn hex(s: &str) -> Option<[u8; 3]> {
    let digits = s.strip_prefix('#').filter(|d| d.len() == 6)?;
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

/// A tile's share of its picture's side.
fn tile_share(scale: u32) -> f32 {
    let t = (scale.clamp(*SCALE.start(), *SCALE.end()) as f32 - 100.0) / 25.0;
    // Room between icons allows for less growth than shrinking.
    let size = 1.0 + t * if t < 0.0 { 0.16 } else { 0.09 };
    size / (1.0 + 2.0 * MARGIN)
}

/// Things the dock draws itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Own {
    /// Nine coloured squares.
    Grid,
    /// The Windows logo on Muelle's blue tile.
    Start,
    /// The Windows logo alone, in Muelle's greys.
    Logo,
    Controls,
    Gear,
    Weather(Sky),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sky {
    #[default]
    Unknown,
    Sun,
    Moon,
    SunCloud,
    MoonCloud,
    Cloud,
    Fog,
    Rain,
    Snow,
    Storm,
}

const WHITE: [u8; 3] = [255, 255, 255];

impl Own {
    fn art(self, side: u32) -> Image {
        match self {
            Own::Grid => {
                let colours = [
                    [255, 95, 87], [255, 159, 10], [255, 214, 10],
                    [52, 199, 89], [90, 200, 250], [10, 132, 255],
                    [94, 92, 230], [191, 90, 242], [255, 55, 95],
                ];
                let dots: Vec<Pill> = colours
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let (x, y) = ((i % 3) as f32 * 0.3667, (i / 3) as f32 * 0.3667);
                        Pill::new(x, y, 0.2667, 0.2667, 0.075, c)
                    })
                    .collect();
                pills(side, &dots)
            }
            Own::Start | Own::Logo => {
                // Alone, it would look bigger than the tiles beside it.
                let k = if self == Own::Start { 1.0 } else { 0.76 };
                let at = |v: f32| (1.0 - k) / 2.0 + v * k;
                let pane = |x: f32, y: f32, c| Pill::new(at(x), at(y), 0.477 * k, 0.477 * k, 0.0, c);
                let (lit, grey) = if self == Own::Start { (WHITE, WHITE) } else { ([232, 233, 237], [178, 180, 187]) };
                pills(side, &[pane(0.0, 0.0, lit), pane(0.523, 0.0, grey), pane(0.0, 0.523, grey), pane(0.523, 0.523, grey)])
            }
            Own::Controls => pills(
                side,
                &[
                    Pill::new(0.0, 0.065, 1.0, 0.367, 0.1835, WHITE),
                    Pill::new(0.683, 0.115, 0.267, 0.267, 0.1335, WHITE).alpha(0.0),
                    Pill::new(0.0, 0.565, 1.0, 0.367, 0.1835, WHITE).alpha(0.42),
                    Pill::new(0.05, 0.615, 0.267, 0.267, 0.1335, WHITE),
                ],
            ),
            Own::Gear => {
                let bar = |long: f32, thick: f32, tilt: f32, c| {
                    Pill::new((1.0 - long) / 2.0, (1.0 - thick) / 2.0, long, thick, 0.02, c).tilt(tilt)
                };
                let disc = |d: f32, c| Pill::new((1.0 - d) / 2.0, (1.0 - d) / 2.0, d, d, d / 2.0, c);
                let (dark, mid) = ([84, 87, 95], [112, 115, 124]);
                let turn = std::f32::consts::PI;
                let mut parts: Vec<Pill> = (0..10).map(|i| bar(1.0, 0.085, turn * i as f32 / 10.0, dark)).collect();
                parts.push(disc(0.88, dark));
                parts.push(disc(0.66, dark).alpha(0.0));
                // Three spokes, each from the middle outwards.
                for i in 0..3 {
                    let angle = turn * (2.0 * i as f32 / 3.0 - 0.5);
                    let (x, y) = (0.5 + 0.18 * angle.cos(), 0.5 + 0.18 * angle.sin());
                    parts.push(Pill::new(x - 0.18, y - 0.045, 0.36, 0.09, 0.0, mid).tilt(angle));
                }
                parts.push(disc(0.26, mid));
                parts.push(disc(0.11, mid).alpha(0.0));
                pills(side, &parts)
            }
            Own::Weather(sky) => pills(side, &sky.art()),
        }
    }

    fn plate(self) -> Plate {
        match self {
            Own::Grid | Own::Logo => Plate::WHITE,
            Own::Start => Plate::between([102, 204, 255], [10, 107, 242]),
            Own::Controls => Plate::chosen([0x73, 0x77, 0x83]),
            Own::Gear => Plate::between([236, 237, 240], [196, 199, 206]),
            Own::Weather(Sky::Moon | Sky::MoonCloud) => Plate::between([54, 105, 174], [28, 53, 112]),
            Own::Weather(Sky::Sun | Sky::SunCloud | Sky::Unknown) => Plate::between([81, 174, 233], [39, 112, 211]),
            Own::Weather(_) => Plate::between([124, 153, 184], [76, 104, 142]),
        }
    }

    /// White art needs a colour of its own once its tile is gone.
    fn ink(self) -> Option<[u8; 3]> {
        match self {
            Own::Start => Some([38, 142, 248]),
            Own::Controls => Some([150, 154, 166]),
            Own::Gear => Some([150, 154, 166]),
            _ => None,
        }
    }

    /// The art's share of the tile, and how far above the middle it sits.
    fn place(self) -> (f32, f32) {
        match self {
            Own::Grid | Own::Controls => (0.6, 0.0),
            Own::Start => (0.46, 0.0),
            Own::Gear => (0.78, 0.0),
            Own::Logo => (0.74, 0.0),
            // The temperature goes underneath.
            Own::Weather(_) => (0.56, 0.13),
        }
    }
}

impl Sky {
    fn art(self) -> Vec<Pill> {
        let disc = |x: f32, y: f32, d: f32, c| Pill::new(x - d / 2.0, y - d / 2.0, d, d, d / 2.0, c);
        let sun = [255, 214, 10];
        let moon = [255, 241, 194];
        let cloud = |dy: f32, c: [u8; 3]| {
            vec![
                disc(0.31, 0.56 + dy, 0.34, c),
                disc(0.54, 0.45 + dy, 0.46, c),
                disc(0.76, 0.58 + dy, 0.30, c),
                Pill::new(0.14, 0.5 + dy, 0.77, 0.24, 0.12, c),
            ]
        };
        let drops = |c, w: f32, h: f32, tilt: f32| {
            [0.3, 0.52, 0.74].map(|x| Pill::new(x - w / 2.0, 0.72, w, h, w / 2.0, c).tilt(tilt))
        };
        let pale = [226, 233, 241];
        let mut out = match self {
            Sky::Unknown | Sky::Cloud => return cloud(0.0, WHITE),
            Sky::Sun => {
                let mut rays: Vec<Pill> = (0..8)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::FRAC_PI_4;
                        let (x, y) = (0.5 + 0.4 * a.sin(), 0.5 - 0.4 * a.cos());
                        Pill::new(x - 0.032, y - 0.075, 0.064, 0.15, 0.032, sun).tilt(a)
                    })
                    .collect();
                rays.push(disc(0.5, 0.5, 0.48, sun));
                return rays;
            }
            Sky::Moon => return vec![disc(0.48, 0.5, 0.7, moon), disc(0.7, 0.38, 0.6, moon).alpha(0.0)],
            Sky::SunCloud => vec![disc(0.7, 0.34, 0.46, sun)],
            Sky::MoonCloud => vec![disc(0.68, 0.32, 0.44, moon), disc(0.82, 0.24, 0.38, moon).alpha(0.0)],
            Sky::Fog => {
                return [(0.2, 0.62), (0.1, 0.8), (0.24, 0.58)]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (x, w))| Pill::new(x, 0.26 + i as f32 * 0.19, w, 0.1, 0.05, pale))
                    .collect()
            }
            Sky::Rain => drops([140, 208, 255], 0.07, 0.24, 0.3).into(),
            Sky::Snow => [0.3, 0.52, 0.74].iter().enumerate().map(|(i, &x)| disc(x, 0.8 + (i % 2) as f32 * 0.09, 0.11, WHITE)).collect(),
            Sky::Storm => vec![
                Pill::new(0.47, 0.6, 0.09, 0.26, 0.03, sun).tilt(0.5),
                Pill::new(0.47, 0.73, 0.09, 0.26, 0.03, sun).tilt(0.5),
            ],
        };
        out.extend(match self {
            Sky::SunCloud | Sky::MoonCloud => cloud(0.08, WHITE),
            _ => cloud(-0.12, pale),
        });
        out
    }
}

/// A rounded rectangle, in shares of the picture. Later ones replace what is
/// under them, so an `alpha` of 0 cuts a hole.
struct Pill {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    ink: [u8; 3],
    alpha: f32,
    tilt: f32,
}

impl Pill {
    fn new(x: f32, y: f32, w: f32, h: f32, radius: f32, ink: [u8; 3]) -> Self {
        Pill { x, y, w, h, radius, ink, alpha: 1.0, tilt: 0.0 }
    }

    fn alpha(self, alpha: f32) -> Self {
        Pill { alpha, ..self }
    }

    /// Clockwise, in radians.
    fn tilt(self, tilt: f32) -> Self {
        Pill { tilt, ..self }
    }
}

fn pills(side: u32, list: &[Pill]) -> Image {
    let size = side as f32;
    let mut data = vec![0u8; (side * side * 4) as usize];
    for (i, out) in data.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i as u32 % side) as f32 + 0.5, (i as u32 / side) as f32 + 0.5);
        let mut pixel = [0.0f32; 4];
        for p in list {
            let (hw, hh, r) = (p.w * size / 2.0, p.h * size / 2.0, p.radius * size);
            let (dx, dy) = (x - p.x * size - hw, y - p.y * size - hh);
            let (sin, cos) = p.tilt.sin_cos();
            let qx = (dx * cos + dy * sin).abs() - hw + r;
            let qy = (dy * cos - dx * sin).abs() - hh + r;
            let distance = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let cover = (0.5 - distance).clamp(0.0, 1.0);
            let [r, g, b] = p.ink.map(|c| c as f32 / 255.0 * p.alpha);
            for (at, v) in pixel.iter_mut().zip([b, g, r, p.alpha]) {
                *at += (v - *at) * cover;
            }
        }
        out.copy_from_slice(&pixel.map(to_byte));
    }
    Image { width: side, height: side, data }
}

/// An app's icon in a picture `side` pixels square.
pub fn icon(image: &Image, side: u32, look: Look, choice: Choice) -> Image {
    let Some(glyph) = Glyph::measure(image) else {
        return Image { width: side, height: side, data: vec![0; (side * side * 4) as usize] };
    };
    let own_plate = matches!(choice, Choice::Color(_));
    if look.style == Style::Bare && !own_plate {
        let lifted = glyph.tiled.then(|| lift(image, &glyph)).flatten();
        return shaded(match lifted.as_ref().and_then(|i| Some((i, Glyph::measure(i)?))) {
            Some((i, g)) => bare(i, &g, side, look.scale, (0.84, 0.0)),
            None => bare(image, &glyph, side, look.scale, (0.94, 0.0)),
        });
    }
    if choice == Choice::None || (look.style == Style::Original && !own_plate) {
        return bare(image, &glyph, side, look.scale, (1.0, 0.0));
    }
    let plate = match (choice, look.style) {
        (Choice::Color(c), _) => Plate::chosen(c),
        (_, Style::Dark) => Plate::DARK,
        (_, Style::Tinted(tint)) => Plate::chosen(tint),
        (_, Style::Vivid) => Plate::automatic(&glyph),
        _ if glyph.single.is_some() => Plate::WHITE,
        _ => Plate::automatic(&glyph),
    };
    // A colour picked by hand is shown as picked, whatever the style.
    let style = if own_plate { Style::Light } else { look.style };
    let white = glyph.single.filter(|_| !plate.light() && (own_plate || style == Style::Vivid));
    let share = if white.is_some() { GLYPH_ART } else { COLOR_ART };
    compose(image, &glyph, side, look.scale, plate, style, white, (share, 0.0))
}

/// One of the dock's own icons, and whether writing on it should be light.
pub fn own(own: Own, side: u32, look: Look, choice: Choice) -> (Image, bool) {
    let mut image = own.art(256);
    // The logo is meant to stand alone.
    let choice = if own == Own::Logo && choice == Choice::Auto { Choice::None } else { choice };
    let glyph = Glyph { bounds: [0, 0, 256, 256], tiled: false, single: None, pale: false, edge: [0; 3] };
    if look.style == Style::Bare && !matches!(choice, Choice::Color(_)) {
        if let Some(ink) = own.ink() {
            for p in image.data.chunks_exact_mut(4) {
                let a = p[3] as f32 / 255.0;
                (p[0], p[1], p[2]) = ((ink[2] as f32 * a) as u8, (ink[1] as f32 * a) as u8, (ink[0] as f32 * a) as u8);
            }
        }
        let place = match own {
            Own::Weather(_) => (0.74, 0.14),
            Own::Logo => (1.0, 0.0),
            Own::Gear => (0.94, 0.0),
            _ => (0.8, 0.0),
        };
        return (shaded(bare(&image, &glyph, side, look.scale, place)), true);
    }
    if matches!(look.style, Style::Tinted(_)) && choice != Choice::None {
        // Shades of one colour would only muddy the picture.
        image.data.chunks_exact_mut(4).for_each(|p| (p[0], p[1], p[2]) = (p[3], p[3], p[3]));
    }
    if own == Own::Gear && look.style == Style::Dark && choice == Choice::Auto {
        // Dark on dark otherwise.
        for v in image.data.chunks_exact_mut(4).flat_map(|p| &mut p[..3]) {
            *v = (*v as u32 * 2).min(255) as u8;
        }
        for p in image.data.chunks_exact_mut(4) {
            let a = p[3];
            p[..3].iter_mut().for_each(|v| *v = (*v).min(a));
        }
    }
    if choice == Choice::None {
        return (bare(&image, &glyph, side, look.scale, (1.0, 0.0)), false);
    }
    let (plate, style) = own_plate(look.style, choice, own.plate());
    let light = matches!(style, Style::Tinted(_)) || !plate.light();
    (compose(&image, &glyph, side, look.scale, plate, style, None, own.place()), light)
}

fn own_plate(style: Style, choice: Choice, normal: Plate) -> (Plate, Style) {
    match (choice, style) {
        (Choice::Color(c), _) => (Plate::chosen(c), Style::Light),
        (_, Style::Dark) => (Plate::DARK, Style::Dark),
        (_, Style::Tinted(tint)) => (Plate::chosen(tint), style),
        _ => (normal, Style::Light),
    }
}

/// An empty tile to write on, and whether the writing should be light.
/// Without a tile there is only the writing.
pub fn blank(side: u32, look: Look, choice: Choice) -> (Image, bool) {
    let (plate, style) = own_plate(look.style, choice, Plate::WHITE);
    let size = side as f32;
    let bare = look.style == Style::Bare && !matches!(choice, Choice::Color(_));
    if choice == Choice::None || bare {
        return (Image { width: side, height: side, data: vec![0; (side * side * 4) as usize] }, bare);
    }
    let glass = matches!(style, Style::Tinted(_));
    let shape = Tile::new(size, size * tile_share(look.scale));
    (paint(side, shape, plate, None, true, glass), glass || !plate.light())
}

/// The icon alone, filling its share of the space its tile would have had.
fn bare(image: &Image, glyph: &Glyph, side: u32, scale: u32, (share, rise): (f32, f32)) -> Image {
    let tile = side as f32 * tile_share(scale);
    let space = tile * share;
    let [left, top, right, bottom] = glyph.bounds;
    let (w, h) = ((right - left) as f32, (bottom - top) as f32);
    let k = space / w.max(h);
    let (width, height) = (((w * k).round() as usize).max(1), ((h * k).round() as usize).max(1));
    let pixels = resize(image, glyph, width, height);
    let art = Art {
        pixels,
        width,
        height,
        left: (side as i64 - width as i64) / 2,
        top: (side as i64 - height as i64) / 2 - (tile * rise).round() as i64,
    };
    let mut data = vec![0u8; (side * side * 4) as usize];
    for (i, out) in data.chunks_exact_mut(4).enumerate() {
        let [r, g, b, a] = art.at((i as u32 % side) as i64, (i as u32 / side) as i64);
        out.copy_from_slice(&[b, g, r, a].map(to_byte));
    }
    Image { width: side, height: side, data }
}

#[allow(clippy::too_many_arguments)]
fn compose(
    image: &Image,
    glyph: &Glyph,
    side: u32,
    scale: u32,
    plate: Plate,
    style: Style,
    white: Option<Hue>,
    (share, rise): (f32, f32),
) -> Image {
    let size = side as f32;
    let tile = size * tile_share(scale);
    let [left, top, right, bottom] = glyph.bounds;
    let (art_width, art_height) = ((right - left) as f32, (bottom - top) as f32);
    let k = if glyph.tiled { tile / art_width.min(art_height) } else { tile * share / art_width.max(art_height) };
    let width = ((art_width * k).round() as usize).max(1);
    let height = ((art_height * k).round() as usize).max(1);
    let mut pixels = resize(image, glyph, width, height);
    if let Some(hue) = white {
        whiten(&mut pixels, hue);
    }
    match style {
        Style::Dark => darken(&mut pixels, width, glyph.tiled),
        Style::Tinted(tint) => tinten(&mut pixels, width, glyph.tiled, tint),
        _ => {}
    }
    let art = Art {
        pixels,
        width,
        height,
        // Centred on whole pixels, so the art stays sharp.
        left: (side as i64 - width as i64) / 2,
        top: (side as i64 - height as i64) / 2 - (tile * rise).round() as i64,
    };
    paint(side, Tile::new(size, tile), plate, Some(&art), true, matches!(style, Style::Tinted(_)))
}

/// What is drawn on an icon that is a flat square, without the square. White
/// takes the square's colour along, or nothing would be left to tell it by.
fn lift(image: &Image, glyph: &Glyph) -> Option<Image> {
    let [left, top, right, bottom] = glyph.bounds;
    let (width, height) = (right - left, bottom - top);
    let mut pixels = resize(image, glyph, width as usize, height as usize);
    let back = background(&pixels, width as usize)?;
    let colourful = saturation(back) > 0.3;
    repaint(&mut pixels, |colour, alpha| {
        let part = drawn(colour, back);
        let own: [f32; 3] =
            std::array::from_fn(|i| ((colour[i] - back[i] * (1.0 - part)) / part.max(0.25)).clamp(0.0, 1.0));
        let white = saturation(own) < 0.18 && luma(own) > 0.65;
        (if colourful && white { back } else { own }, alpha * part)
    });
    let data = pixels.iter().flat_map(|&[r, g, b, a]| [b, g, r, a].map(to_byte)).collect();
    Some(Image { width, height, data })
}

/// Lays a soft shadow under a picture, a little lower than the picture itself.
/// A dark one gets a glow, or it would be lost on a dark dock.
fn shaded(mut image: Image) -> Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let reach = (w / 36).max(1);
    let mut shadow: Vec<f32> = image.data.chunks_exact(4).map(|p| p[3] as f32).collect();
    // Averaging twice each way is as good as round.
    for _ in 0..2 {
        for along in [true, false] {
            let (lines, long) = if along { (h, w) } else { (w, h) };
            let at = |line: usize, i: usize| if along { line * w + i } else { i * w + line };
            for line in 0..lines {
                let old: Vec<f32> = (0..long).map(|i| shadow[at(line, i)]).collect();
                let mut sum: f32 = old[..reach.min(long)].iter().sum();
                for i in 0..long {
                    sum += old.get(i + reach).unwrap_or(&0.0);
                    shadow[at(line, i)] = sum / (reach * 2 + 1) as f32;
                    sum -= if i >= reach { old[i - reach] } else { 0.0 };
                }
            }
        }
    }
    let (seen, light) = image.data.chunks_exact(4).filter(|p| p[3] > 128).fold((0.0, 0.0), |(n, sum), p| {
        (n + 1.0, sum + luma([p[2], p[1], p[0]].map(|c| f32::from(c) / f32::from(p[3]))))
    });
    let dark = light < seen * 0.16;
    let drop = if dark { 0 } else { (h / 90).max(1) };
    for y in 0..h {
        for x in 0..w {
            let p = &mut image.data[(y * w + x) * 4..][..4];
            let under = if y >= drop { shadow[(y - drop) * w + x] } else { 0.0 } * if dark { 0.75 } else { 0.5 };
            let under = under * (1.0 - p[3] as f32 / 255.0);
            for v in p.iter_mut().skip(if dark { 0 } else { 3 }) {
                *v = (*v as f32 + under).round().min(255.0) as u8;
            }
        }
    }
    image
}

/// Below this opacity a pixel is a shadow or a glow, not the art's outline.
const OUTLINE_ALPHA: u8 = 64;
/// Colors are read from at most this many samples along each side.
const SAMPLES: usize = 64;
const HUE_BUCKETS: usize = 36;

/// How much of what is behind a glass tile it hides.
const GLASS: f32 = 0.55;

/// What the tile reads from an icon's art.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glyph {
    /// The art's outline in the source image: left, top, right, bottom
    /// (exclusive), shadows left out.
    bounds: [u32; 4],
    /// The art is a tile of its own: it is cut to the Dock's tile instead of
    /// being put on one, so it never looks framed twice.
    tiled: bool,
    /// The art is drawn in one color (and white): its hue, for a white glyph
    /// on a tile of that color.
    single: Option<Hue>,
    /// The art is all but white, so it needs a dark tile to be seen.
    pale: bool,
    /// The color along the art's border, under art that is a tile.
    edge: [u8; 3],
}

/// A color in OKLCh: its angle, chroma and lightness.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hue {
    angle: f32,
    chroma: f32,
    lightness: f32,
}

impl Glyph {
    /// `None` for an empty (fully transparent) image.
    fn measure(image: &Image) -> Option<Self> {
        let (width, height) = (image.width as usize, image.height as usize);
        if width == 0 || height == 0 || image.data.len() < width * height * 4 {
            return None;
        }
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for (y, row) in image.data.chunks_exact(width * 4).take(height).enumerate() {
            let visible = |pixel: &[u8]| pixel[3] >= OUTLINE_ALPHA;
            let Some(first) = row.chunks_exact(4).position(visible) else {
                continue;
            };
            let last = row.chunks_exact(4).rposition(visible).unwrap_or(first);
            left = left.min(first);
            right = right.max(last + 1);
            top = top.min(y);
            bottom = bottom.max(y + 1);
        }
        if left >= right || top >= bottom {
            return None;
        }
        let (art_width, art_height) = (right - left, bottom - top);
        // Colors from a grid of samples: plenty for an average, and the same
        // work whatever the icon's size.
        let step = (art_width.max(art_height) / SAMPLES).max(1);
        let band = (art_width.min(art_height) / 24).max(step);
        let (mut sampled, mut opaque) = (0usize, 0usize);
        let (mut total, mut chromatic, mut dark) = (0.0f32, 0.0f32, 0.0f32);
        let mut white = 0.0f32;
        let mut hues = [[0.0f32; 4]; HUE_BUCKETS];
        let (mut edge, mut edge_weight) = ([0.0f32; 3], 0.0f32);
        for y in (top..bottom).step_by(step) {
            for x in (left..right).step_by(step) {
                let pixel = image.data[(y * width + x) * 4..].first_chunk::<4>()?;
                sampled += 1;
                if pixel[3] >= 200 {
                    opaque += 1;
                }
                if pixel[3] < 128 {
                    continue;
                }
                let cover = f32::from(pixel[3]) / 255.0;
                let (straight, [lightness, a, b]) = pixel_lab(pixel);
                total += cover;
                if lightness > 0.85 && a.hypot(b) <= 0.05 {
                    white += cover;
                }
                if a.hypot(b) > 0.05 {
                    chromatic += cover;
                    let angle = b.atan2(a).rem_euclid(std::f32::consts::TAU);
                    let bucket = (angle / std::f32::consts::TAU * HUE_BUCKETS as f32) as usize;
                    let sums = &mut hues[bucket % HUE_BUCKETS];
                    sums[0] += cover;
                    for (sum, value) in sums[1..].iter_mut().zip([a, b, lightness]) {
                        *sum += value * cover;
                    }
                } else if lightness < 0.4 {
                    dark += cover;
                }
                if x < left + band || x + band >= right || y < top + band || y + band >= bottom {
                    for (sum, value) in edge.iter_mut().zip(straight) {
                        *sum += value * cover;
                    }
                    edge_weight += cover;
                }
            }
        }
        let side = width.min(height) as f32;
        let aspect = art_width as f32 / art_height as f32;
        // Strict, or a bag with a handle (the Microsoft Store) would lose it.
        let tiled = opaque as f32 >= sampled as f32 * 0.93
            && (0.95..=1.05).contains(&aspect)
            && art_width.min(art_height) as f32 >= side * 0.6;
        // The strongest hue with its neighbors, 50° of the color wheel.
        let window = (0..HUE_BUCKETS)
            .map(|at| {
                let mut sum = [0.0f32; 4];
                for offset in [HUE_BUCKETS - 2, HUE_BUCKETS - 1, 0, 1, 2] {
                    for (total, value) in sum.iter_mut().zip(hues[(at + offset) % HUE_BUCKETS]) {
                        *total += value;
                    }
                }
                sum
            })
            .max_by(|a, b| a[0].total_cmp(&b[0]));
        let single = window
            .filter(|sum| {
                !tiled
                    && chromatic >= total * 0.5
                    && sum[0] >= chromatic * 0.85
                    && dark < total * 0.08
            })
            .map(|[weight, a, b, lightness]| Hue {
                angle: b.atan2(a),
                chroma: (a / weight).hypot(b / weight),
                lightness: lightness / weight,
            })
            // Pale art (a yellow note) would barely show in white on its
            // color: it keeps its colors on a white tile.
            .filter(|hue| hue.lightness <= 0.8);
        let edge = if edge_weight > 0.0 {
            edge.map(|sum| to_byte(sum / edge_weight))
        } else {
            [0x80; 3]
        };
        Some(Self {
            bounds: [left, top, right, bottom].map(|value| value as u32),
            tiled,
            single,
            pale: !tiled && white >= total * 0.9,
            edge,
        })
    }
}

/// A tile's colors (OKLab), lighter at the top.
#[derive(Clone, Copy, Debug)]
struct Plate {
    top: [f32; 3],
    bottom: [f32; 3],
}

impl Plate {
    /// macOS's white tile.
    const WHITE: Self = Self {
        top: [1.0, 0.0, 0.0],
        bottom: [0.925, 0.0, -0.004],
    };

    /// The tile of the dark style, in OKLab.
    const DARK: Self = Self {
        top: [0.35, 0.001, -0.008],
        bottom: [0.21, 0.001, -0.006],
    };

    fn between(top: [u8; 3], bottom: [u8; 3]) -> Self {
        let lab = |c: [u8; 3]| oklab(c.map(|c| f32::from(c) / 255.0));
        Self { top: lab(top), bottom: lab(bottom) }
    }

    /// The tile the art gets when the user chose none.
    fn automatic(glyph: &Glyph) -> Self {
        if glyph.tiled {
            let flat = oklab(glyph.edge.map(|c| f32::from(c) / 255.0));
            return Self {
                top: flat,
                bottom: flat,
            };
        }
        if glyph.pale {
            return Self::DARK;
        }
        let Some(hue) = glyph.single else {
            return Self::WHITE;
        };
        // Vivid, and dark enough for a white glyph.
        let middle = (hue.lightness + 0.04).clamp(0.6, 0.72);
        let chroma = (hue.chroma * 1.2).clamp(0.12, 0.22);
        Self {
            top: in_gamut(middle + 0.09, chroma, hue.angle),
            bottom: in_gamut(middle - 0.07, chroma, hue.angle),
        }
    }

    /// A color the user chose, lit as the automatic ones.
    fn chosen(color: [u8; 3]) -> Self {
        let [lightness, a, b] = oklab(color.map(|c| f32::from(c) / 255.0));
        if lightness > 0.97 {
            return Self::WHITE;
        }
        Self {
            top: [(lightness + 0.07).min(1.0), a, b],
            bottom: [(lightness - 0.06).max(0.0), a, b],
        }
    }

    /// Light enough that art keeps its colors on it, and needs a hairline
    /// to stand out on a light Dock.
    fn light(&self) -> bool {
        (self.top[0] + self.bottom[0]) / 2.0 > 0.8
    }
}

/// Art scaled to its place on the tile, premultiplied RGBA.
struct Art {
    pixels: Vec<[f32; 4]>,
    width: usize,
    height: usize,
    left: i64,
    top: i64,
}

impl Art {
    fn at(&self, x: i64, y: i64) -> [f32; 4] {
        let (x, y) = (x - self.left, y - self.top);
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return [0.0; 4];
        }
        self.pixels[y as usize * self.width + x as usize]
    }
}

/// The tile, lit from above, with `art` on it and its shadow under it.
fn paint(
    side: u32,
    shape: Tile,
    plate: Plate,
    art: Option<&Art>,
    shadow: bool,
    glass: bool,
) -> Image {
    let size = side as f32;
    let light = !glass && plate.light();
    // Glass lets what is behind it through, but never through the art.
    let solid = if glass { GLASS } else { 1.0 };
    let rim = (size / 72.0).max(1.0);
    // Tighten the drop shadow when the tile grows past its default 100% margin
    // so it stays smooth and never clips hard against the bottom of the texture.
    let margin = ((shape.center - shape.half) / size).max(0.0);
    let shadow_fit = (margin / 0.05).clamp(0.0, 1.0);
    let (drop, blur) = (
        size * 0.012 * shadow_fit,
        (size * 0.022 * shadow_fit).max(1.0),
    );
    let mut bgra = vec![0u8; (side * side * 4) as usize];
    let top = shape.center - shape.half;
    for y in 0..side {
        let py = y as f32 + 0.5;
        let along = ((py - top) / (2.0 * shape.half)).clamp(0.0, 1.0);
        let lab: [f32; 3] =
            std::array::from_fn(|at| plate.top[at] + (plate.bottom[at] - plate.top[at]) * along);
        let row = srgb(lab);
        // Light catches the top edge more than the bottom.
        let gleam = if light {
            0.0
        } else {
            0.55 * (1.0 - along * 1.6).max(0.0)
        };
        for x in 0..side {
            let px = x as f32 + 0.5;
            let distance = shape.distance(px, py);
            let cover = (0.5 - distance).clamp(0.0, 1.0);
            let shade = if shadow && cover < 1.0 {
                let below = shape.distance(px, py - drop);
                0.26 * solid * (1.0 - smoothstep(-blur, blur, below))
            } else {
                0.0
            };
            if cover <= 0.0 && shade < 0.004 {
                continue;
            }
            // Inside the tile, near its edge: 1 at the edge, 0 a rim inward.
            let edge = (1.0 - (-distance - 0.5) / rim).clamp(0.0, 1.0);
            let mut color = row;
            if light {
                // A hairline, as macOS's white tiles have.
                for channel in &mut color {
                    *channel *= 1.0 - 0.11 * edge;
                }
            } else {
                for channel in &mut color {
                    *channel += (1.0 - *channel) * gleam * edge;
                }
            }
            let ink = art.map_or([0.0; 4], |art| art.at(i64::from(x), i64::from(y)));
            let out = &mut bgra[((y * side + x) * 4) as usize..][..4];
            for (at, channel) in [(2, 0), (1, 1), (0, 2)] {
                out[at] = to_byte((ink[channel] + color[channel] * (1.0 - ink[3]) * solid) * cover);
            }
            // The bright rim of a glass tile.
            let rimmed = if glass { 0.5 * edge } else { 0.0 };
            if rimmed > 0.0 {
                for channel in &mut out[..3] {
                    let part = f32::from(*channel) / 255.0;
                    *channel = to_byte(part + (cover - part) * rimmed);
                }
            }
            let body = cover * (ink[3] + solid * (1.0 - ink[3]));
            let body = body + (cover - body) * rimmed;
            out[3] = to_byte(body + shade * (1.0 - cover));
        }
    }
    Image {
        width: side,
        height: side,
        data: bgra,
    }
}

/// The art inside `glyph`'s outline, premultiplied RGBA, resized to
/// `width` × `height`: averaged over each target pixel when smaller, so a
/// 256-pixel icon stays crisp at 48, and interpolated when larger.
fn resize(image: &Image, glyph: &Glyph, width: usize, height: usize) -> Vec<[f32; 4]> {
    let [left, top, right, bottom] = glyph.bounds.map(|value| value as usize);
    let (source_width, source_height) = (right - left, bottom - top);
    let stride = image.width as usize;
    let columns = weights(source_width, width);
    let rows = weights(source_height, height);
    let mut across = vec![[0.0f32; 4]; width * source_height];
    for y in 0..source_height {
        let row = &image.data[((top + y) * stride + left) * 4..][..source_width * 4];
        for (x, taps) in columns.iter().enumerate() {
            across[y * width + x] = blend(taps.iter().map(|&(at, share)| {
                let p = &row[at * 4..at * 4 + 4];
                ([p[2], p[1], p[0], p[3]].map(|c| f32::from(c) / 255.0), share)
            }));
        }
    }
    let mut out = vec![[0.0f32; 4]; width * height];
    for (y, taps) in rows.iter().enumerate() {
        for x in 0..width {
            out[y * width + x] = blend(
                taps.iter()
                    .map(|&(at, share)| (across[at * width + x], share)),
            );
        }
    }
    out
}

/// The art, already at its size, as a white glyph: its color turned white,
/// shaded by its lightness, and its own white details cut out so the tile
/// shows through, as macOS's Mail and Messages.
fn whiten(pixels: &mut [[f32; 4]], hue: Hue) {
    for pixel in pixels {
        let alpha = pixel[3];
        if alpha < 1.0 / 255.0 {
            *pixel = [0.0; 4];
            continue;
        }
        let [r, g, b] = [pixel[0], pixel[1], pixel[2]];
        let (_, [lightness, a, b]) = pixel_lab(&[b, g, r, alpha].map(to_byte));
        let detail = smoothstep(0.8, 0.93, lightness) * (1.0 - smoothstep(0.035, 0.08, a.hypot(b)));
        // The art's own shading, softened: parts lighter than its color show
        // a little of the tile.
        let lit = ((lightness - hue.lightness) / 0.25).clamp(0.0, 1.0);
        *pixel = [alpha * (1.0 - detail) * (1.0 - 0.3 * lit); 4];
    }
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn saturation([r, g, b]: [f32; 3]) -> f32 {
    let high = r.max(g).max(b);
    if high <= 0.0 {
        0.0
    } else {
        (high - r.min(g).min(b)) / high
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>() / 3.0).sqrt()
}

/// A premultiplied pixel's straight color and opacity.
fn straight([r, g, b, a]: [f32; 4]) -> ([f32; 3], f32) {
    if a <= 0.0 {
        ([0.0; 3], 0.0)
    } else {
        ([r, g, b].map(|c| (c / a).min(1.0)), a)
    }
}

fn repaint(pixels: &mut [[f32; 4]], paint: impl Fn([f32; 3], f32) -> ([f32; 3], f32)) {
    for pixel in pixels {
        let (colour, alpha) = straight(*pixel);
        let (colour, alpha) = paint(colour, alpha);
        *pixel = [
            colour[0] * alpha,
            colour[1] * alpha,
            colour[2] * alpha,
            alpha,
        ];
    }
}

/// How much of a pixel is the picture rather than `back`, from 0 to 1.
fn drawn(colour: [f32; 3], back: [f32; 3]) -> f32 {
    smoothstep(0.08, 0.30, apart(colour, back))
}

/// The plain color behind the picture of art that is a tile of its own, when
/// lifting it off leaves enough of a picture to be recognised.
fn background(pixels: &[[f32; 4]], width: usize) -> Option<[f32; 3]> {
    let width = width.max(1);
    let height = pixels.len() / width;
    // A ring just inside the sides, clear of rounded corners.
    let (dx, dy) = (width / 10 + 1, height / 10 + 1);
    if width <= 2 * dx || height <= 2 * dy {
        return None;
    }
    let at = |x: usize, y: usize| straight(pixels[y * width + x]).0;
    let ring: Vec<[f32; 3]> = (dx..width - dx)
        .flat_map(|x| [at(x, dy), at(x, height - 1 - dy)])
        .chain((dy..height - dy).flat_map(|y| [at(dx, y), at(width - 1 - dx, y)]))
        .collect();
    let mean: [f32; 3] =
        std::array::from_fn(|i| ring.iter().map(|c| c[i]).sum::<f32>() / ring.len() as f32);
    let near = ring.iter().filter(|&&c| apart(c, mean) < 0.16).count();
    if near * 100 < ring.len() * 85 {
        return None;
    }
    let (seen, kept) = pixels
        .iter()
        .map(|&p| straight(p))
        .filter(|&(_, alpha)| alpha > 0.5)
        .fold((0.0, 0.0), |(seen, kept), (colour, _)| {
            (seen + 1.0, kept + drawn(colour, mean))
        });
    (kept > seen * 0.03 && kept < seen * 0.75).then_some(mean)
}

/// The art as it goes on a dark tile.
fn darken(pixels: &mut [[f32; 4]], width: usize, tiled: bool) {
    if tiled {
        let Some(back) = background(pixels, width) else {
            return repaint(pixels, |colour, alpha| (mix([0.0; 3], colour, 0.74), alpha));
        };
        if luma(back) < 0.22 {
            // Dark already.
            return;
        }
        let colourful = saturation(back) > 0.3;
        return repaint(pixels, |colour, alpha| {
            let part = drawn(colour, back);
            // The color the edge pixels had before blending with the back.
            let own: [f32; 3] = std::array::from_fn(|i| {
                ((colour[i] - back[i] * (1.0 - part)) / part.max(0.25)).clamp(0.0, 1.0)
            });
            let neutral = saturation(own) < 0.18;
            // A white picture takes the color its tile had, and black ink
            // turns light.
            let own = if neutral && colourful && luma(own) > 0.65 {
                mix(back, [1.0; 3], (0.45 - luma(back)).max(0.0))
            } else if neutral && luma(own) < 0.35 {
                mix([1.0; 3], own, 0.15)
            } else {
                own
            };
            (own, alpha * part)
        });
    }
    let (count, pale) = pixels
        .iter()
        .map(|&p| straight(p))
        .filter(|&(_, alpha)| alpha > 0.5)
        .fold((0.0, 0.0), |(n, pale), (colour, _)| {
            (n + 1.0, pale + f32::from(luma(colour) > 0.4))
        });
    // A black logo would vanish into the tile. One with light parts shows by
    // those, and turning its black light would hide them.
    if pale < count * 0.04 {
        repaint(pixels, |colour, alpha| {
            if saturation(colour) < 0.25 {
                (mix([1.0; 3], colour, 0.2), alpha)
            } else {
                (colour, alpha)
            }
        });
    }
}

/// The art in light shades of `tint`.
fn tinten(pixels: &mut [[f32; 4]], width: usize, tiled: bool, tint: [u8; 3]) {
    let tint = tint.map(|c| f32::from(c) / 255.0);
    let pale = mix(tint, [1.0; 3], 0.45);
    if let Some(back) = tiled.then(|| background(pixels, width)).flatten() {
        return repaint(pixels, |colour, alpha| {
            let part = drawn(colour, back);
            (mix(pale, [1.0; 3], 0.4 + 0.6 * luma(colour)), alpha * part)
        });
    }
    // The picture's own darkest and lightest, stretched to keep its detail.
    let (low, high) = pixels
        .iter()
        .map(|&p| straight(p))
        .filter(|&(_, alpha)| alpha > 0.5)
        .map(|(colour, _)| luma(colour))
        .fold((1.0_f32, 0.0_f32), |(low, high), v| {
            (low.min(v), high.max(v))
        });
    let level = |colour| {
        if high - low < 0.08 {
            1.0
        } else {
            ((luma(colour) - low) / (high - low)).clamp(0.0, 1.0)
        }
    };
    // Art that is a tile would hide the glass, so it lets more through.
    let (dim, least) = if tiled {
        (mix(tint, [0.0; 3], 0.3), 0.55)
    } else {
        (mix(tint, [1.0; 3], 0.3), 0.5)
    };
    let most = if tiled { 0.95 } else { 1.0 };
    repaint(pixels, |colour, alpha| {
        // The darker, the more the glass shows through, which keeps the
        // light parts of a dark picture legible.
        let v = level(colour);
        (mix(dim, [1.0; 3], v), alpha * (least + (most - least) * v))
    });
}

/// For each of `target` pixels along one side, the `source` pixels it reads
/// and their shares, which add up to 1.
fn weights(source: usize, target: usize) -> Vec<Vec<(usize, f32)>> {
    let ratio = source as f32 / target as f32;
    (0..target)
        .map(|at| {
            if ratio <= 1.0 {
                // Larger: between the two nearest pixels.
                let center = ((at as f32 + 0.5) * ratio - 0.5).max(0.0);
                let first = (center.floor() as usize).min(source - 1);
                let second = (first + 1).min(source - 1);
                let share = center - first as f32;
                return vec![(first, 1.0 - share), (second, share)];
            }
            let (start, end) = (at as f32 * ratio, (at as f32 + 1.0) * ratio);
            let mut taps = Vec::with_capacity(ratio.ceil() as usize + 1);
            let mut x = start.floor() as usize;
            while (x as f32) < end && x < source {
                let covered = (end.min(x as f32 + 1.0) - start.max(x as f32)).max(0.0);
                taps.push((x, covered / ratio));
                x += 1;
            }
            taps
        })
        .collect()
}

fn blend(taps: impl Iterator<Item = ([f32; 4], f32)>) -> [f32; 4] {
    let mut sum = [0.0f32; 4];
    for (pixel, share) in taps {
        for (total, value) in sum.iter_mut().zip(pixel) {
            *total += value * share;
        }
    }
    sum
}

/// The tile, centred in its picture. A superellipse, Apple's corner, rather
/// than arcs on a square.
struct Tile {
    center: f32,
    half: f32,
}

impl Tile {
    fn new(size: f32, tile: f32) -> Self {
        Self { center: size / 2.0, half: tile / 2.0 }
    }

    /// Close to the signed distance from the edge: negative inside.
    fn distance(&self, x: f32, y: f32) -> f32 {
        let (u, v) = ((x - self.center).abs() / self.half, (y - self.center).abs() / self.half);
        let (u4, v4) = (u.powi(4), v.powi(4));
        let g = (u4 * u + v4 * v).powf(0.2);
        if g < 0.01 {
            return -self.half;
        }
        (g - 1.0) * self.half * g.powi(4) / u4.hypot(v4).max(1e-6)
    }
}

fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A premultiplied BGRA pixel's straight color (sRGB, 0..1) and OKLab, its
/// sRGB curve read from a table: a pixel costs three cube roots.
fn pixel_lab(pixel: &[u8; 4]) -> ([f32; 3], [f32; 3]) {
    static LINEAR: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let linear = LINEAR.get_or_init(|| std::array::from_fn(|c| to_linear(c as f32 / 255.0)));
    let cover = u32::from(pixel[3]).max(1);
    let straight =
        [pixel[2], pixel[1], pixel[0]].map(|c| ((u32::from(c) * 255 + cover / 2) / cover).min(255));
    (
        straight.map(|c| c as f32 / 255.0),
        linear_oklab(straight.map(|c| linear[c as usize])),
    )
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// sRGB (0..1) to OKLab.
fn oklab(rgb: [f32; 3]) -> [f32; 3] {
    linear_oklab(rgb.map(to_linear))
}

/// Linear sRGB to OKLab.
fn linear_oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab to linear sRGB, unclamped.
fn linear([lightness, a, b]: [f32; 3]) -> [f32; 3] {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

/// OKLab to sRGB (0..1), clamped.
fn srgb(lab: [f32; 3]) -> [f32; 3] {
    linear(lab).map(to_srgb)
}

/// The OKLCh color, its chroma lowered until sRGB can show it, so its hue
/// stays the art's.
fn in_gamut(lightness: f32, chroma: f32, angle: f32) -> [f32; 3] {
    let at = |chroma: f32| [lightness, chroma * angle.cos(), chroma * angle.sin()];
    let fits = |lab| linear(lab).iter().all(|c| (-0.001..=1.001).contains(c));
    if fits(at(chroma)) {
        return at(chroma);
    }
    let (mut low, mut high) = (0.0, chroma);
    for _ in 0..12 {
        let middle = (low + high) / 2.0;
        if fits(at(middle)) {
            low = middle;
        } else {
            high = middle;
        }
    }
    at(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT: Look = Look { style: Style::Light, scale: 100 };

    fn image(side: u32, f: impl Fn(u32, u32) -> Option<[u8; 3]>) -> Image {
        let data = (0..side * side)
            .flat_map(|i| f(i % side, i / side).map_or([0; 4], |[r, g, b]| [b, g, r, 255]))
            .collect();
        Image { width: side, height: side, data }
    }

    fn disc(colour: impl Fn(u32) -> [u8; 3]) -> Image {
        image(100, move |x, y| ((x as i32 - 50).pow(2) + (y as i32 - 50).pow(2) < 1500).then(|| colour(x)))
    }

    fn at(i: &Image, x: u32, y: u32) -> [u8; 4] {
        let p = ((y * i.width + x) * 4) as usize;
        [i.data[p + 2], i.data[p + 1], i.data[p], i.data[p + 3]]
    }

    #[test]
    fn tiles_leave_room_for_their_shadow() {
        let i = icon(&disc(|_| [200, 40, 40]), 120, LIGHT, Choice::Auto);
        assert_eq!(at(&i, 1, 1)[3], 0);
        let edge = at(&i, 60, 14);
        assert!(edge[0] > 230 && edge[3] == 255, "white tile right up to its edge: {edge:?}");
        let ink = at(&i, 60, 60);
        assert!(ink[0] > 150 && ink[1] < 90, "the icon keeps its colour: {ink:?}");
    }

    #[test]
    fn styles() {
        let blue = disc(|_| [20, 90, 230]);
        let on = |style, x| at(&icon(&blue, 120, Look { style, scale: 100 }, Choice::Auto), x, 60);
        let vivid = (on(Style::Vivid, 60), on(Style::Vivid, 16));
        assert!(vivid.0[0] > 220 && vivid.1[2] > vivid.1[0] + 60, "white on blue: {vivid:?}");
        assert!(on(Style::Dark, 16)[0] < 90);
        assert_eq!(on(Style::Original, 60)[3], 255);
        let glass = on(Style::Tinted([255, 0, 0]), 16);
        assert!(glass[3] < 220 && glass[0] > glass[2], "see-through red: {glass:?}");
    }

    #[test]
    fn a_square_icon_is_cut_to_the_tile() {
        let i = icon(&image(100, |x, _| Some([10, 120, if x < 50 { 40 } else { 90 }])), 120, LIGHT, Choice::Auto);
        assert_eq!(at(&i, 12, 12)[3].min(60), at(&i, 12, 12)[3], "corner is rounded off");
        assert_eq!(at(&i, 60, 14)[1], 120);
    }

    #[test]
    fn logos_only_lifts_them_off_flat_squares() {
        let look = Look { style: Style::Bare, scale: 100 };
        let cross = |back: [u8; 3], ink: [u8; 3]| {
            let i = image(100, move |x, y| Some(if (42..58).contains(&x) || (42..58).contains(&y) { if (20..80).contains(&x) && (20..80).contains(&y) { ink } else { back } } else { back }));
            let i = icon(&i, 120, look, Choice::Auto);
            (at(&i, 60, 60), at(&i, 30, 30)[3])
        };
        let (ink, corner) = cross([60, 60, 60], [255, 255, 255]);
        assert!(ink[0] > 240 && corner < 60, "white on grey stays white: {ink:?} {corner}");
        let (ink, corner) = cross([0, 99, 177], [255, 255, 255]);
        assert!(ink[2] > 150 && ink[0] < 40 && corner < 60, "white on blue turns blue: {ink:?} {corner}");
        // Nothing to lift when the picture fills its square.
        let full = icon(&image(100, |x, y| Some([(x * 2) as u8, (y * 2) as u8, 90])), 120, look, Choice::Auto);
        assert_eq!(at(&full, 20, 20)[3], 255);
    }

    #[test]
    fn a_square_with_something_on_top_keeps_it() {
        let bag = image(100, |x, y| (y >= 20 || ((30..35).contains(&x) || (65..70).contains(&x) || y < 5 && (30..70).contains(&x))).then_some([10, 60, 120]));
        let i = icon(&bag, 120, LIGHT, Choice::Auto);
        let edge = at(&i, 60, 13);
        assert!(edge[0] > 200, "on a tile, not cut to one: {edge:?}");
    }

    #[test]
    fn white_icons_stay_visible() {
        let i = icon(&disc(|_| [250, 250, 250]), 120, LIGHT, Choice::Auto);
        assert!(at(&i, 16, 60)[0] < 90);
    }

    #[test]
    fn choices_beat_the_style() {
        let icon = |c| icon(&disc(|x| [(x * 2) as u8, 200, 0]), 120, Look { style: Style::Dark, scale: 100 }, c);
        let green = at(&icon(Choice::Color([0, 200, 0])), 16, 60);
        assert!(green[1] > 150 && green[0] < 90);
        assert_eq!(at(&icon(Choice::None), 13, 13)[3], 0);
        assert_eq!(Choice::parse("NONE"), Choice::None);
        assert_eq!(Choice::parse("#0a84FF"), Choice::Color([10, 132, 255]));
        assert_eq!(Choice::parse("#12"), Choice::Auto);
        assert_eq!(Choice::parse("#ééé"), Choice::Auto);
    }

    #[test]
    fn scale_changes_the_tile_not_the_picture() {
        let width = |scale| {
            let i = icon(&disc(|_| [200, 40, 40]), 240, Look { style: Style::Light, scale }, Choice::Auto);
            assert_eq!(i.width, 240);
            (0..240).filter(|&x| at(&i, x, 120)[3] > 200).count()
        };
        assert!(width(75) < width(100) && width(100) < width(125) && width(125) < 236);
        assert_eq!(width(100), 200);
    }

    #[test]
    fn own_icons_follow_the_style() {
        let see = |o, style, c| own(o, 120, Look { style, scale: 100 }, c);
        assert!(at(&see(Own::Grid, Style::Light, Choice::Auto).0, 60, 13)[0] > 230);
        assert!(at(&see(Own::Grid, Style::Dark, Choice::Auto).0, 60, 13)[0] < 110);
        assert!(at(&see(Own::Controls, Style::Original, Choice::Auto).0, 16, 60)[0] < 140);
        assert_eq!(at(&see(Own::Controls, Style::Light, Choice::None).0, 11, 11)[3], 0);
        assert!(see(Own::Start, Style::Light, Choice::Auto).1);
        // The gear's rim shows on a light tile and on a dark one.
        let rim = |style| at(&see(Own::Gear, style, Choice::Auto).0, 60, 26)[0];
        assert!(rim(Style::Light) < 110 && rim(Style::Dark) > 140, "{} {}", rim(Style::Light), rim(Style::Dark));
        assert_eq!(at(&see(Own::Logo, Style::Dark, Choice::Auto).0, 60, 60)[3], 0, "gap between the panes");
        let look = |style| Look { style, scale: 100 };
        assert!(!blank(120, look(Style::Light), Choice::Auto).1);
        assert!(blank(120, look(Style::Dark), Choice::Auto).1);
        assert!(blank(120, look(Style::Light), Choice::Color([200, 0, 0])).1);
        assert!(!blank(120, look(Style::Dark), Choice::Color([255, 255, 255])).1);
    }

    #[test]
    fn every_sky_has_a_picture() {
        for sky in [Sky::Unknown, Sky::Sun, Sky::Moon, Sky::SunCloud, Sky::MoonCloud, Sky::Fog, Sky::Rain, Sky::Snow, Sky::Storm] {
            let inked = Own::Weather(sky).art(64).data.chunks_exact(4).filter(|p| p[3] > 200).count();
            assert!(inked > 300, "{sky:?} {inked}");
        }
    }
}
