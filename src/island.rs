//! The island: a small black pill in the middle of the menu bar that grows when
//! there is something to show, and on a click turns into a card.

use crate::{
    bar::{draw_battery, volume_glyph},
    media::{Button, Track},
    pixels::Image,
    render::{self, rect, rgba, rounded, Renderer},
    status::{Battery, Volume},
};
use std::time::{Duration, Instant};
use windows::{
    core::{Interface, Result, HSTRING},
    Foundation::TimeSpan,
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
    },
    UI::{
        Color,
        Composition::{Desktop::DesktopWindowTarget, *},
    },
};
use windows_numerics::{Vector2, Vector3};

/// Room around the pill in its window: it swings a little past its goal.
const SWING: f32 = 14.0;
const BARS: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub enum Flash {
    Volume(Volume),
    Power(Battery),
    Song,
}

impl Flash {
    fn lasts(&self) -> Duration {
        Duration::from_millis(match self {
            Flash::Volume(_) => 1500,
            Flash::Power(_) => 3000,
            Flash::Song => 3500,
        })
    }
}

/// What it is showing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Face {
    Rest,
    Playing,
    Volume,
    Power,
    Song,
    /// Opened: what is playing, with buttons.
    Music,
    /// Opened with nothing playing: the time and the day.
    Day,
}

impl Face {
    fn choose(open: bool, flash: Option<&Flash>, playing: bool, track: bool) -> Self {
        match (open, flash) {
            (true, _) if track => Face::Music,
            (true, _) => Face::Day,
            (_, Some(Flash::Volume(_))) => Face::Volume,
            (_, Some(Flash::Power(_))) => Face::Power,
            (_, Some(Flash::Song)) if track => Face::Song,
            _ if playing => Face::Playing,
            _ => Face::Rest,
        }
    }

    fn is_open(self) -> bool {
        matches!(self, Face::Music | Face::Day)
    }

    /// `pill`: how high it is while closed. `k`: how much bigger than drawn that
    /// is, `s`: the same for the cards, which don't grow with the menu bar.
    fn size(self, pill: f32, k: f32, s: f32) -> (f32, f32) {
        match self {
            Face::Rest => (92.0 * k, pill),
            Face::Playing => (176.0 * k, pill),
            Face::Volume | Face::Power => (216.0 * k, pill),
            Face::Song => (310.0 * k, pill),
            Face::Music => (360.0 * s, 136.0 * s),
            Face::Day => (320.0 * s, 116.0 * s),
        }
    }
}

/// A value on a spring.
#[derive(Clone, Copy, Debug, Default)]
struct Spring {
    at: f32,
    speed: f32,
}

impl Spring {
    /// Says whether it is still moving.
    fn step(&mut self, goal: f32, mut dt: f32) -> bool {
        const PULL: f32 = 300.0;
        const DRAG: f32 = 26.0;
        // In small steps, or a slow frame would fling it away.
        while dt > 0.0 {
            let t = dt.min(1.0 / 240.0);
            self.speed += ((goal - self.at) * PULL - self.speed * DRAG) * t;
            self.at += self.speed * t;
            dt -= t;
        }
        if (goal - self.at).abs() < 0.3 && self.speed.abs() < 4.0 {
            *self = Spring { at: goal, speed: 0.0 };
            return false;
        }
        true
    }
}

/// What it needs to know from outside.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub time: String,
    pub day: String,
    pub battery: Option<Battery>,
    pub win11: bool,
}

pub struct Island {
    pub hwnd: HWND,
    root: ContainerVisual,
    shape: CompositionRoundedRectangleGeometry,
    /// The face that is coming, and the one that is going.
    faces: [SpriteVisual; 2],
    fade: f32,
    waves: Vec<SpriteVisual>,
    wave_ink: CompositionColorBrush,
    waving: bool,

    pub track: Option<Track>,
    /// The song that was announced last.
    sung: Option<Track>,
    cover: Option<Image>,
    tone: [u8; 3],
    flash: Option<(Flash, Instant)>,
    pub open: bool,
    left: Option<Instant>,
    over: Option<Button>,

    face: Face,
    now: Now,
    drawn: Option<(Face, u64)>,
    width: Spring,
    height: Spring,
    /// Middle and top on the screen, height closed, and the two scales.
    place: (i32, i32, f32, f32, f32),
    window: RECT,
    buttons: Vec<(Button, D2D_RECT_F)>,
    _target: DesktopWindowTarget,
}

/// The colour a picture is remembered by: bright enough to show on black.
fn tone(img: &Image) -> [u8; 3] {
    let (mut sum, mut all) = ([0f32; 3], 0.001f32);
    for p in img.data.chunks_exact(4).step_by(17) {
        let c = [p[2] as f32, p[1] as f32, p[0] as f32];
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let weight = (hi - lo) / 255.0 * (hi / 255.0) + 0.01;
        (0..3).for_each(|i| sum[i] += c[i] * weight);
        all += weight;
    }
    let c = sum.map(|v| v / all);
    let k = 225.0 / c.iter().fold(1.0f32, |a, &b| a.max(b));
    c.map(|v| (v * k + 18.0).min(255.0) as u8)
}

fn clock(t: Duration) -> String {
    let s = t.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl Island {
    pub fn new(gfx: &Renderer, hwnd: HWND) -> Result<Self> {
        let c = &gfx.compositor;
        let target = render::target(c, hwnd)?;
        let (root, shape) = (c.CreateContainerVisual()?, c.CreateRoundedRectangleGeometry()?);
        target.SetRoot(&root)?;
        root.SetClip(&c.CreateGeometricClipWithGeometry(&shape)?)?;
        let black = c.CreateSpriteVisual()?;
        black.SetBrush(&c.CreateColorBrushWithColor(Color { A: 255, R: 0, G: 0, B: 0 })?)?;
        black.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        root.Children()?.InsertAtTop(&black)?;
        let faces = [c.CreateSpriteVisual()?, c.CreateSpriteVisual()?];
        for f in &faces {
            root.Children()?.InsertAtTop(f)?;
        }
        let wave_ink = c.CreateColorBrush()?;
        let mut waves = vec![];
        for _ in 0..BARS {
            let v = c.CreateSpriteVisual()?;
            v.SetBrush(&wave_ink)?;
            v.SetOpacity(0.0)?;
            root.Children()?.InsertAtTop(&v)?;
            waves.push(v);
        }
        Ok(Island {
            hwnd,
            root,
            shape,
            faces,
            fade: 1.0,
            waves,
            wave_ink,
            waving: false,
            track: None,
            sung: None,
            cover: None,
            tone: [255; 3],
            flash: None,
            open: false,
            left: None,
            over: None,
            face: Face::Rest,
            now: Now::default(),
            drawn: None,
            width: Spring::default(),
            height: Spring::default(),
            place: Default::default(),
            window: RECT::default(),
            buttons: vec![],
            _target: target,
        })
    }

    /// `x`, `top`: the middle of its upper edge, on the screen.
    pub fn put(&mut self, x: i32, top: i32, pill: f32, k: f32, scale: f32) {
        if self.place != (x, top, pill, k, scale) {
            self.place = (x, top, pill, k, scale);
            self.drawn = None;
            self.window = RECT::default();
        }
    }

    pub fn tell(&mut self, now: Now) {
        if self.now != now {
            self.now = now;
            if self.face.is_open() || self.face == Face::Power {
                self.drawn = None;
            }
        }
    }

    pub fn flash(&mut self, f: Flash) {
        self.flash = Some((f, Instant::now()));
        self.drawn = None;
    }

    pub fn set_track(&mut self, t: Option<Track>) {
        // Once for every song, and only once it is heard.
        let playing = t.as_ref().filter(|t| t.playing);
        if playing.is_some_and(|t| self.sung.as_ref().is_none_or(|s| !t.same_song(s))) {
            self.sung = t.clone();
            self.flash(Flash::Song);
        }
        self.track = t;
        self.drawn = None;
    }

    pub fn set_cover(&mut self, c: Option<Image>) {
        self.tone = c.as_ref().map_or([255; 3], tone);
        self.cover = c;
        self.drawn = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.left = None;
    }

    /// `x`, `y`: within its window.
    pub fn hover(&mut self, at: Option<(f32, f32)>) {
        self.left = if at.is_none() { self.left.or(Some(Instant::now())) } else { None };
        let over = at.and_then(|(x, y)| self.button_at(x, y));
        if over != self.over {
            self.over = over;
            self.drawn = None;
        }
    }

    /// Whether a button was hit, and otherwise opens or closes.
    pub fn click(&mut self, x: f32, y: f32) -> Option<Button> {
        let hit = self.button_at(x, y);
        if hit.is_none() {
            self.open = !self.open;
            self.flash = None;
        }
        hit
    }

    fn button_at(&self, x: f32, y: f32) -> Option<Button> {
        let left = (self.window.right - self.window.left) as f32 / 2.0 - self.width.at / 2.0;
        let (x, y) = (x - left, y);
        let inside = |r: &D2D_RECT_F| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        self.buttons.iter().find(|b| self.face == Face::Music && inside(&b.1)).map(|b| b.0)
    }

    /// Says whether there is more to come. `place`: its window has to go there.
    pub fn frame(&mut self, gfx: &Renderer, dt: f32, mut place: impl FnMut(RECT)) -> Result<bool> {
        let (x, top, pill, k, s) = self.place;
        if self.flash.as_ref().is_some_and(|(f, at)| at.elapsed() > f.lasts()) {
            self.flash = None;
        }
        if self.open && self.left.is_some_and(|t| t.elapsed() > Duration::from_millis(600)) {
            self.close();
        }
        let playing = self.track.as_ref().is_some_and(|t| t.playing);
        let face = Face::choose(self.open, self.flash.as_ref().map(|f| &f.0), playing, self.track.is_some());
        let changed = face != self.face;
        self.face = face;
        // While the card is open, its clock runs.
        let second = match (&self.track, face) {
            (Some(t), Face::Music) => t.now().as_secs(),
            _ => 0,
        };
        if self.drawn != Some((face, second)) {
            if changed {
                self.faces.swap(0, 1);
                self.fade = 0.0;
            }
            self.draw(gfx)?;
            self.drawn = Some((face, second));
        }

        let (w, h) = face.size(pill, k, s);
        if self.width.at == 0.0 {
            (self.width.at, self.height.at) = (w, h);
        }
        let mut moving = self.width.step(w, dt) | self.height.step(h, dt);
        if self.fade < 1.0 {
            self.fade = (self.fade + dt * 6.0).min(1.0);
            moving = true;
        }
        self.faces[0].SetOpacity((self.fade * 1.6 - 0.6).max(0.0))?;
        self.faces[1].SetOpacity((1.0 - self.fade * 2.5).max(0.0))?;

        // Its window is as large as it gets on the way, and no larger than
        // needed once it is there: whatever it covers can't be clicked.
        let swing = if moving { SWING * s } else { 0.0 };
        let (ww, wh) = (w.max(self.width.at) + swing * 2.0, h.max(self.height.at) + swing);
        let half = (ww / 2.0).ceil() as i32;
        let want = RECT { left: x - half, top, right: x + half, bottom: top + wh.ceil() as i32 };
        if want != self.window {
            self.window = want;
            place(want);
        }
        let (w, h) = (self.width.at.max(1.0), self.height.at.max(1.0));
        self.root.SetSize(Vector2 { X: w, Y: h })?;
        self.root.SetOffset(Vector3 { X: half as f32 - w / 2.0, Y: 0.0, Z: 0.0 })?;
        self.shape.SetSize(Vector2 { X: w, Y: h })?;
        let r = (h / 2.0).min(30.0 * s);
        self.shape.SetCornerRadius(Vector2 { X: r, Y: r })?;
        for f in &self.faces {
            f.SetOffset(Vector3 { X: ((w - f.Size()?.X) / 2.0).round(), Y: 0.0, Z: 0.0 })?;
        }
        self.wave(gfx, playing, w, pill, k, s)?;
        // Things that end by themselves.
        Ok(moving || self.flash.is_some() || (self.open && self.left.is_some()))
    }

    /// While the music card is open, somebody has to look at the clock.
    pub fn ticks(&self) -> bool {
        self.face == Face::Music && self.track.as_ref().is_some_and(|t| t.playing)
    }

    /// The dancing bars. The compositor moves them by itself.
    fn wave(&mut self, gfx: &Renderer, playing: bool, w: f32, pill: f32, k: f32, s: f32) -> Result<()> {
        let show = matches!(self.face, Face::Playing | Face::Song | Face::Music);
        let (x, mid, k) = match self.face {
            Face::Music => (w - 44.0 * s, 38.0 * s, s * 1.4),
            _ => (w - 12.0 * k - 17.0 * k, pill / 2.0, k),
        };
        let [r, g, b] = self.tone;
        self.wave_ink.SetColor(Color { A: 255, R: r, G: g, B: b })?;
        for (i, v) in self.waves.iter().enumerate() {
            let size = Vector2 { X: 2.6 * k, Y: 13.0 * k };
            v.SetSize(size)?;
            v.SetCenterPoint(Vector3 { X: size.X / 2.0, Y: size.Y / 2.0, Z: 0.0 })?;
            v.SetOffset(Vector3 { X: x + i as f32 * 4.6 * k, Y: mid - size.Y / 2.0, Z: 0.0 })?;
            v.SetOpacity(if show { self.fade } else { 0.0 })?;
        }
        let dance = show && playing;
        if dance == self.waving {
            return Ok(());
        }
        self.waving = dance;
        for (i, v) in self.waves.iter().enumerate() {
            if !dance {
                v.StopAnimation(&HSTRING::from("Scale.Y"))?;
                v.SetScale(Vector3 { X: 1.0, Y: 0.25, Z: 1.0 })?;
                continue;
            }
            let a = gfx.compositor.CreateScalarKeyFrameAnimation()?;
            let steps: [&[f32]; BARS] =
                [&[0.3, 0.8, 0.45, 1.0, 0.3], &[0.6, 0.25, 0.95, 0.4, 0.6], &[0.9, 0.45, 0.7, 0.25, 0.9], &[0.35, 0.7, 0.3, 0.6, 0.35]];
            for (n, y) in steps[i].iter().enumerate() {
                a.InsertKeyFrame(n as f32 / 4.0, *y)?;
            }
            a.SetDuration(TimeSpan { Duration: [11_000_000, 9_000_000, 12_500_000, 10_000_000][i] })?;
            a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            v.StartAnimation(&HSTRING::from("Scale.Y"), &a)?;
        }
        Ok(())
    }

    fn draw(&mut self, gfx: &Renderer) -> Result<()> {
        let (_, _, pill, k, s) = self.place;
        let (w, h) = self.face.size(pill, k, s);
        let mut buttons = vec![];
        let win11 = self.now.win11;
        let brush = gfx.paint(w, h, |c| {
            let white = |a: f32| rgba(255, 255, 255, a);
            let fill = |r: D2D_RECT_F, radius: f32, ink: D2D1_COLOR_F| -> Result<()> {
                unsafe { c.FillRoundedRectangle(&rounded(r, radius), &c.CreateSolidColorBrush(&ink, None)?) };
                Ok(())
            };
            let cover = |r: D2D_RECT_F, radius: f32| -> Result<()> {
                match &self.cover {
                    Some(img) => unsafe {
                        // The middle of it, as a square with round corners.
                        let (iw, ih) = (img.width as f32, img.height as f32);
                        let k = (r.right - r.left) / iw.min(ih);
                        let b: ID2D1Bitmap = gfx.bitmap(c, img)?.cast()?;
                        let brush = c.CreateBitmapBrush(&b, None, None)?;
                        let mut m = windows_numerics::Matrix3x2::identity();
                        (m.M11, m.M22) = (k, k);
                        m.M31 = r.left - (iw * k - (r.right - r.left)) / 2.0;
                        m.M32 = r.top - (ih * k - (r.bottom - r.top)) / 2.0;
                        brush.SetTransform(&m);
                        c.FillRoundedRectangle(&rounded(r, radius), &brush);
                        Ok(())
                    },
                    None => {
                        fill(r, radius, white(0.16))?;
                        gfx.glyph(c, "\u{E8D6}", (r.right - r.left) * 0.5, r, white(0.8), win11)
                    }
                }
            };
            let text = 13.0 * k;
            let side = pill - 8.0 * k;
            match self.face {
                Face::Rest => {}
                Face::Playing => cover(rect(8.0 * k, 4.0 * k, side, side), 4.0 * k)?,
                Face::Song => {
                    cover(rect(8.0 * k, 4.0 * k, side, side), 4.0 * k)?;
                    if let Some(t) = &self.track {
                        let words = if t.artist.is_empty() { t.title.clone() } else { format!("{} · {}", t.title, t.artist) };
                        gfx.line(c, &words, text, 500, rect(side + 18.0 * k, 0.0, w - side - 58.0 * k, pill), white(0.95), 0.0)?;
                    }
                }
                Face::Volume => {
                    if let Some((Flash::Volume(v), _)) = &self.flash {
                        gfx.glyph(c, volume_glyph(*v), 14.0 * k, rect(10.0 * k, 0.0, 20.0 * k, pill), white(0.95), win11)?;
                        let (x, wide, thick) = (40.0 * k, w - 92.0 * k, 5.0 * k);
                        fill(rect(x, (pill - thick) / 2.0, wide, thick), thick / 2.0, white(0.25))?;
                        let level = wide * v.percent as f32 / 100.0;
                        if level > 0.0 && !v.muted {
                            fill(rect(x, (pill - thick) / 2.0, level.max(thick), thick), thick / 2.0, white(1.0))?;
                        }
                        gfx.line(c, &v.percent.to_string(), text, 600, rect(w - 48.0 * k, 0.0, 34.0 * k, pill), white(0.95), 1.0)?;
                    }
                }
                Face::Power => {
                    if let Some((Flash::Power(b), _)) = &self.flash {
                        let words = match b {
                            Battery { plugged: true, percent: 100 } => "Charged",
                            Battery { plugged: true, .. } => "Charging",
                            Battery { percent: 0..=20, .. } => "Low battery",
                            _ => "On battery",
                        };
                        gfx.line(c, words, text, 500, rect(16.0 * k, 0.0, 110.0 * k, pill), white(0.95), 0.0)?;
                        gfx.line(c, &format!("{}%", b.percent), text, 600, rect(w - 92.0 * k, 0.0, 46.0 * k, pill), white(0.95), 1.0)?;
                        draw_battery(c, *b, w - 39.0 * k, pill / 2.0, 23.0 * k, white(0.95))?;
                    }
                }
                Face::Music => {
                    let Some(t) = &self.track else { return Ok(()) };
                    cover(rect(16.0 * s, 16.0 * s, 48.0 * s, 48.0 * s), 9.0 * s)?;
                    let room = w - 76.0 * s - 58.0 * s;
                    gfx.line(c, &t.title, 14.0 * s, 650, rect(76.0 * s, 18.0 * s, room, 22.0 * s), white(0.96), 0.0)?;
                    gfx.line(c, &t.artist, 12.5 * s, 400, rect(76.0 * s, 39.0 * s, room, 20.0 * s), white(0.6), 0.0)?;
                    if !t.length.is_zero() {
                        let (now, y) = (t.now(), 80.0 * s);
                        let line = rect(58.0 * s, y - 2.0 * s, w - 116.0 * s, 4.0 * s);
                        fill(line, 2.0 * s, white(0.22))?;
                        let part = now.as_secs_f32() / t.length.as_secs_f32() * (line.right - line.left);
                        fill(D2D_RECT_F { right: line.left + part.max(4.0 * s), ..line }, 2.0 * s, white(0.9))?;
                        let times = [(clock(now), 10.0 * s, 0.0), (format!("-{}", clock(t.length - now)), w - 58.0 * s, 1.0)];
                        for (words, x, right) in times {
                            let r = rect(x + 6.0 * s * (1.0 - right), y - 9.0 * s, 42.0 * s, 18.0 * s);
                            gfx.line(c, &words, 11.0 * s, 500, r, white(0.55), right)?;
                        }
                    }
                    let play = if t.playing { "\u{F8AE}" } else { "\u{F5B0}" };
                    for (i, (b, glyph, on)) in
                        [(Button::Back, "\u{F8AC}", t.back), (Button::Play, play, true), (Button::Next, "\u{F8AD}", t.next)].into_iter().enumerate()
                    {
                        let side = 36.0 * s;
                        let r = rect(w / 2.0 + (i as f32 - 1.0) * 58.0 * s - side / 2.0, 93.0 * s, side, side);
                        if on && self.over == Some(b) {
                            fill(r, side / 2.0, white(0.14))?;
                        }
                        gfx.glyph(c, glyph, if b == Button::Play { 21.0 } else { 17.0 } * s, r, white(if on { 0.95 } else { 0.3 }), win11)?;
                        if on {
                            buttons.push((b, r));
                        }
                    }
                }
                Face::Day => {
                    let left = 24.0 * s;
                    gfx.line(c, &self.now.time, 40.0 * s, 600, rect(left, 14.0 * s, w - left * 2.0, 52.0 * s), white(0.97), 0.0)?;
                    gfx.line(c, &self.now.day, 14.0 * s, 500, rect(left, 70.0 * s, w - left * 2.0, 22.0 * s), white(0.62), 0.0)?;
                    if let Some(b) = self.now.battery {
                        gfx.line(c, &format!("{}%", b.percent), 13.0 * s, 600, rect(w - 118.0 * s, 28.0 * s, 58.0 * s, 24.0 * s), white(0.9), 1.0)?;
                        draw_battery(c, b, w - 52.0 * s, 40.0 * s, 26.0 * s, white(0.95))?;
                    }
                }
            }
            Ok(())
        })?;
        self.buttons = buttons;
        self.faces[0].SetBrush(&brush)?;
        self.faces[0].SetSize(Vector2 { X: w.ceil(), Y: h.ceil() })
    }

    /// For the report.
    pub fn describe(&self) -> String {
        format!("{:?} {:.0}x{:.0}", self.face, self.width.at, self.height.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn springs_arrive() {
        let mut s = Spring { at: 90.0, speed: 0.0 };
        let mut top = 0f32;
        let frames = (0..240).take_while(|_| s.step(360.0, 1.0 / 60.0)).inspect(|_| top = top.max(0.0)).count();
        assert!((10..90).contains(&frames), "{frames}");
        assert_eq!(s.at, 360.0);
        let mut slow = Spring { at: 90.0, speed: 0.0 };
        slow.step(360.0, 2.0);
        assert!((slow.at - 360.0).abs() < 1.0, "one long frame: {}", slow.at);
    }
}
