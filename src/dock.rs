//! The dock: what is on it, how it moves and what happens when you touch it.

use crate::{
    config::{self, Config, Pin, Theme},
    ident::{self, Ident},
    layout::{self, Layout, Metrics, Slot},
    menu::{self, item, tick, Action, Entry},
    pixels::{self, Image, Look},
    render::{self, Art, Bar, Palette, Renderer, Sprite},
    setup, shell, taskbar,
    wins::{self, Win},
};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed},
        mpsc::{channel, Receiver, Sender},
    },
    time::{Instant, SystemTime},
};
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::*,
        Globalization::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::{LibraryLoader::GetModuleHandleW, Registry::*, SystemInformation::GetLocalTime},
        UI::{
            Accessibility::*,
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

pub const MSG_APPBAR: u32 = WM_APP + 1;
pub const MSG_QUIT: u32 = WM_APP + 2;
const MSG_REPLY: u32 = WM_APP + 3;
const MSG_REFRESH: u32 = WM_APP + 4;
const MSG_CONCEAL: u32 = WM_APP + 5;
const MSG_BIN: u32 = WM_APP + 6;

pub const HOST_CLASS: PCWSTR = w!("DockHost");
const INPUT_CLASS: PCWSTR = w!("DockInput");
const CANVAS_CLASS: PCWSTR = w!("DockCanvas");

const TIMER_REFRESH: usize = 1;
const TIMER_SECOND: usize = 2;
const TIMER_MENU: usize = 3;
const TIMER_BIN: usize = 4;

// At 100% scaling.
const PAD_TOP: f32 = 8.0;
const PAD_BOTTOM: f32 = 11.0;
const PAD_SIDE: f32 = 7.0;
const FLOAT: f32 = 6.0;
const SEPARATOR: f32 = 15.0;
/// Space between icons relative to their size.
const GAP: f32 = 0.14;

const HOP: f32 = 0.62;
const LINGER: f32 = 0.35;

// Documented but missing from the bindings.
const HSHELL_RUDEAPPACTIVATED: u32 = HSHELL_WINDOWACTIVATED | HSHELL_HIGHBIT;
const HSHELL_FLASH: u32 = HSHELL_REDRAW | HSHELL_HIGHBIT;

static HOST: AtomicIsize = AtomicIsize::new(0);
static INPUT: AtomicIsize = AtomicIsize::new(0);
static MENU_FOCUSED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) };
}

/// Window procedures can be re-entered while the dock is busy; those calls are
/// skipped, and whatever prompted them is picked up on the next frame.
fn with<R>(f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    DOCK.with(|d| d.try_borrow_mut().ok()?.as_mut().map(f))
}

fn post(msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(wins::hwnd(HOST.load(Relaxed))), msg, WPARAM(0), LPARAM(0));
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Launchpad,
    App,
    Line,
    Controls,
    Calendar,
    Bin,
}

struct Hop {
    since: Instant,
    /// Launching: hop until there are more windows than this. Otherwise three times.
    until_more_than: Option<usize>,
}

struct Item {
    id: u32,
    kind: Kind,
    name: String,
    pinned: bool,
    /// How to start it. Unknown for a moment after an app first appears.
    launch: Option<Pin>,
    ident: Ident,
    wins: Vec<Win>,
    sprite: Sprite,
    art: Option<Art>,
    presence: f32,
    leaving: bool,
    hop: Option<Hop>,
    /// Distance still to travel to its proper place.
    drift: (f32, f32),
}

enum Reply {
    App { id: u32, name: Option<String>, launch: Option<Pin>, image: Option<Image> },
    Bin { empty: bool, image: Option<Image> },
}

struct Press {
    id: u32,
    at: POINT,
    dragging: bool,
}

pub struct Dock {
    input: HWND,
    canvas: HWND,
    gfx: Renderer,
    cfg: Config,
    cfg_seen: Option<SystemTime>,
    items: Vec<Item>,
    next_id: u32,
    reserve: taskbar::Reserve,

    monitor: RECT,
    scale: f32,
    size: f32,
    palette: Palette,
    /// Whether the blur really shows. Unknown until the dock is on screen.
    glass: Option<bool>,
    canvas_height: f32,
    layout: Layout,

    cursor: POINT,
    hover: bool,
    left_at: Option<Instant>,
    amount: f32,
    slide: f32,
    label: Option<(u32, String, f32, f32)>,
    press: Option<Press>,
    menu_open: bool,
    fullscreen: bool,
    gone: bool,
    peek: Option<Instant>,

    input_rect: RECT,
    last: Instant,
    dirty: bool,
    seconds: u32,
    today: (u16, u16),
    bin_empty: Option<bool>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
}

fn approach(v: &mut f32, target: f32, rate: f32, dt: f32) -> bool {
    *v += (target - *v) * (1.0 - (-rate * dt).exp());
    if (*v - target).abs() < 0.003 {
        *v = target;
    }
    *v != target
}

fn system_is_dark() -> bool {
    let mut light = 1u32;
    let mut size = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut _ as _),
            Some(&mut size),
        );
    }
    light == 0
}

fn local_date(format: PCWSTR) -> String {
    let mut buf = [0u16; 128];
    unsafe {
        let t = GetLocalTime();
        GetDateFormatEx(PCWSTR::null(), Default::default(), Some(&t), format, Some(&mut buf), None);
    }
    shell::from_wide(&buf)
}

fn local_time() -> String {
    let mut buf = [0u16; 64];
    unsafe {
        let t = GetLocalTime();
        GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&t), None, Some(&mut buf));
    }
    shell::from_wide(&buf)
}

fn is_windows_11() -> bool {
    let mut buf = [0u16; 16];
    let mut size = 32u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as _),
            Some(&mut size),
        );
    }
    shell::from_wide(&buf).parse::<u32>().is_ok_and(|b| b >= 22000)
}

fn config_time() -> Option<SystemTime> {
    config::path().metadata().ok()?.modified().ok()
}

fn shift_held() -> bool {
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

/// `"C:\a b\app.exe" --flag` → program and arguments.
fn split_command(cmd: &str) -> (String, String) {
    let cmd = cmd.trim();
    let (exe, args) = match cmd.strip_prefix('"') {
        Some(rest) => rest.split_once('"').unwrap_or((rest, "")),
        None => cmd.split_once(' ').unwrap_or((cmd, "")),
    };
    (exe.into(), args.trim().into())
}

impl Dock {
    fn new(host: HWND, input: HWND, canvas: HWND, cfg: Config) -> Result<Self> {
        let (tx, rx) = channel();
        Ok(Dock {
            input,
            canvas,
            gfx: Renderer::new(canvas)?,
            cfg,
            cfg_seen: config_time(),
            items: vec![],
            next_id: 1,
            reserve: taskbar::Reserve::new(host),
            monitor: RECT::default(),
            scale: 1.0,
            size: 0.0,
            palette: Palette { dark: false, blur: false },
            glass: None,
            canvas_height: 0.0,
            layout: Layout::default(),
            cursor: POINT::default(),
            hover: false,
            left_at: None,
            amount: 0.0,
            slide: 1.0,
            label: None,
            press: None,
            menu_open: false,
            fullscreen: false,
            gone: false,
            peek: None,
            input_rect: RECT::default(),
            last: Instant::now(),
            dirty: true,
            seconds: 0,
            today: (0, 0),
            bin_empty: None,
            tx,
            rx,
        })
    }

    // ---- Contents --------------------------------------------------------------

    fn make(&mut self, kind: Kind, name: &str) -> Result<Item> {
        self.next_id += 1;
        let sprite = self.gfx.sprite()?;
        if kind == Kind::Line {
            self.gfx.set_line(&sprite)?;
        }
        Ok(Item {
            id: self.next_id,
            kind,
            name: name.into(),
            pinned: false,
            launch: None,
            ident: Ident::default(),
            wins: vec![],
            sprite,
            art: None,
            presence: 0.0,
            leaving: false,
            hop: None,
            drift: (0.0, 0.0),
        })
    }

    /// Fills the dock from the configuration, replacing whatever was there.
    fn populate(&mut self) -> Result<()> {
        for it in std::mem::take(&mut self.items) {
            self.gfx.remove(&it.sprite);
        }
        self.label = None;
        self.gfx.hide_label()?;
        if self.cfg.launchpad {
            let mut it = self.make(Kind::Launchpad, "Launchpad")?;
            it.art = Some(Art::Launchpad);
            self.items.push(it);
        }
        for pin in self.cfg.pins.clone() {
            let it = self.pin_item(pin)?;
            self.items.push(it);
        }
        let line = self.make(Kind::Line, "")?;
        self.items.push(line);
        if self.cfg.control_center {
            let mut it = self.make(Kind::Controls, "Control Center")?;
            it.art = Some(Art::Controls);
            self.items.push(it);
        }
        if self.cfg.calendar {
            let mut it = self.make(Kind::Calendar, "Calendar")?;
            it.art = Some(self.calendar());
            self.items.push(it);
        }
        let bin = self.make(Kind::Bin, "Recycle Bin")?;
        self.items.push(bin);
        self.bin_empty = None;
        self.check_bin();
        self.size = 0.0;
        self.refresh()
    }

    fn pin_item(&mut self, pin: Pin) -> Result<Item> {
        let mut it = self.make(Kind::App, &pin.name)?;
        it.pinned = true;
        it.ident = shell::identify(&pin);
        let (id, tx, target) = (it.id, self.tx.clone(), pin.target.clone());
        it.launch = Some(pin);
        shell::background(move || {
            let image = shell::icon(&target).or_else(shell::generic_icon);
            let _ = tx.send(Reply::App { id, name: None, launch: None, image });
            post(MSG_REPLY);
        });
        Ok(it)
    }

    fn running_item(&mut self, win: &Win) -> Result<Item> {
        let mut it = self.make(Kind::App, &win.title)?;
        it.ident = win.ident.clone();
        let (id, tx, win) = (it.id, self.tx.clone(), win.clone());
        shell::background(move || {
            let app = win.aumid.as_ref().map(|a| format!("{}{a}", shell::APPS)).filter(|p| shell::exists(p));
            let launch = match wins::relaunch(win.hwnd) {
                Some((cmd, name)) if app.is_none() => {
                    let (target, args) = split_command(&cmd);
                    Some(Pin { name: name.unwrap_or_else(|| win.title.clone()), target, args })
                }
                _ => app.or(win.exe.clone()).map(|target| Pin {
                    name: shell::display_name(&target).unwrap_or_else(|| win.title.clone()),
                    target,
                    args: String::new(),
                }),
            };
            let own = win.ident.is_runtime() || launch.as_ref().is_some_and(|l| !l.args.is_empty());
            let from_target = || launch.as_ref().and_then(|l| shell::icon(&l.target));
            let from_window = || shell::window_icon(win.hwnd);
            let image = if own { from_window().or_else(from_target) } else { from_target().or_else(from_window) }
                .or_else(shell::generic_icon);
            let name = launch.as_ref().map(|l| l.name.clone());
            let _ = tx.send(Reply::App { id, name, launch, image });
            post(MSG_REPLY);
        });
        Ok(it)
    }

    fn calendar(&mut self) -> Art {
        let t = unsafe { GetLocalTime() };
        self.today = (t.wMonth, t.wDay);
        Art::Calendar { month: local_date(w!("MMM")).to_uppercase(), day: t.wDay.to_string() }
    }

    fn check_bin(&self) {
        let (tx, known) = (self.tx.clone(), self.bin_empty);
        shell::background(move || {
            let empty = shell::bin_is_empty();
            if known != Some(empty) {
                let _ = tx.send(Reply::Bin { empty, image: shell::icon(shell::BIN) });
                post(MSG_REPLY);
            }
        });
    }

    fn receive(&mut self) -> Result<()> {
        while let Ok(reply) = self.rx.try_recv() {
            match reply {
                Reply::App { id, name, launch, image } => {
                    let Some(it) = self.items.iter_mut().find(|i| i.id == id) else { continue };
                    if let Some(n) = name {
                        it.name = n;
                    }
                    if launch.is_some() {
                        it.launch = launch;
                    }
                    let trimmed = image.as_ref().and_then(pixels::trim);
                    it.art = Some(match (trimmed, image) {
                        (Some(t), _) => Art::Icon { image: t.image, look: t.look },
                        (None, Some(image)) => Art::Icon { image, look: Look::Full },
                        (None, None) => Art::Launchpad,
                    });
                    self.paint(id)?;
                }
                Reply::Bin { empty, image } => {
                    self.bin_empty = Some(empty);
                    let Some(it) = self.items.iter_mut().find(|i| i.kind == Kind::Bin) else { continue };
                    if let Some(i) = image {
                        it.art = Some(Art::Bare(pixels::trim(&i).map_or(i, |t| t.image)));
                        let id = it.id;
                        self.paint(id)?;
                    }
                }
            }
        }
        self.dirty = true;
        Ok(())
    }

    fn paint(&mut self, id: u32) -> Result<()> {
        let (rest, zoomed, tiles) = (self.size, self.zoomed(), self.cfg.tiles);
        if rest == 0.0 {
            return Ok(());
        }
        if let Some(it) = self.items.iter_mut().find(|i| i.id == id) {
            if let Some(art) = &it.art {
                self.gfx.set_art(&mut it.sprite, art, rest, zoomed, tiles)?;
            }
        }
        Ok(())
    }

    /// Matches open windows to icons, adding and retiring icons as needed.
    fn refresh(&mut self) -> Result<()> {
        let mut found: Vec<Vec<Win>> = self.items.iter().map(|_| vec![]).collect();
        for win in wins::list() {
            let apps: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].kind == Kind::App).collect();
            let ids = apps.iter().map(|&i| (&self.items[i].ident, self.items[i].pinned));
            match ident::best_match(ids, &win.ident) {
                Some(n) => found[apps[n]].push(win),
                None => {
                    let it = self.running_item(&win)?;
                    let at = self.items.iter().position(|i| i.kind == Kind::Line).unwrap_or(self.items.len());
                    self.items.insert(at, it);
                    found.insert(at, vec![win]);
                }
            }
        }
        for (it, wins) in self.items.iter_mut().zip(found) {
            if it.kind == Kind::App {
                it.wins = wins;
                it.leaving = !it.pinned && it.wins.is_empty();
            }
        }
        self.fullscreen = wins::foreground_is_fullscreen(self.monitor);
        self.fit()
    }

    fn save(&mut self) {
        self.cfg.pins = self.items.iter().filter(|i| i.pinned && !i.leaving).filter_map(|i| i.launch.clone()).collect();
        let _ = self.cfg.save();
        self.cfg_seen = config_time();
    }

    // ---- Geometry ----------------------------------------------------------------

    fn zoomed(&self) -> f32 {
        if self.cfg.magnify { (self.size * self.cfg.zoomed / self.cfg.size).round() } else { self.size }
    }

    fn metrics(&self) -> Metrics {
        Metrics {
            size: self.size,
            zoomed: self.zoomed(),
            gap: (self.size * GAP).round(),
            separator: SEPARATOR * self.scale,
            pad: PAD_SIDE * self.scale,
        }
    }

    fn slots(&self) -> Vec<Slot> {
        self.items.iter().map(|i| Slot { separator: i.kind == Kind::Line, presence: i.presence }).collect()
    }

    fn bar_height(&self) -> f32 {
        (self.size + (PAD_TOP + PAD_BOTTOM) * self.scale).round()
    }

    fn middle(&self) -> f32 {
        (self.monitor.right - self.monitor.left) as f32 / 2.0
    }

    /// Screen or theme changed: work everything out afresh.
    fn relayout(&mut self) -> Result<()> {
        unsafe {
            let m = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(m, &mut info);
            self.monitor = info.rcMonitor;
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            self.scale = dx as f32 / 96.0;
        }
        let dark = match self.cfg.theme {
            Theme::Auto => system_is_dark(),
            t => t == Theme::Dark,
        };
        self.palette = Palette { dark, blur: self.glass != Some(false) && render::can_blur() };
        menu::follow_theme(dark);
        self.size = 0.0;
        self.label = None;
        self.gfx.hide_label()?;
        self.fit()
    }

    /// Shrinks the icons when there are too many for the screen.
    fn fit(&mut self) -> Result<()> {
        let staying = self.items.iter().filter(|i| i.kind != Kind::Line && !i.leaving).count();
        let wanted = self.cfg.size * self.scale;
        let swell = if self.cfg.magnify { (self.cfg.zoomed - self.cfg.size) * 3.0 * self.scale } else { 0.0 };
        let fixed = (SEPARATOR + PAD_SIDE * 2.0 + 24.0) * self.scale + swell;
        let width = (self.monitor.right - self.monitor.left) as f32;
        let size = layout::fit(wanted, GAP, staying, fixed, width).round();
        self.dirty = true;
        if size == self.size {
            return Ok(());
        }
        self.size = size;
        self.gfx.set_frame(self.bar_height(), self.scale, &self.palette)?;
        for id in self.items.iter().map(|i| i.id).collect::<Vec<_>>() {
            self.paint(id)?;
        }
        self.set_canvas();
        self.update_reserve();
        Ok(())
    }

    /// The canvas covers the screen, so an icon can be dragged anywhere. Empty
    /// parts of it cost nothing and let clicks through.
    fn set_canvas(&mut self) {
        let m = self.monitor;
        let (w, h) = (m.right - m.left, m.bottom - m.top);
        self.canvas_height = h as f32;
        unsafe {
            let _ = SetWindowPos(self.canvas, Some(HWND_TOPMOST), m.left, m.top, w, h, SWP_NOACTIVATE);
        }
    }

    fn update_reserve(&mut self) {
        if self.cfg.autohide {
            self.reserve.clear();
        } else {
            let h = self.bar_height() + FLOAT * 2.0 * self.scale;
            self.reserve.set(self.monitor, h.round() as i32);
        }
    }

    /// Cursor relative to the middle of the dock.
    fn cursor_x(&self) -> f32 {
        (self.cursor.x - self.monitor.left) as f32 - self.middle()
    }

    /// Distance from the cursor up from the bottom of the screen.
    fn cursor_up(&self) -> f32 {
        (self.monitor.bottom - self.cursor.y) as f32
    }

    fn under_cursor(&self) -> Option<usize> {
        layout::hit(&self.metrics(), &self.slots(), self.cursor_x())
    }

    fn is_over(&self) -> bool {
        let (x, up) = (self.cursor_x(), self.cursor_up());
        if up < 0.0 || x < self.layout.left || x > self.layout.right {
            return false;
        }
        if self.slide > 0.5 && !self.hover {
            return self.cfg.autohide && up <= 2.0;
        }
        let bar = self.bar_height() + FLOAT * self.scale;
        let icon = self
            .under_cursor()
            .and_then(|i| self.layout.items.get(i))
            .map_or(0.0, |p| p.size + (PAD_BOTTOM + FLOAT) * self.scale);
        up <= bar.max(icon)
    }

    // ---- One frame -----------------------------------------------------------------

    fn frame(&mut self) -> Result<()> {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.05);
        self.last = now;
        let mut moving = false;

        unsafe {
            let _ = GetCursorPos(&mut self.cursor);
        }
        let dragging = self.press.as_ref().is_some_and(|p| p.dragging);
        let away = self.fullscreen || self.peek.is_some();
        if !self.menu_open && !dragging {
            let over = !away && self.is_over();
            if self.hover && !over {
                self.left_at = Some(now);
            }
            self.hover = over;
        }

        let magnify = self.hover && self.cfg.magnify && !dragging;
        moving |= approach(&mut self.amount, magnify as u8 as f32, 16.0, dt);

        let mut hide = away;
        if self.cfg.autohide && !self.hover && !self.menu_open && !dragging {
            let lingering = self.left_at.is_some_and(|t| (now - t).as_secs_f32() < LINGER);
            moving |= lingering;
            hide |= !lingering;
        }
        moving |= approach(&mut self.slide, hide as u8 as f32, if hide { 11.0 } else { 15.0 }, dt);

        let held = self.press.as_ref().filter(|p| p.dragging).map(|p| p.id);
        let held_inside = held.is_some() && self.held_inside();
        for it in &mut self.items {
            let present = !it.leaving && (it.art.is_some() || it.kind == Kind::Line);
            let present = present && (held != Some(it.id) || held_inside);
            moving |= approach(&mut it.presence, present as u8 as f32, 13.0, dt);
            moving |= approach(&mut it.drift.0, 0.0, 14.0, dt);
            moving |= approach(&mut it.drift.1, 0.0, 14.0, dt);
        }
        let gfx = &self.gfx;
        self.items.retain(|it| {
            let keep = !it.leaving || it.presence > 0.02;
            if !keep {
                gfx.remove(&it.sprite);
            }
            keep
        });

        let m = self.metrics();
        self.layout = layout::arrange(&m, &self.slots(), self.cursor_x(), self.amount);
        let (mid, s) = (self.middle(), self.scale);
        let bar_top = self.canvas_height - FLOAT * s - self.bar_height();
        let floor = self.canvas_height - (FLOAT + PAD_BOTTOM) * s;
        self.gfx.place_bar(&Bar {
            left: mid + self.layout.left,
            width: self.layout.right - self.layout.left,
            top: bar_top,
            height: self.bar_height(),
        })?;
        let drop = self.canvas_height - bar_top + 24.0 * s;
        self.gfx.slide(self.slide * drop)?;

        let (hand_x, hand_y) = (mid + self.cursor_x(), self.canvas_height - self.cursor_up());
        for (it, p) in self.items.iter_mut().zip(&self.layout.items) {
            let mut x = mid + p.center;
            if it.kind == Kind::Line {
                self.gfx.place_line(&it.sprite, x, bar_top + 12.0 * s, self.size - 6.0 * s, s)?;
                continue;
            }
            let mut lift = 0.0;
            if let Some(hop) = &it.hop {
                let t = hop.since.elapsed().as_secs_f32();
                let done = match hop.until_more_than {
                    // An app that is already open may just come forward instead.
                    Some(n) => it.wins.len() > n || t > if n > 0 { 3.0 } else { 12.0 },
                    None => t > HOP * 3.0,
                };
                let u = (t / HOP).fract();
                lift = self.size * 0.55 * 4.0 * u * (1.0 - u);
                // Come down before stopping.
                if done && (lift < self.size * 0.08 || t > 13.0) {
                    it.hop = None;
                    lift = 0.0;
                }
                moving = true;
            }
            let (mut y, mut size) = (floor - lift + it.drift.1, p.size * it.presence);
            x += it.drift.0;
            if held == Some(it.id) {
                size = self.size * 1.12;
                (x, y) = (hand_x, hand_y + size / 2.0);
            }
            self.gfx.place(&mut it.sprite, x, y, size, self.size)?;
            let lit = !it.wins.is_empty() && held != Some(it.id) && it.presence > 0.6;
            self.gfx.place_dot(&it.sprite, lit, mid + p.center, self.canvas_height - (FLOAT + PAD_BOTTOM * 0.48) * s, s)?;
        }

        self.place_label(mid, floor, dragging)?;
        self.place_input();
        // Games run best with nothing at all on top of them.
        let gone = self.fullscreen && self.slide == 1.0;
        if gone != self.gone {
            self.gone = gone;
            let how = if gone { SW_HIDE } else { SW_SHOWNOACTIVATE };
            for h in [self.canvas, self.input] {
                unsafe {
                    let _ = ShowWindow(h, how);
                }
            }
        }
        self.dirty = moving;
        Ok(())
    }

    fn place_label(&mut self, mid: f32, floor: f32, dragging: bool) -> Result<()> {
        let target = (self.hover && !self.menu_open && !dragging && self.slide < 0.3)
            .then(|| self.under_cursor())
            .flatten()
            .filter(|&i| self.items[i].kind != Kind::Line);
        let Some(i) = target else {
            if self.label.take().is_some() {
                self.gfx.hide_label()?;
            }
            return Ok(());
        };
        let it = &self.items[i];
        let text = match it.kind {
            Kind::Calendar => format!("{}, {}", local_date(w!("dddd d MMMM")), local_time()),
            _ => it.name.clone(),
        };
        if self.label.as_ref().is_none_or(|(id, t, ..)| *id != it.id || *t != text) {
            let (w, h) = self.gfx.set_label(&text, self.scale, &self.palette)?;
            self.label = Some((it.id, text, w, h));
        }
        let (_, _, w, h) = self.label.as_ref().unwrap();
        let p = self.layout.items[i];
        let x = (mid + p.center - w / 2.0).clamp(0.0, (mid * 2.0 - w).max(0.0));
        self.gfx.place_label(x, floor - p.size - h - 7.0 * self.scale)
    }

    /// The canvas lets clicks through, so a second, invisible window sits exactly
    /// over the dock to catch them. It reaches the screen edge: slamming the
    /// mouse down has to hit an icon.
    fn place_input(&mut self) {
        let (mid, m) = (self.middle(), self.monitor);
        let up = if self.slide > 0.5 {
            if self.cfg.autohide && self.peek.is_none() && !self.fullscreen { 2.0 } else { 0.0 }
        } else if self.hover {
            (self.bar_height() + FLOAT * self.scale).max(self.zoomed() + (PAD_BOTTOM + FLOAT) * self.scale)
        } else {
            self.bar_height() + FLOAT * self.scale
        };
        let r = RECT {
            left: m.left + (mid + self.layout.left).floor() as i32,
            right: m.left + (mid + self.layout.right).ceil() as i32,
            top: m.bottom - up.ceil() as i32,
            bottom: m.bottom,
        };
        if r == self.input_rect {
            return;
        }
        self.input_rect = r;
        unsafe {
            let flags = SWP_NOACTIVATE | SWP_NOCOPYBITS;
            let _ = SetWindowPos(self.input, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
        }
    }

    // ---- Mouse -----------------------------------------------------------------------

    fn held_inside(&self) -> bool {
        self.cursor_up() < self.bar_height() + (FLOAT + 40.0) * self.scale
    }

    fn mouse_down(&mut self) {
        unsafe {
            let _ = GetCursorPos(&mut self.cursor);
        }
        let Some(i) = self.under_cursor().filter(|&i| self.items[i].kind != Kind::Line) else { return };
        let it = &self.items[i];
        let _ = it.sprite.visual.SetOpacity(0.7);
        self.press = Some(Press { id: it.id, at: self.cursor, dragging: false });
        unsafe { SetCapture(self.input) };
        self.dirty = true;
    }

    fn mouse_move(&mut self) {
        self.dirty = true;
        unsafe {
            let _ = GetCursorPos(&mut self.cursor);
        }
        let slack = 7.0 * self.scale;
        let (cursor, mut lifted) = (self.cursor, None);
        let Some(p) = &mut self.press else { return };
        if !p.dragging {
            let far = ((cursor.x - p.at.x) as f32).hypot((cursor.y - p.at.y) as f32) > slack;
            let Some(it) = self.items.iter().find(|i| i.id == p.id) else { return };
            if far && it.kind == Kind::App && it.launch.is_some() {
                p.dragging = true;
                lifted = Some(p.id);
            }
        }
        if let Some(id) = lifted {
            if let Some(it) = self.items.iter().find(|i| i.id == id) {
                let _ = it.sprite.visual.SetOpacity(1.0);
                self.gfx.raise(&it.sprite);
            }
        }
        if self.press.as_ref().is_some_and(|p| p.dragging) && self.held_inside() {
            self.make_way();
        }
    }

    /// Moves the dragged icon's slot under the cursor and lets the rest glide.
    fn make_way(&mut self) {
        let Some(id) = self.press.as_ref().map(|p| p.id) else { return };
        let Some(from) = self.items.iter().position(|i| i.id == id) else { return };
        let Some(to) = self.under_cursor().filter(|&t| t != from && self.items[t].kind == Kind::App) else { return };
        let m = self.metrics();
        let before = layout::arrange(&m, &self.slots(), 0.0, 0.0);
        let was: Vec<(u32, f32)> = self.items.iter().zip(&before.items).map(|(i, p)| (i.id, p.center)).collect();
        let it = self.items.remove(from);
        self.items.insert(to, it);
        let after = layout::arrange(&m, &self.slots(), 0.0, 0.0);
        for (it, p) in self.items.iter_mut().zip(&after.items) {
            if let Some((_, x)) = was.iter().find(|(i, _)| *i == it.id) {
                it.drift.0 += x - p.center;
            }
        }
    }

    fn mouse_up(&mut self) {
        let Some(p) = self.press.take() else { return };
        unsafe {
            let _ = ReleaseCapture();
            let _ = GetCursorPos(&mut self.cursor);
        }
        self.dirty = true;
        let Some(i) = self.items.iter().position(|i| i.id == p.id) else { return };
        let _ = self.items[i].sprite.visual.SetOpacity(1.0);
        if !p.dragging {
            if self.under_cursor() == Some(i) && self.is_over() {
                self.click(i, shift_held());
            }
            return;
        }
        if self.held_inside() {
            self.items[i].pinned = true;
        } else if self.items[i].pinned {
            self.unpin(i);
        }
        self.group_pins();
        // Fly home from wherever it was let go.
        if let Some(i) = self.items.iter().position(|i| i.id == p.id) {
            let l = layout::arrange(&self.metrics(), &self.slots(), 0.0, 0.0);
            let floor = (FLOAT + PAD_BOTTOM) * self.scale;
            self.items[i].drift = (self.cursor_x() - l.items[i].center, floor - self.cursor_up() + self.size / 2.0);
        }
        self.save();
    }

    fn unpin(&mut self, i: usize) {
        let it = &mut self.items[i];
        it.pinned = false;
        it.leaving = it.wins.is_empty();
    }

    /// Keeps pinned apps together, ahead of those that are merely running.
    fn group_pins(&mut self) {
        self.items.sort_by_key(|i| match i.kind {
            Kind::Launchpad => 0,
            Kind::App if i.pinned || i.leaving => 1,
            Kind::App => 2,
            Kind::Line => 3,
            Kind::Controls => 4,
            Kind::Calendar => 5,
            Kind::Bin => 6,
        });
    }

    fn click(&mut self, i: usize, new_window: bool) {
        let win11 = is_windows_11();
        let it = &self.items[i];
        match it.kind {
            Kind::Launchpad => shell::press(&[VK_LWIN]),
            Kind::Controls => shell::press(&[VK_LWIN, VK_A]),
            Kind::Calendar if win11 => shell::press(&[VK_LWIN, VK_N]),
            Kind::Calendar => shell::press(&[VK_LWIN, VK_MENU, VK_D]),
            Kind::Bin => shell::open(shell::BIN, ""),
            Kind::Line => {}
            Kind::App if it.wins.is_empty() || new_window => self.launch(i),
            Kind::App => {
                let front = wins::foreground().0 as isize;
                let inside = it.wins.iter().any(|w| w.hwnd == front);
                match (inside, it.wins.len()) {
                    (true, 1) if self.cfg.click_minimizes => wins::minimize(front),
                    (true, 1) => {}
                    // The one furthest back, so repeated clicks go round them all.
                    (true, _) => wins::activate(it.wins.last().unwrap().hwnd),
                    (false, _) => wins::activate(it.wins[0].hwnd),
                }
            }
        }
    }

    fn launch(&mut self, i: usize) {
        let it = &mut self.items[i];
        if let Some(l) = &it.launch {
            shell::open(&l.target, &l.args);
            it.hop = Some(Hop { since: Instant::now(), until_more_than: Some(it.wins.len()) });
            self.dirty = true;
        }
    }

    fn attention(&mut self, h: isize) {
        let front = wins::foreground().0 as isize;
        if let Some(it) = self.items.iter_mut().find(|i| i.wins.iter().any(|w| w.hwnd == h)) {
            if it.hop.is_none() && h != front {
                it.hop = Some(Hop { since: Instant::now(), until_more_than: None });
                self.dirty = true;
            }
        }
    }

    fn dropped(&mut self, files: Vec<String>) {
        unsafe {
            let _ = GetCursorPos(&mut self.cursor);
        }
        let i = self.under_cursor();
        let program = |f: &String| [".exe", ".lnk"].iter().any(|e| f.to_lowercase().ends_with(e));
        if let Some(it) = i.map(|i| &self.items[i]) {
            if it.kind == Kind::Bin {
                return shell::recycle(files);
            }
            if let Some(l) = it.launch.as_ref().filter(|l| !l.target.starts_with(shell::APPS)) {
                if !files.iter().any(program) {
                    let quoted: Vec<String> = files.iter().map(|f| format!("\"{f}\"")).collect();
                    return shell::open(&l.target, format!("{} {}", l.args, quoted.join(" ")).trim());
                }
            }
        }
        let first = self.items.iter().position(|i| i.kind == Kind::App).unwrap_or(self.cfg.launchpad as usize);
        let line = self.items.iter().position(|i| i.kind == Kind::Line).unwrap_or(0);
        let mut at = i.unwrap_or(line).clamp(first.min(line), line);
        for f in files {
            let Some(pin) = shell::adopt(&f) else { continue };
            if let Ok(it) = self.pin_item(pin) {
                self.items.insert(at, it);
                at += 1;
            }
        }
        self.group_pins();
        self.save();
        let _ = self.refresh();
    }

    // ---- Menus -----------------------------------------------------------------------

    /// What to show, and where.
    fn menu(&mut self) -> Option<(Option<u32>, i32, i32, Vec<Entry>)> {
        unsafe {
            let _ = GetCursorPos(&mut self.cursor);
        }
        let i = self.under_cursor();
        let at = i.and_then(|i| self.layout.items.get(i).copied());
        // Clear of the icon, or of its bigger neighbours when it is the line.
        let on_line = i.is_none_or(|i| self.items[i].kind == Kind::Line);
        let tallest = self.layout.items.iter().map(|p| p.size).fold(self.size, f32::max);
        let size = at.filter(|_| !on_line).map_or(tallest, |p| p.size);
        let x = at.map_or(self.cursor_x(), |p| p.center) + self.middle();
        let y = self.monitor.bottom - (size + (PAD_BOTTOM + FLOAT + 10.0) * self.scale) as i32;
        let it = i.map(|i| &self.items[i]);
        let mut list = vec![];
        match it.map(|i| i.kind) {
            Some(Kind::App) => {
                let it = it.unwrap();
                let front = wins::foreground().0 as isize;
                for w in &it.wins {
                    let mut title: String = w.title.chars().take(60).collect();
                    if title.len() < w.title.len() {
                        title.push('…');
                    }
                    list.push(tick(title, Action::Activate(w.hwnd), w.hwnd == front));
                }
                if !it.wins.is_empty() {
                    list.push(Entry::Line);
                }
                if it.launch.is_some() {
                    list.push(if it.wins.is_empty() {
                        item("Open", Action::Open)
                    } else {
                        item("New Window", Action::NewWindow)
                    });
                    list.push(if it.pinned {
                        item("Remove from Dock", Action::Unpin)
                    } else {
                        item("Keep in Dock", Action::Keep)
                    });
                }
                if self.file_of(it).is_some() {
                    list.push(item("Show in File Explorer", Action::Reveal));
                }
                if !it.wins.is_empty() {
                    list.push(Entry::Line);
                    let stuck = it.wins.iter().any(|w| wins::hung(w.hwnd));
                    list.push(if stuck { item("Force Quit", Action::ForceQuit) } else { item("Quit", Action::Quit) });
                }
            }
            Some(Kind::Bin) => {
                list.push(item("Open", Action::OpenBin));
                list.push(Entry::Item {
                    text: "Empty Recycle Bin…".into(),
                    action: Action::EmptyBin,
                    ticked: false,
                    enabled: self.bin_empty != Some(true),
                });
            }
            _ => {
                let c = &self.cfg;
                list.push(item(if c.autohide { "Turn Hiding Off" } else { "Turn Hiding On" }, Action::ToggleHiding));
                list.push(item(
                    if c.magnify { "Turn Magnification Off" } else { "Turn Magnification On" },
                    Action::ToggleMagnify,
                ));
                let sizes = [("Small", 40), ("Medium", 52), ("Large", 68)];
                list.push(Entry::Sub(
                    "Size".into(),
                    sizes.map(|(n, s)| tick(n, Action::Size(s), c.size == s as f32)).into(),
                ));
                list.push(Entry::Line);
                list.push(item("Show Tray Icons", Action::Taskbar));
                list.push(tick("Open at Login", Action::ToggleLogin, setup::opens_at_login()));
                list.push(item("Dock Settings…", Action::Settings));
                list.push(Entry::Line);
                list.push(item("Quit Dock", Action::Exit));
            }
        }
        Some((it.map(|i| i.id), self.monitor.left + x as i32, y, list))
    }

    fn file_of(&self, it: &Item) -> Option<String> {
        let running = it.wins.iter().find_map(|w| w.exe.clone()).filter(|_| it.ident.exe.is_some());
        running.or_else(|| it.launch.as_ref().map(|l| l.target.clone()).filter(|t| !t.starts_with("shell:")))
    }

    fn act(&mut self, id: Option<u32>, action: Action) {
        let i = self.items.iter().position(|i| Some(i.id) == id);
        match (action, i) {
            (Action::Activate(h), _) => wins::activate(h),
            (Action::Open | Action::NewWindow, Some(i)) => self.launch(i),
            (Action::Keep, Some(i)) => {
                self.items[i].pinned = true;
                self.group_pins();
                self.save();
            }
            (Action::Unpin, Some(i)) => {
                self.unpin(i);
                self.group_pins();
                self.save();
            }
            (Action::Reveal, Some(i)) => {
                if let Some(f) = self.file_of(&self.items[i]) {
                    shell::show_in_explorer(&f);
                }
            }
            (Action::Quit, Some(i)) => self.items[i].wins.iter().for_each(|w| wins::close(w.hwnd)),
            (Action::ForceQuit, Some(i)) => self.items[i].wins.iter().for_each(|w| wins::kill(w.hwnd)),
            (Action::OpenBin, _) => shell::open(shell::BIN, ""),
            (Action::EmptyBin, _) => shell::empty_bin(),
            (Action::ToggleHiding, _) => {
                self.cfg.autohide = !self.cfg.autohide;
                self.update_reserve();
                self.save();
            }
            (Action::ToggleMagnify, _) => {
                self.cfg.magnify = !self.cfg.magnify;
                self.size = 0.0;
                self.save();
                let _ = self.fit();
            }
            (Action::Size(s), _) => {
                self.cfg.zoomed = (self.cfg.zoomed * s as f32 / self.cfg.size).round();
                self.cfg.size = s as f32;
                self.save();
                let _ = self.fit();
            }
            (Action::ToggleLogin, _) => {
                let _ = if setup::opens_at_login() { setup::forget_login() } else { setup::install() };
            }
            (Action::Settings, _) => {
                self.save();
                shell::open("notepad.exe", &format!("\"{}\"", config::path().display()));
            }
            (Action::Taskbar, _) => {
                self.peek = Some(Instant::now());
                taskbar::reveal();
                // Puts the focus on the tray, which also slides the taskbar up.
                shell::press(&[VK_LWIN, VK_B]);
            }
            (Action::Exit, _) => post(MSG_QUIT),
            _ => {}
        }
        self.dirty = true;
    }

    // ---- Housekeeping -------------------------------------------------------------------

    fn second(&mut self) -> Result<()> {
        self.seconds = self.seconds.wrapping_add(1);
        if self.gfx.recover_if_lost()? {
            self.glass = None;
            self.relayout()?;
        }
        self.check_glass()?;
        self.reserve.renew_if_lost(self.monitor);

        if let Some(since) = self.peek {
            let front = wins::class(wins::foreground());
            let busy = taskbar::is_taskbar(wins::foreground())
                || front.contains("Xaml")
                || front.contains("Overflow")
                || front.starts_with("Windows.UI.Core")
                || front == "#32768";
            let mut p = POINT::default();
            let over = unsafe {
                let _ = GetCursorPos(&mut p);
                taskbar::is_taskbar(GetAncestor(WindowFromPoint(p), GA_ROOT))
            };
            if since.elapsed().as_secs() >= 3 && !busy && !over {
                self.peek = None;
                taskbar::conceal();
            }
            self.dirty = true;
        } else if taskbar::windows().iter().any(|&h| unsafe { IsWindowVisible(h) }.as_bool()) {
            taskbar::conceal();
        }

        let full = wins::foreground_is_fullscreen(self.monitor);
        if full != self.fullscreen {
            self.fullscreen = full;
            self.dirty = true;
        }
        self.dirty |= self.label.is_some();

        let t = unsafe { GetLocalTime() };
        if self.today != (t.wMonth, t.wDay) {
            let art = self.calendar();
            if let Some(it) = self.items.iter_mut().find(|i| i.kind == Kind::Calendar) {
                it.art = Some(art);
                let id = it.id;
                self.paint(id)?;
            }
        }

        let seen = config_time();
        if seen.is_some() && seen != self.cfg_seen {
            self.cfg_seen = seen;
            // A half-typed file is no reason to lose the dock: keep what we have.
            if let Some(Ok(c)) = Config::load() {
                if c != self.cfg {
                    self.cfg = c;
                    self.relayout()?;
                    self.populate()?;
                    self.update_reserve();
                }
            }
        }
        if self.seconds % 5 == 0 {
            self.refresh()?;
        }
        Ok(())
    }

    fn check_glass(&mut self) -> Result<()> {
        let still = self.slide == 0.0 && self.amount == 0.0 && !self.dirty && self.press.is_none();
        if self.glass.is_some() || !self.palette.blur || !still {
            return Ok(());
        }
        // The strip of glass above the icons.
        let inset = (self.bar_height() * 0.4) as i32;
        let left = self.monitor.left + (self.middle() + self.layout.left) as i32 + inset;
        let width = (self.layout.right - self.layout.left) as i32 - inset * 2;
        let y = self.monitor.bottom - (FLOAT * self.scale + self.bar_height() - 4.0 * self.scale) as i32;
        let Some(row) = shell::screen_row(left, y, width.max(1)) else { return Ok(()) };
        let real = !self.palette.is_blank_glass(&row);
        self.glass = Some(real);
        if !real {
            self.relayout()?;
        }
        Ok(())
    }

    fn shutdown(&mut self) {
        self.reserve.clear();
        taskbar::restore();
    }
}

// ---- Windows ----------------------------------------------------------------------

fn show_menu(input: HWND) {
    let Some(Some((id, x, y, entries))) = with(|d| {
        d.press = None;
        let m = d.menu();
        d.menu_open = m.is_some();
        d.dirty = true;
        m
    }) else {
        return;
    };
    let host = wins::hwnd(HOST.load(Relaxed));
    // The menu runs its own message loop; a timer keeps the dock alive meanwhile.
    MENU_FOCUSED.store(false, Relaxed);
    unsafe { SetTimer(Some(host), TIMER_MENU, 15, None) };
    let picked = menu::show(input, x, y, entries);
    unsafe {
        let _ = KillTimer(Some(host), TIMER_MENU);
    }
    with(|d| {
        d.menu_open = false;
        d.dirty = true;
        if let Some(a) = picked {
            d.act(id, a);
        }
    });
}

unsafe extern "system" fn input_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut t);
            with(Dock::mouse_move);
        }
        WM_MOUSELEAVE => {
            with(|d| d.dirty = true);
        }
        WM_LBUTTONDOWN => {
            with(Dock::mouse_down);
        }
        WM_LBUTTONUP => {
            with(Dock::mouse_up);
        }
        WM_MBUTTONUP => {
            with(|d| {
                if let Some(i) = d.under_cursor() {
                    d.click(i, true);
                }
            });
        }
        WM_RBUTTONUP => show_menu(h),
        WM_CAPTURECHANGED => {
            with(|d| {
                if let Some(p) = d.press.take() {
                    if let Some(it) = d.items.iter().find(|i| i.id == p.id) {
                        let _ = it.sprite.visual.SetOpacity(1.0);
                    }
                    d.dirty = true;
                }
            });
        }
        WM_DROPFILES => {
            let drop = HDROP(wp.0 as _);
            let files = (0..DragQueryFileW(drop, u32::MAX, None))
                .map(|i| {
                    let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                    DragQueryFileW(drop, i, Some(&mut buf));
                    shell::from_wide(&buf)
                })
                .collect();
            DragFinish(drop);
            with(|d| d.dropped(files));
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(None, IDC_ARROW).ok());
            return LRESULT(1);
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe extern "system" fn canvas_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(h, msg, wp, lp)
}

thread_local! {
    static SHELL_HOOK: u32 = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) };
    static TASKBAR_CREATED: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
}

unsafe extern "system" fn host_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        MSG_REFRESH => {
            // Windows tend to come and go in bursts.
            SetTimer(Some(h), TIMER_REFRESH, 60, None);
        }
        WM_TIMER => match wp.0 {
            TIMER_REFRESH => {
                let _ = KillTimer(Some(h), TIMER_REFRESH);
                with(Dock::refresh);
            }
            TIMER_BIN => {
                let _ = KillTimer(Some(h), TIMER_BIN);
                with(|d| d.check_bin());
            }
            TIMER_SECOND => {
                with(Dock::second);
            }
            TIMER_MENU => {
                with(Dock::frame);
                // A menu that loses focus never hears the click that should close it.
                let focused = wins::foreground() == wins::hwnd(INPUT.load(Relaxed));
                if MENU_FOCUSED.swap(focused, Relaxed) && !focused {
                    let _ = EndMenu();
                }
            }
            _ => {}
        },
        MSG_REPLY => {
            with(Dock::receive);
        }
        MSG_BIN => {
            SetTimer(Some(h), TIMER_BIN, 300, None);
        }
        MSG_CONCEAL => {
            with(|d| {
                if d.peek.is_none() {
                    taskbar::conceal();
                }
            });
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            with(|d| {
                d.reserve.clear();
                d.relayout()
            });
        }
        WM_SETTINGCHANGE => {
            let area = lp.0 != 0 && PCWSTR(lp.0 as *const u16).to_string().is_ok_and(|s| s == "ImmersiveColorSet");
            if area {
                with(Dock::relayout);
            }
        }
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_ENDSESSION if wp.0 != 0 => {
            with(Dock::shutdown);
        }
        MSG_QUIT => {
            with(Dock::shutdown);
            PostQuitMessage(0);
        }
        _ if msg == SHELL_HOOK.with(|m| *m) => match wp.0 as u32 {
            HSHELL_FLASH => {
                with(|d| d.attention(lp.0));
            }
            HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED
            | HSHELL_REDRAW => {
                post(MSG_REFRESH);
            }
            _ => {}
        },
        _ if msg == TASKBAR_CREATED.with(|m| *m) => {
            with(|d| {
                taskbar::hide();
                d.reserve.clear();
                d.update_reserve();
            });
            watch_taskbar();
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 {
        return;
    }
    match event {
        EVENT_OBJECT_SHOW if taskbar::is_taskbar(h) => post(MSG_CONCEAL),
        EVENT_OBJECT_SHOW => {}
        _ => post(MSG_REFRESH),
    }
}

/// Explorer shows its taskbar again whenever it feels like it. Notice, and undo.
fn watch_taskbar() {
    thread_local!(static HOOK: RefCell<Option<HWINEVENTHOOK>> = const { RefCell::new(None) });
    unsafe {
        let Some(&tray) = taskbar::windows().first() else { return };
        let mut pid = 0;
        GetWindowThreadProcessId(tray, Some(&mut pid));
        let new = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT);
        if let Some(old) = HOOK.replace(Some(new)) {
            let _ = UnhookWinEvent(old);
        }
    }
}

fn create(class: PCWSTR, proc: WNDPROC, ex: WINDOW_EX_STYLE) -> Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: proc, hInstance: instance, lpszClassName: class, ..Default::default() });
        CreateWindowExW(ex, class, w!("Dock"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)
    }
}

pub fn run() -> Result<()> {
    unsafe {
        let base = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED;
        let host = create(HOST_CLASS, Some(host_proc), WS_EX_TOOLWINDOW)?;
        HOST.store(host.0 as isize, Relaxed);
        let canvas = create(CANVAS_CLASS, Some(canvas_proc), base | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP)?;
        let input = create(INPUT_CLASS, Some(input_proc), base | WS_EX_ACCEPTFILES)?;
        INPUT.store(input.0 as isize, Relaxed);
        // Barely there, but enough to count as solid when the mouse asks.
        SetLayeredWindowAttributes(input, COLORREF(0), 1, LWA_ALPHA)?;
        let on = windows::core::BOOL(1);
        let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            canvas,
            windows::Win32::Graphics::Dwm::DWMWA_USE_HOSTBACKDROPBRUSH,
            &on as *const _ as _,
            4,
        );

        let mut cfg = match Config::load() {
            Some(Ok(c)) => c,
            Some(Err(e)) => {
                let text = wins::wide(&format!("Dock can't read its settings, so it is using the defaults.\n\n{e}"));
                MessageBoxW(None, &text, w!("Dock"), MB_ICONWARNING);
                Config::default()
            }
            None => {
                let mut c = Config { pins: shell::taskbar_pins(), ..Default::default() };
                if c.pins.is_empty() {
                    c.pins = shell::starter_pins();
                }
                let _ = c.save();
                c
            }
        };
        cfg.pins.dedup();

        let mut dock = Dock::new(host, input, canvas, cfg)?;
        // Only now that there is something to put in its place.
        taskbar::spawn_guard();
        taskbar::hide();
        dock.relayout()?;
        dock.populate()?;
        dock.update_reserve();
        DOCK.set(Some(dock));

        let _ = ShowWindow(canvas, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(input, SW_SHOWNOACTIVATE);
        let _ = RegisterShellHookWindow(host);
        for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)] {
            SetWinEventHook(a, b, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
        watch_taskbar();
        shell::watch_bin(host, MSG_BIN);
        SetTimer(Some(host), TIMER_SECOND, 1000, None);

        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    // Left alone, this would be torn down while the process is
                    // unloading, where graphics drivers are known to deadlock.
                    std::mem::forget(DOCK.take());
                    return Ok(());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if with(|d| d.dirty).unwrap_or(false) {
                with(Dock::frame);
                // Wait for the screen, not a timer: smooth at any refresh rate.
                if DwmFlush().is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            } else {
                let _ = WaitMessage();
            }
        }
    }
}
