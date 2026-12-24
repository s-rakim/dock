//! The menu bar along the top: the Windows menu, the app in front, and what the
//! right end of a taskbar is for.

use crate::{
    render::{self, rect, rgba, rounded, Renderer},
    status::{Battery, Network, Status, Volume},
    tray,
};
use windows::{
    core::{Interface, Result},
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
    },
    UI::Composition::{Desktop::DesktopWindowTarget, *},
};
use windows_numerics::Vector2;

/// Everything is drawn for this height, and grows and shrinks with it.
pub const HEIGHT: f32 = 28.0;
pub const SMALLEST: f32 = 22.0;
pub const LARGEST: f32 = 64.0;
/// How strong the shade behind the writing is along the very top. Wallpapers can
/// be busy, and this keeps the bar readable on all of them.
fn shade(white: bool) -> f32 {
    if white { 0.34 } else { 0.46 }
}

/// How bright the wallpaper is, given how bright the bar's top row is with the
/// shade over it. Both from 0 to 255.
pub fn unshaded(seen: f32, white: bool) -> f32 {
    let (a, shade) = (shade(white), if white { 0.0 } else { 255.0 });
    ((seen - shade * a) / (1.0 - a)).clamp(0.0, 255.0)
}

/// The bottom edge that can be dragged.
pub const GRIP: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Start,
    App,
    Hidden,
    /// A tray icon, by its place among them.
    Tray(usize),
    Battery,
    Network,
    Volume,
    Clock,
}

/// All that decides what the bar looks like.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub width: f32,
    pub height: f32,
    /// How much bigger than drawn.
    pub k: f32,
    pub white: bool,
    pub win11: bool,
    /// Empty where it isn't wanted.
    pub app: String,
    pub clock: String,
    pub hidden: bool,
    pub tray: Vec<u64>,
    pub status: Option<Status>,
    pub over: Option<Spot>,
}

pub struct Bar {
    pub hwnd: HWND,
    pub shown: Option<Look>,
    face: SpriteVisual,
    spots: Vec<(Spot, f32, f32)>,
    _target: DesktopWindowTarget,
}

fn network_glyph(n: Network) -> (&'static str, f32) {
    match n {
        Network::Offline => ("\u{F384}", 0.75),
        Network::Airplane => ("\u{E709}", 1.0),
        Network::Cable => ("\u{E839}", 1.0),
        // Connected to something that leads nowhere: there, but faint.
        Network::Wifi { online: false, .. } => ("\u{E701}", 0.45),
        Network::Wifi { bars: 1, .. } => ("\u{E872}", 1.0),
        Network::Wifi { bars: 2, .. } => ("\u{E873}", 1.0),
        Network::Wifi { bars: 3, .. } => ("\u{E874}", 1.0),
        Network::Wifi { .. } => ("\u{E701}", 1.0),
    }
}

pub fn volume_glyph(v: Volume) -> &'static str {
    match v.percent {
        _ if v.muted => "\u{E74F}",
        0 => "\u{E992}",
        1..=33 => "\u{E993}",
        34..=66 => "\u{E994}",
        _ => "\u{E995}",
    }
}

/// A battery lying on its side, `w` wide without the knob.
pub fn draw_battery(c: &ID2D1DeviceContext, b: Battery, x: f32, mid: f32, w: f32, ink: D2D1_COLOR_F) -> Result<()> {
    unsafe {
        let (h, line) = (w * 0.5, w * 0.05);
        let brush = |i: D2D1_COLOR_F| c.CreateSolidColorBrush(&i, None);
        let shell = rounded(rect(x, mid - h / 2.0, w, h), h * 0.32);
        c.DrawRoundedRectangle(&shell, &brush(D2D1_COLOR_F { a: ink.a * 0.5, ..ink })?, line, None);
        let knob = rounded(rect(x + w + line * 1.4, mid - h * 0.17, w * 0.065, h * 0.34), w * 0.03);
        c.FillRoundedRectangle(&knob, &brush(D2D1_COLOR_F { a: ink.a * 0.5, ..ink })?);
        let level = match b.percent {
            _ if b.plugged => rgba(48, 209, 88, 1.0),
            0..=20 => rgba(255, 69, 58, 1.0),
            _ => ink,
        };
        let (gap, full) = (line * 1.7, w - line * 3.4);
        let part = rect(x + gap, mid - h / 2.0 + gap, (full * b.percent as f32 / 100.0).max(line * 2.0), h - gap * 2.0);
        c.FillRoundedRectangle(&rounded(part, h * 0.17), &brush(level)?);
    }
    Ok(())
}

impl Bar {
    pub fn new(gfx: &Renderer, hwnd: HWND) -> Result<Self> {
        let target = render::target(&gfx.compositor, hwnd)?;
        let face = gfx.compositor.CreateSpriteVisual()?;
        target.SetRoot(&face)?;
        Ok(Bar { hwnd, shown: None, face, spots: vec![], _target: target })
    }

    pub fn at(&self, x: f32) -> Option<Spot> {
        self.spots.iter().find(|s| x >= s.1 && x < s.2).map(|s| s.0)
    }

    /// Left and right of something on the bar.
    pub fn span(&self, spot: Spot) -> Option<(f32, f32)> {
        self.spots.iter().find(|s| s.0 == spot).map(|s| (s.1, s.2))
    }

    pub fn draw(&mut self, gfx: &Renderer, look: Look, tray: &[tray::Icon]) -> Result<()> {
        if self.shown.as_ref() == Some(&look) {
            return Ok(());
        }
        let (h, k) = (look.height, look.k);
        let (text, icon, pad, edge) = (13.0 * k, 14.0 * k, 8.0 * k, 10.0 * k);
        let mut spots = vec![];
        // From the left.
        let mut x = edge;
        spots.push((Spot::Start, x, x + icon + pad * 2.0));
        x += icon + pad * 2.0;
        if !look.app.is_empty() {
            let w = gfx.width(&look.app, text, 650)?.min(look.width * 0.25);
            spots.push((Spot::App, x, x + w + pad * 2.0));
        }
        // From the right.
        let mut x = look.width - edge;
        let mut put = |spot, w: f32| {
            spots.push((spot, x - w - pad * 2.0, x));
            x -= w + pad * 2.0;
        };
        if !look.clock.is_empty() {
            put(Spot::Clock, gfx.width(&look.clock, text, 500)?);
        }
        let percent = |b: &Battery| format!("{}%", b.percent);
        if let Some(s) = &look.status {
            if s.volume.is_some() {
                put(Spot::Volume, icon);
            }
            put(Spot::Network, icon);
            if let Some(b) = &s.battery {
                put(Spot::Battery, gfx.width(&percent(b), text * 0.92, 500)? + 5.0 * k + 26.0 * k);
            }
        }
        for i in (0..look.tray.len()).rev() {
            put(Spot::Tray(i), icon);
        }
        if look.hidden {
            put(Spot::Hidden, icon * 0.8);
        }

        let level = if look.white { 255 } else { 0 };
        let brush = gfx.paint(look.width, h, |c| {
            unsafe {
                let (tone, a) = (if look.white { 0 } else { 255 }, shade(look.white));
                let stops = [(0.0, a), (0.6, a * 0.62), (1.0, 0.0)]
                    .map(|(position, a)| D2D1_GRADIENT_STOP { position, color: rgba(tone, tone, tone, a) });
                let down = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: 0.0, Y: 1.0 },
                    endPoint: Vector2 { X: 0.0, Y: h },
                };
                let rt: ID2D1RenderTarget = c.cast()?;
                let stops = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                c.FillRectangle(&rect(0.0, 0.0, look.width, h), &c.CreateLinearGradientBrush(&down, None, &stops)?);
            }
            let write = |s: &str, r: D2D_RECT_F, size: f32, weight: i32, glyph: bool, a: f32| -> Result<()> {
                let put = |r, ink| if glyph { gfx.glyph(c, s, size, r, ink, look.win11) } else { gfx.line(c, s, size, weight, r, ink, 0.0) };
                if look.white {
                    // Wallpapers have bright spots.
                    let below = D2D_RECT_F { top: r.top + k, bottom: r.bottom + k, ..r };
                    put(below, rgba(0, 0, 0, 0.42 * a))?;
                }
                put(r, rgba(level, level, level, 0.94 * a))
            };
            for &(spot, l, r) in &spots {
                let all = rect(l, 2.0 * k, r - l, h - 4.0 * k);
                if look.over == Some(spot) {
                    let glow = rgba(level, level, level, if look.white { 0.20 } else { 0.10 });
                    unsafe { c.FillRoundedRectangle(&rounded(all, 6.0 * k), &c.CreateSolidColorBrush(&glow, None)?) };
                }
                let inner = rect(l + pad, 0.0, r - l - pad * 2.0, h);
                match spot {
                    Spot::Start => {
                        let (side, gap) = (6.0 * k, 1.2 * k);
                        let (x, y) = (inner.left + (icon - side * 2.0 - gap) / 2.0, (h - side * 2.0 - gap) / 2.0);
                        for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let one = rect(x + i as f32 * (side + gap), y + j as f32 * (side + gap), side, side);
                            let ink = rgba(level, level, level, 0.94);
                            unsafe { c.FillRoundedRectangle(&rounded(one, 0.8 * k), &c.CreateSolidColorBrush(&ink, None)?) };
                        }
                    }
                    Spot::App => write(&look.app, inner, text, 650, false, 1.0)?,
                    Spot::Clock => write(&look.clock, D2D_RECT_F { right: inner.right + pad, ..inner }, text, 500, false, 1.0)?,
                    Spot::Tray(i) => {
                        if let Some(t) = tray.get(i) {
                            let side = icon * 1.1;
                            let to = rect((l + r - side) / 2.0, (h - side) / 2.0, side, side);
                            let bmp = gfx.bitmap(c, &t.image)?;
                            unsafe { c.DrawBitmap(&bmp, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
                        }
                    }
                    Spot::Hidden => write("\u{E70D}", inner, icon * 0.72, 400, true, 1.0)?,
                    Spot::Network => {
                        let (glyph, a) = network_glyph(look.status.as_ref().map_or(Network::Offline, |s| s.network));
                        write(glyph, inner, icon, 400, true, a)?;
                    }
                    Spot::Volume => {
                        if let Some(v) = look.status.as_ref().and_then(|s| s.volume) {
                            write(volume_glyph(v), inner, icon, 400, true, 1.0)?;
                        }
                    }
                    Spot::Battery => {
                        if let Some(b) = look.status.as_ref().and_then(|s| s.battery) {
                            write(&percent(&b), inner, text * 0.92, 500, false, 1.0)?;
                            draw_battery(c, b, inner.right - 26.0 * k, h / 2.0, 23.0 * k, rgba(level, level, level, 0.94))?;
                        }
                    }
                }
            }
            Ok(())
        })?;
        self.face.SetBrush(&brush)?;
        self.face.SetSize(Vector2 { X: look.width.ceil(), Y: h.ceil() })?;
        self.spots = spots;
        self.shown = Some(look);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_through_its_own_shade() {
        for (white, tone) in [(true, 0.0), (false, 255.0)] {
            for real in [0.0, 90.0, 170.0, 255.0f32] {
                let seen = real * (1.0 - shade(white)) + tone * shade(white);
                assert!((unshaded(seen, white) - real).abs() < 0.01);
            }
        }
    }
}
