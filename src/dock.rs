//! The dock: what is on it, how it moves and what happens when you touch it.

use crate::{
    bar::{self, Spot},
    apps, note,
    art::{self, Art},
    config::{self, Background, Config, ControlsIcon, Degrees, Hiding, Pin, Place, Previews, StartIcon, Theme},
    flyout,
    ident::{self, Ident},
    island::{Flash, Island, Now},
    layout::{self, Layout, Metrics, Slot},
    media,
    net,
    menu::{self, item, tick, Action, Entry},
    pixels::Image,
    render::{self, Bar, Cell, Palette, Panel, Renderer, Sprite, PANEL_MARGIN},
    settings, setup, shell, taskbar,
    status::{self, Status},
    tiles::{self, Own, Sky},
    tray,
    update,
    weather::{self, Weather},
    wins::{self, Win},
};
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed},
        mpsc::{channel, Receiver, Sender},
    },
    time::{Duration, Instant, SystemTime},
};
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::*,
        Globalization::*,
        Graphics::{Direct2D::Common::D2D_RECT_F, Dwm::*, Gdi::*},
        System::{LibraryLoader::GetModuleHandleW, Registry::*, SystemInformation::{GetLocalTime, GetTickCount}},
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
pub const MSG_RELOAD: u32 = WM_APP + 7;
pub const MSG_HAND_OVER: u32 = WM_APP + 10;
const MSG_REPORT: u32 = WM_APP + 8;
const MSG_TASKBAR: u32 = WM_APP + 9;
const MSG_REPLY: u32 = WM_APP + 3;
const MSG_REFRESH: u32 = WM_APP + 4;
const MSG_CONCEAL: u32 = WM_APP + 5;
const MSG_BIN: u32 = WM_APP + 6;
const MSG_MOVED: u32 = WM_APP + 11;
/// For the tests, whose machines have neither speakers nor a battery.
const MSG_PRETEND: u32 = WM_APP + 12;
/// Windows are on the move, and `MSG_MOVED` is on its way.
static MOVED: AtomicBool = AtomicBool::new(false);

pub const HOST_CLASS: PCWSTR = w!("DockHost");
const INPUT_CLASS: PCWSTR = w!("DockInput");
const CANVAS_CLASS: PCWSTR = w!("DockCanvas");
const PANEL_CLASS: PCWSTR = w!("DockPanel");
const BAR_CLASS: PCWSTR = w!("DockBar");
const ISLAND_CLASS: PCWSTR = w!("DockIsland");

const TIMER_REFRESH: usize = 1;
const TIMER_SECOND: usize = 2;
const TIMER_MENU: usize = 3;
const TIMER_BIN: usize = 4;
const TIMER_RESERVE: usize = 5;
const TIMER_GRACE: usize = 6;
const TIMER_TASKBAR: usize = 7;
const TIMER_EDGE: usize = 8;

// At 100% scaling.
const PAD_TOP: f32 = 8.0;
const PAD_BOTTOM: f32 = 11.0;
const PAD_SIDE: f32 = 7.0;
const SEPARATOR: f32 = 15.0;

const HOP: f32 = 0.62;
const LINGER: f32 = 0.35;
/// How long an app may be without windows before its icon goes.
const GRACE: Duration = Duration::from_millis(700);

// Documented but missing from the bindings.
const HSHELL_RUDEAPPACTIVATED: u32 = HSHELL_WINDOWACTIVATED | HSHELL_HIGHBIT;
const HSHELL_FLASH: u32 = HSHELL_REDRAW | HSHELL_HIGHBIT;

static HOST: AtomicIsize = AtomicIsize::new(0);
static INPUT: AtomicIsize = AtomicIsize::new(0);
static REFRESHING: AtomicBool = AtomicBool::new(false);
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
    Weather,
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
    /// The picture the user chose instead: its path, and the picture once read.
    picture: (String, Option<Image>),
    reading: bool,
    presence: f32,
    leaving: bool,
    /// Since when it has had no windows.
    empty: Option<Instant>,
    hop: Option<Hop>,
    /// Distance still to travel to its proper place.
    drift: (f32, f32),
}

enum Reply {
    Status(Status),
    Media(media::News),
    Tray(Vec<tray::Icon>),
    /// A new version is ready to be put in place.
    Update(PathBuf),
    /// A pin that turned out to live somewhere else now.
    Moved { id: u32, pin: Pin, ident: Ident },
    /// New on the taskbar: pins, and what to remember them by.
    Taskbar { pins: Vec<Pin>, keys: Vec<String> },
    Weather { place: Place, found: Option<Weather> },
    Picture { id: u32, path: String, image: Option<Image> },
    App { id: u32, name: Option<String>, launch: Option<Pin>, image: Option<Image> },
    Bin { empty: bool, image: Option<Image> },
    /// For an app on the menu bar.
    BarPin { key: String, path: String, image: Image },
}

impl Item {
    /// What settings for this icon are filed under.
    fn key(&self) -> String {
        match self.kind {
            Kind::Launchpad => config::LAUNCHPAD.into(),
            Kind::Controls => config::CONTROLS.into(),
            Kind::Weather => config::WEATHER.into(),
            Kind::Calendar => config::CALENDAR.into(),
            Kind::Bin => config::BIN.into(),
            Kind::App | Kind::Line => {
                let target = || self.launch.as_ref().map(|l| l.target.to_lowercase());
                self.ident.key().map(str::to_owned).or_else(target).unwrap_or_default()
            }
        }
    }

    fn ready(&self) -> bool {
        self.kind == Kind::Line || (self.art.is_some() && !self.reading)
    }
}

/// What hangs over the dock at the moment.
/// Instead of an icon's number, for the panel that hangs from the menu bar.
const FROM_BAR: u32 = u32::MAX;

struct Open {
    /// The icon it belongs to.
    id: u32,
    windows: Vec<Preview>,
    cells: Vec<Cell>,
    size: (f32, f32),
    /// On screen, shadow and all.
    area: RECT,
    over: Option<usize>,
}

/// A live picture of a window, kept up to date by Windows until dropped.
struct Preview {
    hwnd: isize,
    title: String,
    live: Option<isize>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(t) = self.live {
            unsafe {
                let _ = DwmUnregisterThumbnail(t);
            }
        }
    }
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
    accent: [u8; 3],
    /// Settings are being changed; maximised windows are left alone until it stops.
    reserve_later: bool,
    /// Whether the blur really shows. Unknown until the dock is on screen.
    glass: Option<bool>,
    /// Whether liquid glass has been given its chance.
    lens_tried: bool,
    canvas_height: f32,
    layout: Layout,

    cursor: POINT,
    hover: bool,
    left_at: Option<Instant>,
    amount: f32,
    /// How much the glass lights up under the pointer.
    shine: f32,
    slide: f32,
    label: Option<(u32, String, f32, f32)>,
    press: Option<Press>,
    menu_open: bool,
    fullscreen: bool,
    gone: bool,
    /// Called up although an app is in the way.
    summoned: bool,
    /// Something that is always on top covers the edge.
    blocked: bool,
    watching: bool,
    /// Tenths of a second: how long the pointer has pushed, or has been away.
    pushing: u32,
    peek: Option<Instant>,
    /// A window reaches into the dock's place.
    covered: bool,

    pane: HWND,
    panel: Panel,
    open: Option<Open>,
    /// The icon the cursor rests on, and since when.
    resting: Option<(u32, Instant)>,
    /// An icon that was clicked: no previews for it until the cursor has left.
    clicked: Option<u32>,
    away_since: Option<Instant>,
    /// Where the pointer was, and when it last went up.
    rise: (i32, Instant),
    /// Where the icons swell. Stays put while the cursor is in a panel.
    aim: f32,

    bar: bar::Bar,
    bar_reserve: taskbar::Reserve,
    bar_over: Option<Spot>,
    /// While its lower edge is being dragged: where it was taken hold of.
    bar_grip: Option<f32>,
    /// What to write in, to be seen on this wallpaper.
    bar_white: bool,
    bar_apps: Vec<bar::App>,
    /// The last window in front that had no icon, so as to look only once.
    looked_for: isize,
    /// The app in front, or that was before the dock itself was used.
    front: Option<(u32, String)>,
    status: Option<Status>,
    status_watch: Option<status::Watch>,
    island: Island,
    player: Option<media::Player>,
    /// The tray icons that aren't hidden.
    tray: Vec<tray::Icon>,
    tray_watch: Option<tray::Tray>,

    weather: Option<(Place, Weather, Instant)>,
    weather_asked: Option<(Place, Instant)>,
    update: Option<PathBuf>,

    input_rect: RECT,
    last: Instant,
    /// How many frames in a row there were, and how long they took. For the report.
    pace: (u32, f32),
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

/// As the calendar shows it: "DEC", "22".
pub fn today() -> (String, String) {
    (local_date(w!("MMM")).to_uppercase(), unsafe { GetLocalTime() }.wDay.to_string())
}

fn local_date(format: PCWSTR) -> String {
    let mut buf = [0u16; 128];
    unsafe {
        let t = GetLocalTime();
        GetDateFormatEx(PCWSTR::null(), Default::default(), Some(&t), format, Some(&mut buf), None);
    }
    shell::from_wide(&buf)
}

/// "Lima" of "Lima, Peru".
fn short(place: &str) -> &str {
    place.split(',').next().unwrap_or(place)
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// 0 is Sunday.
fn local_weekday(day: usize) -> String {
    // 4 January 2026 was one.
    let t = SYSTEMTIME { wYear: 2026, wMonth: 1, wDay: 4 + day as u16, ..Default::default() };
    let mut buf = [0u16; 64];
    unsafe {
        GetDateFormatEx(PCWSTR::null(), Default::default(), Some(&t), w!("dddd"), Some(&mut buf), None);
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

/// Has the running dock write down what it sees. Gives it a moment to do so.
pub fn ask_for_report() {
    let _ = std::fs::remove_file(config::report());
    unsafe {
        if let Ok(h) = FindWindowW(HOST_CLASS, None) {
            let _ = PostMessageW(Some(h), MSG_REPORT, WPARAM(0), LPARAM(0));
        }
    }
    for _ in 0..30 {
        if config::report().exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Since anyone last touched the mouse or the keyboard.
fn idle_for() -> Duration {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetLastInputInfo(&mut last);
        Duration::from_millis(GetTickCount().wrapping_sub(last.dwTime) as u64)
    }
}

/// Whether the look that was chosen takes pictures of what is behind it.
fn wants_lens(c: &Config) -> bool {
    match c.background {
        Background::Liquid => true,
        Background::Frosted => !is_windows_11(),
        Background::None => false,
    }
}

pub fn is_windows_11() -> bool {
    windows_build() >= 22000
}

fn windows_build() -> u32 {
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
    shell::from_wide(&buf).parse().unwrap_or(0)
}

fn config_time() -> Option<SystemTime> {
    config::path().metadata().ok()?.modified().ok()
}

fn shift_held() -> bool {
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

impl Dock {
    fn new([host, input, canvas, pane, bar, island]: [HWND; 6], cfg: Config, lens: bool) -> Result<Self> {
        let (tx, rx) = channel();
        let gfx = Renderer::new(canvas, lens)?;
        let lens_tried = wants_lens(&cfg);
        Ok(Dock {
            panel: gfx.panel(pane)?,
            bar: bar::Bar::new(&gfx, bar)?,
            bar_reserve: taskbar::Reserve::new(bar, true),
            bar_over: None,
            bar_grip: None,
            bar_white: true,
            bar_apps: vec![],
            looked_for: 0,
            front: None,
            status: None,
            status_watch: None,
            island: Island::new(&gfx, island)?,
            player: None,
            tray: vec![],
            tray_watch: None,
            pane,
            input,
            canvas,
            gfx,
            cfg,
            cfg_seen: config_time(),
            items: vec![],
            next_id: 1,
            reserve: taskbar::Reserve::new(host, false),
            monitor: RECT::default(),
            scale: 1.0,
            size: 0.0,
            palette: Palette { dark: false, blur: false, mirrored: false, look: Background::Frosted },
            lens_tried,
            accent: [0; 3],
            reserve_later: false,
            glass: None,
            canvas_height: 0.0,
            layout: Layout::default(),
            cursor: POINT::default(),
            hover: false,
            left_at: None,
            amount: 0.0,
            shine: 0.0,
            slide: 1.0,
            label: None,
            press: None,
            menu_open: false,
            fullscreen: false,
            gone: false,
            summoned: false,
            blocked: false,
            watching: false,
            pushing: 0,
            peek: None,
            covered: false,
            open: None,
            resting: None,
            clicked: None,
            away_since: None,
            rise: (0, Instant::now()),
            aim: 0.0,
            weather: None,
            weather_asked: None,
            update: None,
            input_rect: RECT::default(),
            last: Instant::now(),
            pace: (0, 0.0),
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
            picture: Default::default(),
            reading: false,
            presence: 0.0,
            leaving: false,
            empty: None,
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
        for pin in self.cfg.pins.clone() {
            let it = self.pin_item(pin)?;
            self.items.push(it);
        }
        let line = self.make(Kind::Line, "")?;
        self.items.push(line);
        self.sync_own()?;
        self.sync_bar_apps();
        self.size = 0.0;
        self.refresh()
    }

    /// Fetches the icons of the apps on the menu bar.
    fn sync_bar_apps(&mut self) {
        let mut had = std::mem::take(&mut self.bar_apps);
        for pin in self.cfg.bar_pins.clone() {
            let key = shell::key_of(&pin);
            let path = self.cfg.picture(&key).to_owned();
            if let Some(i) = had.iter().position(|a| a.pin == pin && a.path == path) {
                self.bar_apps.push(had.swap_remove(i));
                continue;
            }
            self.bar_apps.push(bar::App { pin: pin.clone(), key: key.clone(), path: path.clone(), face: None, version: 0 });
            let tx = self.tx.clone();
            shell::background(move || {
                let tell = |image: Image| {
                    // One size for all. The bar scales it down.
                    let look = tiles::Look { style: tiles::Style::Original, scale: 100 };
                    let image = tiles::icon(&image, 96, look, tiles::Choice::Auto);
                    let _ = tx.send(Reply::BarPin { key: key.clone(), path: path.clone(), image });
                    post(MSG_REPLY);
                };
                if let Some(own) = (!path.is_empty()).then(|| shell::picture(&path)).flatten() {
                    return tell(own);
                }
                shell::watch_icon(&apps::mend(&pin).unwrap_or(pin), tell);
            });
        }
    }

    fn on_bar(&self, it: &Item) -> Option<usize> {
        let key = it.key();
        let target = it.launch.as_ref().map(|l| &l.target);
        self.bar_apps.iter().position(|a| a.key == key || Some(&a.pin.target) == target)
    }

    /// The same as its icon on the dock would do, if it has one.
    fn open_bar_app(&mut self, n: usize) {
        let Some(i) = self.items.iter().position(|i| i.kind == Kind::App && self.on_bar(i) == Some(n)) else {
            if let Some(a) = self.bar_apps.get(n) {
                shell::start(&a.pin, "", |_| {});
            }
            return;
        };
        self.click(i, false);
    }

    /// Adds and retires the dock's own icons to match the settings.
    fn sync_own(&mut self) -> Result<()> {
        let c = &self.cfg;
        let wanted = [
            (Kind::Launchpad, if c.start_icon == StartIcon::Grid { "Launchpad" } else { "Start" }, c.launchpad),
            (Kind::Controls, c.controls_icon.name(), c.control_center),
            (Kind::Weather, "Weather", c.weather),
            (Kind::Calendar, "Calendar", c.calendar),
            (Kind::Bin, "Recycle Bin", c.recycle_bin),
        ];
        for (kind, name, on) in wanted {
            let art = match kind {
                Kind::Launchpad => Some(Art::Own(match self.cfg.start_icon {
                    StartIcon::Tile => Own::Start,
                    StartIcon::Logo => Own::Logo,
                    StartIcon::Grid => Own::Grid,
                })),
                Kind::Controls => Some(Art::Own(match self.cfg.controls_icon {
                    ControlsIcon::Gear => Own::Gear,
                    ControlsIcon::Switches => Own::Controls,
                })),
                Kind::Weather => Some(self.weather_art()),
                Kind::Calendar => Some(self.calendar()),
                _ => None,
            };
            if let Some(it) = self.items.iter_mut().find(|i| i.kind == kind) {
                it.leaving = !on;
                it.name = name.into();
                if art.is_some() {
                    it.art = art;
                }
            } else if on {
                let mut it = self.make(kind, name)?;
                it.art = art;
                let id = it.id;
                self.items.push(it);
                self.paint(&[id])?;
                if kind == Kind::Bin {
                    self.bin_empty = None;
                    self.check_bin();
                }
            }
        }
        self.group_pins();
        Ok(())
    }

    /// Fetches the pictures the user chose, where that has changed.
    fn sync_pictures(&mut self) -> Result<()> {
        let mut plain = vec![];
        for it in self.items.iter_mut().filter(|i| i.kind != Kind::Line) {
            let path = self.cfg.picture(&it.key()).to_owned();
            if it.picture.0 == path {
                continue;
            }
            if path.is_empty() {
                it.picture = Default::default();
                it.reading = false;
                plain.push(it.id);
                continue;
            }
            it.picture.0 = path.clone();
            it.reading = it.picture.1.is_none() && it.presence < 0.5;
            let (id, tx) = (it.id, self.tx.clone());
            shell::background(move || {
                let image = shell::picture(&path);
                let _ = tx.send(Reply::Picture { id, path, image });
                post(MSG_REPLY);
            });
        }
        self.paint(&plain)
    }

    /// Takes on changed settings, touching only what they affect.
    /// Whether the glass is made from pictures of what is behind it.
    fn has_panes(&self) -> bool {
        self.palette.look == Background::Liquid || (self.palette.look == Background::Frosted && self.palette.mirrored)
    }

    /// Whether it matters where other windows are.
    fn minds_moves(&self) -> bool {
        self.cfg.hiding == Hiding::Smart || self.has_panes()
    }

    fn apply(&mut self, new: Config) -> Result<()> {
        self.close_panel();
        let old = std::mem::replace(&mut self.cfg, new);
        let c = &self.cfg;
        if old == *c {
            return Ok(());
        }
        let own = |c: &Config| {
            (c.launchpad, c.control_center, c.calendar, c.recycle_bin, c.weather, c.start_icon, c.controls_icon, c.degrees, c.place.clone())
        };
        if old.pins != c.pins {
            self.populate()?;
        } else if own(&old) != own(c) {
            self.sync_own()?;
        }
        self.sync_pictures()?;
        self.sync_bar_apps();
        self.ask_weather();
        watch_moves(self.minds_moves());
        if wants_lens(&self.cfg) && !self.gfx.has_lens() && !self.lens_tried {
            // It takes another kind of compositor, which is chosen at the start.
            self.lens_tried = true;
            if crate::glass::works() {
                setup::restart();
            }
        }
        self.reserve_later = true;
        unsafe { SetTimer(Some(wins::hwnd(HOST.load(Relaxed))), TIMER_RESERVE, 400, None) };
        self.relayout()?;
        self.refresh()
    }

    /// Changes a setting from the dock. The settings window writes the same file,
    /// so this starts from what is there rather than from memory.
    fn change(&mut self, f: impl FnOnce(&mut Config)) {
        let mut c = match Config::load() {
            Some(Ok(c)) => c,
            _ => self.cfg.clone(),
        };
        f(&mut c);
        let c = c.tidied();
        let _ = c.save();
        self.cfg_seen = config_time();
        let _ = self.apply(c);
    }

    fn pin_item(&mut self, pin: Pin) -> Result<Item> {
        let mut it = self.make(Kind::App, &pin.name)?;
        it.pinned = true;
        it.ident = shell::identify(&pin);
        let (id, tx) = (it.id, self.tx.clone());
        it.launch = Some(pin.clone());
        shell::background(move || {
            let mut pin = pin;
            if let Some(p) = apps::mend(&pin) {
                pin = p.clone();
                let _ = tx.send(Reply::Moved { id, ident: shell::identify(&p), pin: p });
                post(MSG_REPLY);
            }
            shell::watch_icon(&pin, |image| {
                let _ = tx.send(Reply::App { id, name: None, launch: None, image: Some(image) });
                post(MSG_REPLY);
            });
        });
        Ok(it)
    }

    fn running_item(&mut self, win: &Win) -> Result<Item> {
        let mut it = self.make(Kind::App, &win.title)?;
        it.ident = win.ident.clone();
        let (id, tx, win) = (it.id, self.tx.clone(), win.clone());
        shell::background(move || {
            let (launch, image) = shell::describe(&win);
            let name = launch.as_ref().map(|l| l.name.clone());
            let _ = tx.send(Reply::App { id, name, launch, image });
            post(MSG_REPLY);
        });
        Ok(it)
    }

    fn calendar(&mut self) -> Art {
        let t = unsafe { GetLocalTime() };
        self.today = (t.wMonth, t.wDay);
        let (month, day) = today();
        Art::Calendar { month, day }
    }

    // ---- Weather -----------------------------------------------------------------

    /// What we know, unless it is from too long ago or for another place.
    fn current_weather(&self) -> Option<&Weather> {
        let (place, w, at) = self.weather.as_ref()?;
        (self.cfg.place.as_ref() == Some(place) && at.elapsed().as_secs() < 3 * 3600).then_some(w)
    }

    fn weather_art(&self) -> Art {
        match self.current_weather() {
            Some(w) => Art::Weather { sky: w.sky, degrees: weather::degrees(w.celsius, self.fahrenheit()) },
            None => Art::Weather { sky: Sky::Unknown, degrees: "–".into() },
        }
    }

    fn fahrenheit(&self) -> bool {
        match self.cfg.degrees {
            Degrees::Celsius => false,
            Degrees::Fahrenheit => true,
            Degrees::Auto => shell::uses_fahrenheit(),
        }
    }

    /// Looks the weather up when it is time to: every half hour, or five minutes
    /// after a failure.
    fn ask_weather(&mut self) {
        let Some(place) = self.cfg.place.clone().filter(|_| self.cfg.weather || (self.cfg.menu_bar && self.cfg.bar_weather)) else { return };
        let fresh = |at: &Instant, minutes: u64| at.elapsed().as_secs() < minutes * 60;
        let known = self.weather.as_ref().is_some_and(|(p, _, at)| *p == place && fresh(at, 30));
        let asked = self.weather_asked.as_ref().is_some_and(|(p, at)| *p == place && fresh(at, 5));
        if known || asked {
            return;
        }
        self.weather_asked = Some((place.clone(), Instant::now()));
        let tx = self.tx.clone();
        shell::background(move || {
            let found = net::get(weather::FORECAST_HOST, &weather::forecast_path(&place));
            let found = found.as_deref().and_then(weather::parse);
            let _ = tx.send(Reply::Weather { place, found });
            post(MSG_REPLY);
        });
    }

    fn show_weather(&mut self) -> Result<()> {
        self.sync_bar()?;
        let art = self.weather_art();
        let Some(it) = self.items.iter_mut().find(|i| i.kind == Kind::Weather) else { return Ok(()) };
        it.art = Some(art);
        let id = it.id;
        self.paint(&[id])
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
                    if let Some(l) = launch {
                        note!("it is {} at {} {}", l.name, l.target, l.args);
                        it.launch = Some(l);
                    }
                    it.art = Some(image.map_or(Art::Own(Own::Grid), Art::App));
                    self.paint(&[id])?;
                }
                Reply::Status(now) => self.show_status(now)?,
                Reply::Tray(icons) => {
                    note!("tray icons: {}", icons.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(" | "));
                    self.tray = icons;
                    self.bar.shown = None;
                    self.sync_bar()?;
                }
                Reply::Media(news) => {
                    self.dirty = true;
                    match news {
                        media::News::Track(t) => self.island.set_track(t),
                        media::News::Cover(c) => self.island.set_cover(c),
                    }
                }
                Reply::Update(new) => self.update = Some(new),
                Reply::Moved { id, pin, ident } => {
                    if let Some(it) = self.items.iter_mut().find(|i| i.id == id) {
                        it.ident = ident;
                        it.launch = Some(pin);
                        self.save_pins();
                        post(MSG_REFRESH);
                    }
                }
                Reply::Taskbar { pins, keys } => self.adopt_from_taskbar(pins, keys)?,
                Reply::Weather { place, found } => {
                    if let Some(w) = found {
                        self.weather = Some((place, w, Instant::now()));
                        self.show_weather()?;
                    }
                }
                Reply::Picture { id, path, image } => {
                    let Some(it) = self.items.iter_mut().find(|i| i.id == id && i.picture.0 == path) else { continue };
                    it.picture.1 = image;
                    it.reading = false;
                    self.paint(&[id])?;
                }
                Reply::BarPin { key, path, image } => {
                    if let Some(a) = self.bar_apps.iter_mut().find(|a| a.key == key && a.path == path) {
                        a.face = Some(image);
                        a.version += 1;
                    }
                }
                Reply::Bin { empty, image } => {
                    self.bin_empty = Some(empty);
                    let Some(it) = self.items.iter_mut().find(|i| i.kind == Kind::Bin) else { continue };
                    if let Some(i) = image {
                        it.art = Some(Art::Bin(i));
                        let id = it.id;
                        self.paint(&[id])?;
                    }
                }
            }
        }
        // One of them may have been the name of the app in front.
        self.look_at_front();
        self.sync_bar()?;
        self.dirty = true;
        Ok(())
    }

    /// Draws these icons as the settings ask, at rest and enlarged.
    fn paint(&mut self, ids: &[u32]) -> Result<()> {
        if self.size == 0.0 {
            return Ok(());
        }
        let look = self.cfg.look(self.accent);
        let sizes = [render::side(self.size), render::side(self.zoomed())];
        let jobs: Vec<_> = self
            .items
            .iter()
            .filter(|i| ids.contains(&i.id))
            .filter_map(|i| Some((i.id, i.art.as_ref()?, i.picture.1.as_ref(), self.cfg.choice(&i.key()))))
            .collect();
        let done = art::in_parallel(&jobs, |(id, art, picture, choice)| {
            (*id, sizes.map(|side| art::paint(art, *picture, side, look, *choice)))
        });
        for (id, [rest, zoomed]) in done {
            if let Some(it) = self.items.iter_mut().find(|i| i.id == id) {
                self.gfx.set_art(&mut it.sprite, &rest, &zoomed)?;
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Matches open windows to icons, adding and retiring icons as needed.
    fn refresh(&mut self) -> Result<()> {
        let mut found: Vec<Vec<Win>> = self.items.iter().map(|_| vec![]).collect();
        for win in wins::list() {
            let apps: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].kind == Kind::App).collect();
            let ids = apps.iter().map(|&i| (&self.items[i].ident, self.items[i].pinned));
            let now = apps.iter().position(|&i| self.items[i].wins.iter().any(|w| w.hwnd == win.hwnd));
            match ident::best_match(ids, &win.ident, now) {
                Some(n) => found[apps[n]].push(win),
                None => {
                    note!("new icon for {:x} {:?} {:?} {:?}", win.hwnd, win.title, win.ident.aumid, win.ident.exe);
                    let it = self.running_item(&win)?;
                    let at = self.items.iter().position(|i| i.kind == Kind::Line).unwrap_or(self.items.len());
                    self.items.insert(at, it);
                    found.insert(at, vec![win]);
                }
            }
        }
        let was = self.covered;
        self.covered = self.cfg.hiding == Hiding::Smart && {
            let place = self.resting_place();
            let hits = |r: RECT| layout::overlap(place, [r.left, r.top, r.right, r.bottom]);
            found.iter().flatten().any(|w| wins::bounds(w.hwnd).is_some_and(hits))
        };
        self.dirty |= was != self.covered;
        let mut waiting = false;
        for (it, wins) in self.items.iter_mut().zip(found) {
            if it.kind == Kind::App {
                it.wins = wins;
                if !it.wins.is_empty() || it.pinned {
                    it.empty = None;
                    it.leaving = false;
                } else {
                    // Between a splash screen and the window it announces there
                    // may be nothing at all. Give the app a moment.
                    let since = *it.empty.get_or_insert_with(Instant::now);
                    it.leaving = since.elapsed() >= GRACE;
                    waiting |= !it.leaving;
                }
            }
        }
        if waiting {
            unsafe { SetTimer(Some(wins::hwnd(HOST.load(Relaxed))), TIMER_GRACE, GRACE.as_millis() as u32 + 30, None) };
        }
        self.fullscreen = wins::foreground_is_fullscreen(self.monitor);
        self.mind_edge();
        self.look_at_front();
        self.sync_bar()?;
        self.follow();
        self.follow_windows()?;
        self.sync_pictures()?;
        self.fit()
    }

    /// Anything pinned to the taskbar since belongs here too.
    fn look_at_taskbar(&self) {
        let (seen, have, tx) = (self.cfg.taskbar.clone(), self.cfg.pins.clone(), self.tx.clone());
        shell::background(move || {
            let (pins, keys) = shell::new_taskbar_pins(&seen, &have);
            if !keys.is_empty() {
                let _ = tx.send(Reply::Taskbar { pins, keys });
                post(MSG_REPLY);
            }
        });
    }

    fn adopt_from_taskbar(&mut self, pins: Vec<Pin>, keys: Vec<String>) -> Result<()> {
        for pin in pins {
            note!("new on the taskbar: {} at {}", pin.name, pin.target);
            let ident = shell::identify(&pin);
            // Already running: that icon stays and becomes the pin.
            let running = |i: &Item| i.kind == Kind::App && !i.pinned && ident.score(&i.ident) > 0;
            if let Some(it) = self.items.iter_mut().find(|i| running(i)) {
                it.pinned = true;
                it.ident = ident;
                it.name = pin.name.clone();
                it.launch = Some(pin);
            } else {
                let it = self.pin_item(pin)?;
                self.items.push(it);
            }
        }
        self.group_pins();
        self.save_pins();
        self.change(|c| {
            c.taskbar.extend(keys);
            c.taskbar.sort();
            c.taskbar.dedup();
        });
        self.refresh()
    }

    fn save_pins(&mut self) {
        let pins: Vec<Pin> =
            self.items.iter().filter(|i| i.pinned && !i.leaving).filter_map(|i| i.launch.clone()).collect();
        // Already on the dock, so nothing for `change` to rebuild.
        self.cfg.pins = pins.clone();
        self.change(|c| c.pins = pins);
    }

    // ---- Geometry ----------------------------------------------------------------

    fn zoomed(&self) -> f32 {
        if self.cfg.magnify { (self.size * self.cfg.zoomed / self.cfg.size).round() } else { self.size }
    }

    fn metrics(&self) -> Metrics {
        Metrics {
            size: self.size,
            zoomed: self.zoomed(),
            gap: (self.size * self.cfg.spacing.gap()).round(),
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
        let (can, lens) = (render::can_blur(), self.gfx.has_lens());
        // Windows 10 accepts the request for a blur, and doesn't do it.
        let mirrored = can && lens && (!is_windows_11() || self.glass == Some(false));
        let blur = can && (mirrored || self.glass != Some(false));
        let look = match self.cfg.background {
            Background::Liquid if !(lens && can) => Background::Frosted,
            b => b,
        };
        self.palette = Palette { dark, blur, mirrored, look };
        watch_moves(self.minds_moves());
        self.accent = render::accent();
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
        let size = layout::fit(wanted, self.cfg.spacing.gap(), staying, fixed, width).round();
        self.dirty = true;
        if size == self.size {
            return Ok(());
        }
        self.size = size;
        self.gfx.set_frame(self.bar_height(), self.scale, &self.palette)?;
        let all: Vec<u32> = self.items.iter().map(|i| i.id).collect();
        self.paint(&all)?;
        self.set_canvas();
        self.update_reserve();
        self.sync_bar()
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
        self.gfx.set_canvas((m.left as f32, m.top as f32));
        self.follow();
    }

    /// The glass shows what is behind it. Windows move, so look again.
    fn follow(&mut self) {
        self.follow_at(self.open.as_ref().map(|o| o.area));
    }

    /// `panel`: where one is, or is about to be.
    fn follow_at(&mut self, panel: Option<RECT>) {
        if !self.has_panes() || self.gone {
            return;
        }
        let [left, top, right, bottom] = self.resting_place();
        let swell = if self.cfg.magnify { (self.zoomed() - self.size) * 4.0 } else { 0.0 } as i32;
        let mut places = vec![RECT { left: left - swell, top, right: right + swell, bottom }];
        places.extend(panel);
        // As small as can be, with room for the blur to reach out.
        let far = if self.palette.look == Background::Frosted { 44.0 } else { 16.0 };
        let (m, room) = (self.monitor, (far * self.scale) as i32);
        let mut area = places[0];
        for p in &places {
            area = RECT {
                left: area.left.min(p.left),
                top: area.top.min(p.top),
                right: area.right.max(p.right),
                bottom: m.bottom,
            };
        }
        let area = RECT {
            left: (area.left - room).max(m.left),
            top: (area.top - room).max(m.top),
            right: (area.right + room).min(m.right),
            bottom: m.bottom,
        };
        if self.gfx.set_area(area).unwrap_or(false) {
            // Everything made of glass has to be placed anew, and all in one go:
            // the next frame does that, and shows it.
            self.dirty = true;
        }
        let _ = self.gfx.follow(&places);
    }

    // ---- The menu bar ----------------------------------------------------------

    fn has_island(&self) -> bool {
        self.cfg.menu_bar && self.cfg.island && !self.fullscreen
    }

    /// Brings the bar along the top up to date. Cheap when nothing is new.
    fn sync_bar(&mut self) -> Result<()> {
        let show = |h: HWND, on: bool| unsafe {
            if IsWindowVisible(h).as_bool() != on {
                let _ = ShowWindow(h, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        };
        self.watch_things();
        let on = self.cfg.menu_bar && !self.fullscreen;
        if !self.cfg.menu_bar {
            self.bar_reserve.clear();
        }
        if !on {
            show(self.bar.hwnd, false);
            show(self.island.hwnd, false);
            return Ok(());
        }
        let (m, s) = (self.monitor, self.scale);
        let height = (self.cfg.bar_height * s).round();
        let k = self.cfg.bar_height / bar::HEIGHT * s;
        let width = (m.right - m.left) as f32;
        let new = self.bar.shown.as_ref().is_none_or(|l| (l.width, l.height) != (width, height));
        if new {
            unsafe {
                let at = (m.left, m.top, width as i32, height as i32);
                let _ = SetWindowPos(self.bar.hwnd, Some(HWND_TOPMOST), at.0, at.1, at.2, at.3, SWP_NOACTIVATE);
                // That puts it on top of the island, which could no longer be clicked.
                let stay = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                let _ = SetWindowPos(self.island.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, stay);
            }
        }
        if self.bar_grip.is_none() && !self.reserve_later {
            self.bar_reserve.set(m, height as i32);
        }
        let c = &self.cfg;
        let look = bar::Look {
            width,
            height,
            k,
            white: self.bar_white,
            win11: is_windows_11(),
            app: self.front.as_ref().filter(|_| c.bar_app).map(|f| f.1.clone()).unwrap_or_default(),
            clock: if c.bar_clock { format!("{}  {}", local_date(w!("ddd MMM d")), local_time()) } else { String::new() },
            hidden: c.bar_hidden,
            tray: self.tray.iter().filter(|_| c.bar_hidden).map(|t| t.id).collect(),
            pins: self.bar_apps.iter().map(|a| (a.key.clone(), a.version)).collect(),
            weather: c.bar_weather.then(|| match self.current_weather() {
                Some(w) => (w.sky, weather::degrees(w.celsius, self.fahrenheit())),
                None => (Sky::Unknown, String::new()),
            }),
            search: c.bar_search,
            controls: c.bar_controls,
            status: self.status.clone().filter(|_| c.bar_status),
            over: self.bar_over,
        };
        self.bar.draw(&self.gfx, look, &self.tray, &self.bar_apps)?;
        show(self.bar.hwnd, true);

        let gap = (3.0 * k).round();
        self.island.put(m.left + (width / 2.0) as i32, m.top + gap as i32, height - gap * 2.0, k, s);
        self.island.tell(Now {
            time: local_time(),
            day: capital(&local_date(w!("dddd d MMMM"))),
            battery: self.status.as_ref().and_then(|s| s.battery),
            win11: is_windows_11(),
        });
        show(self.island.hwnd, self.cfg.island);
        self.dirty |= self.cfg.island;
        Ok(())
    }

    /// Has the network, the speakers and the players report to the bar, once it is
    /// there to show them.
    fn watch_things(&mut self) {
        if self.cfg.menu_bar && self.status_watch.is_none() {
            let tx = self.tx.clone();
            self.status_watch = Some(status::watch(move |s| {
                let _ = tx.send(Reply::Status(s));
                post(MSG_REPLY);
            }));
        }
        if self.cfg.menu_bar && self.cfg.bar_hidden && self.tray_watch.is_none() {
            let tx = self.tx.clone();
            self.tray_watch = Some(tray::watch(move |icons| {
                let _ = tx.send(Reply::Tray(icons));
                post(MSG_REPLY);
            }));
        }
        if self.cfg.menu_bar && self.cfg.island && self.player.is_none() {
            let tx = self.tx.clone();
            self.player = Some(media::watch(move |n| {
                let _ = tx.send(Reply::Media(n));
                post(MSG_REPLY);
            }));
        }
    }

    fn show_status(&mut self, now: Status) -> Result<()> {
        if let Some(old) = &self.status {
            if let (Some(a), Some(b)) = (old.volume, now.volume) {
                if a != b {
                    self.island.flash(Flash::Volume(b));
                }
            }
            if let (Some(a), Some(b)) = (old.battery, now.battery) {
                let low = |at: u8| !b.plugged && a.percent > at && b.percent <= at;
                if a.plugged != b.plugged || low(20) || low(10) {
                    self.island.flash(Flash::Power(b));
                }
            }
        }
        self.status = Some(now);
        self.sync_bar()
    }

    /// Whether to write in white or in black. There is nothing but shade in the
    /// bar's topmost row, so that is where to look.
    fn check_wallpaper(&mut self) -> Result<()> {
        if !self.cfg.menu_bar || self.fullscreen {
            return Ok(());
        }
        let m = self.monitor;
        let Some(row) = shell::screen_row(m.left, m.top, m.right - m.left) else { return Ok(()) };
        let light = |p: &[u8]| p[2] as f32 * 0.3 + p[1] as f32 * 0.59 + p[0] as f32 * 0.11;
        let sum: f32 = row.data.chunks_exact(4).map(light).sum();
        let mean = bar::unshaded(sum / row.width.max(1) as f32, self.bar_white);
        // Not back and forth over a wallpaper that is right in between.
        let white = mean < if self.bar_white { 178.0 } else { 162.0 };
        if white != self.bar_white {
            self.bar_white = white;
            self.sync_bar()?;
        }
        Ok(())
    }

    /// Which app is in front. The dock and its menus don't count.
    fn look_at_front(&mut self) {
        let h = wins::foreground().0 as isize;
        let found = self.items.iter().find(|i| i.wins.iter().any(|w| w.hwnd == h));
        if let Some(it) = found {
            let name = self.cfg.icons.get(&it.key()).filter(|i| !i.name.is_empty()).map_or(&it.name, |i| &i.name);
            self.front = Some((it.id, name.clone()));
        } else if matches!(wins::class(wins::foreground()).as_str(), "Progman" | "WorkerW") {
            self.front = Some((0, "Desktop".into()));
        } else if self.front.as_ref().is_some_and(|f| f.0 != 0 && !self.items.iter().any(|i| i.id == f.0 && !i.wins.is_empty())) {
            self.front = Some((0, "Desktop".into()));
        }
    }

    fn bar_move(&mut self, x: f32, y: f32) -> Result<()> {
        if let Some(grip) = self.bar_grip {
            let height = ((y + grip) / self.scale).round().clamp(bar::SMALLEST, bar::LARGEST);
            if height != self.cfg.bar_height {
                self.cfg.bar_height = height;
                return self.sync_bar();
            }
            return Ok(());
        }
        let over = if self.on_grip(y) { None } else { self.bar.at(x) };
        if over != self.bar_over {
            self.bar_over = over;
            return self.sync_bar();
        }
        Ok(())
    }

    fn on_grip(&self, y: f32) -> bool {
        y >= (self.cfg.bar_height - bar::GRIP) * self.scale
    }

    fn bar_release(&mut self) -> Result<()> {
        if self.bar_grip.take().is_some() {
            let height = self.cfg.bar_height;
            self.change(|c| c.bar_height = height);
        }
        self.sync_bar()
    }

    /// Under something on the bar.
    fn below(&self, spot: Spot) -> POINT {
        let (l, r) = self.bar.span(spot).unwrap_or_default();
        let gap = 6.0 * self.scale;
        let y = self.monitor.top + (self.cfg.bar_height * self.scale + gap) as i32;
        POINT { x: self.monitor.left + ((l + r) / 2.0) as i32, y }
    }

    fn bar_click(&mut self, spot: Spot) {
        let at = self.below(spot);
        match spot {
            Spot::Hidden => flyout::hidden_apps(at, self.monitor),
            _ if flyout::close_hidden() => {}
            Spot::Tray(i) => self.press_tray(i, false),
            Spot::Pin(i) => self.open_bar_app(i),
            Spot::Network if !is_windows_11() => flyout::networks(at, self.monitor),
            Spot::Volume if !is_windows_11() => flyout::volume(at, self.monitor),
            Spot::Battery | Spot::Network | Spot::Volume => flyout::quick_settings(at, self.monitor, is_windows_11()),
            Spot::Clock => flyout::notifications(at, self.monitor, is_windows_11()),
            Spot::Search => shell::press(&[VK_LWIN, VK_S]),
            Spot::Controls => flyout::quick_settings(at, self.monitor, is_windows_11()),
            Spot::Weather if self.cfg.place.is_none() => settings::open(Some(settings::WEATHER_PAGE)),
            Spot::Weather => {
                if self.open.as_ref().is_some_and(|o| o.id == FROM_BAR) {
                    self.close_panel();
                } else {
                    let _ = self.open_forecast(None);
                }
            }
            // These are menus.
            Spot::Start | Spot::App => {}
        }
    }

    fn press_tray(&self, i: usize, menu: bool) {
        if let (Some(t), Some(icon)) = (&self.tray_watch, self.tray.get(i)) {
            t.press(icon.id, menu);
        }
    }

    /// The menu behind the Windows logo, or the one of the app in front.
    fn bar_menu(&self, spot: Option<Spot>) -> Option<(Option<u32>, i32, i32, Vec<Entry>)> {
        let place = |s| {
            let left = self.bar.span(s).unwrap_or_default().0;
            (self.monitor.left + left as i32, self.monitor.top + (self.cfg.bar_height * self.scale) as i32)
        };
        match spot {
            Some(Spot::Start) => {
                let (x, y) = place(Spot::Start);
                let list = vec![
                    item("About This PC", Action::About),
                    Entry::Line,
                    item("System Settings…", Action::System),
                    item("Microsoft Store…", Action::Store),
                    item("Task Manager…", Action::TaskManager),
                    Entry::Line,
                    item("Dock Settings…", Action::Settings),
                    Entry::Line,
                    item("Sleep", Action::Sleep),
                    item("Restart…", Action::Restart),
                    item("Shut Down…", Action::ShutDown),
                    Entry::Line,
                    item("Lock Screen", Action::Lock),
                    item("Sign Out…", Action::SignOut),
                ];
                Some((None, x, y, list))
            }
            Some(Spot::App) => {
                let id = self.front.as_ref()?.0;
                let i = self.items.iter().position(|i| i.id == id)?;
                let (x, y) = place(Spot::App);
                Some((Some(id), x, y, self.app_entries(i)))
            }
            Some(Spot::Pin(i)) => {
                let (x, y) = place(Spot::Pin(i));
                let list = vec![
                    item(format!("Open {}", self.bar_apps.get(i)?.pin.name), Action::OpenBarPin(i)),
                    item("Remove from Menu Bar", Action::OffBar(i)),
                    Entry::Line,
                    item("Menu Bar Settings…", Action::BarSettings),
                ];
                Some((None, x, y, list))
            }
            _ => {
                let y = place(Spot::Start).1;
                Some((None, self.cursor.x, y, vec![item("Menu Bar Settings…", Action::BarSettings)]))
            }
        }
    }

    // ---- Behind other windows ----------------------------------------------------

    /// An app has the whole screen, and nobody has asked for the dock.
    fn shut_out(&self) -> bool {
        self.fullscreen && !self.summoned
    }

    /// Above everything, windows that are always on top included.
    fn raise(&self) {
        for h in [self.canvas, self.input] {
            for place in [HWND_TOPMOST, HWND_TOP] {
                unsafe {
                    let _ = SetWindowPos(h, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }

    /// Whether the pointer can get to the edge that brings the dock up.
    fn edge_is_free(&self) -> bool {
        let p = POINT { x: self.monitor.left + self.middle() as i32, y: self.monitor.bottom - 1 };
        unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) == self.input }
    }

    /// Apps can be in the way of that edge: with all of the screen, or with a
    /// window that is always on top. Then the pointer has to be watched instead.
    fn mind_edge(&mut self) {
        let tucked = self.cfg.hiding != Hiding::Never && self.slide > 0.5 && self.peek.is_none();
        self.blocked = !self.fullscreen && tucked && !self.edge_is_free() && {
            self.raise();
            !self.edge_is_free()
        };
        let watch = (self.fullscreen && self.cfg.over_fullscreen) || self.blocked;
        if !watch && self.summoned {
            self.summoned = false;
            self.dirty = true;
        }
        if watch != self.watching {
            self.watching = watch;
            self.pushing = 0;
            let host = Some(wins::hwnd(HOST.load(Relaxed)));
            unsafe {
                if watch {
                    SetTimer(host, TIMER_EDGE, 100, None);
                } else {
                    let _ = KillTimer(host, TIMER_EDGE);
                }
            }
        }
    }

    /// Ten times a second while an app is in the way. Pushing against the edge
    /// for a moment brings the dock up. Passing by doesn't, and neither does a
    /// game that has put the pointer away.
    fn feel_edge(&mut self) {
        let mut c = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        if unsafe { GetCursorInfo(&mut c) }.is_err() {
            return;
        }
        let (p, m) = (c.ptScreenPos, self.monitor);
        let half = (self.layout.right - self.layout.left) / 2.0;
        let along = ((p.x - m.left) as f32 - self.middle()).abs() <= half;
        if self.summoned {
            let used = self.hover || self.menu_open || self.open.is_some() || self.press.is_some();
            self.pushing = if used { 8 } else { self.pushing.saturating_sub(1) };
            if self.pushing == 0 {
                self.summoned = false;
                self.dirty = true;
            }
        } else if p.y >= m.bottom - 1 && p.y < m.bottom && along && c.flags == CURSOR_SHOWING {
            self.pushing += 1;
            if self.pushing >= 3 {
                note!("called up from behind an app");
                self.summoned = true;
                self.pushing = 8;
                self.dirty = true;
                self.raise();
            }
        } else {
            self.pushing = 0;
        }
    }

    /// The dock at rest, on screen.
    fn resting_place(&self) -> [i32; 4] {
        let (mid, m) = (self.middle(), self.monitor);
        let half = (self.layout.right - self.layout.left) / 2.0;
        let up = self.bar_height() + self.cfg.edge_gap * self.scale;
        [m.left + (mid - half) as i32, m.bottom - up as i32, m.left + (mid + half) as i32, m.bottom]
    }

    fn update_reserve(&mut self) {
        if self.reserve_later {
            return;
        }
        if self.cfg.hiding != Hiding::Never {
            self.reserve.clear();
        } else {
            let h = self.bar_height() + self.cfg.edge_gap * 2.0 * self.scale;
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
            return (self.cfg.hiding != Hiding::Never || self.summoned) && up <= 2.0;
        }
        let bar = self.bar_height() + self.cfg.edge_gap * self.scale;
        let icon = self
            .under_cursor()
            .and_then(|i| self.layout.items.get(i))
            .map_or(0.0, |p| p.size + (PAD_BOTTOM + self.cfg.edge_gap) * self.scale);
        up <= bar.max(icon)
    }

    // ---- One frame -----------------------------------------------------------------

    fn frame(&mut self) -> Result<()> {
        let now = Instant::now();
        let gap = (now - self.last).as_secs_f32();
        if gap < 0.25 {
            self.pace = (self.pace.0 + 1, self.pace.1 + gap);
        }
        let dt = gap.min(0.05);
        self.last = now;
        let mut moving = false;

        unsafe {
            let _ = GetCursorPos(&mut self.cursor);
        }
        let dragging = self.press.as_ref().is_some_and(|p| p.dragging);
        let away = self.shut_out() || self.peek.is_some();
        if !self.menu_open && !dragging {
            let on_dock = !away && self.is_over();
            // The one under the menu bar has nothing to do with the dock.
            let below_bar = self.open.as_ref().is_some_and(|o| o.id == FROM_BAR);
            let over = on_dock || (!away && !below_bar && self.in_panel());
            if on_dock || !over {
                self.aim = self.cursor_x();
            }
            if self.hover && !over {
                self.left_at = Some(now);
            }
            self.hover = over;
        }

        let magnify = self.hover && self.cfg.magnify && !dragging;
        moving |= approach(&mut self.amount, magnify as u8 as f32, 16.0, dt);
        moving |= approach(&mut self.shine, self.hover as u8 as f32, 9.0, dt);

        let mut hide = away;
        let tuck = match self.cfg.hiding {
            Hiding::Never => false,
            Hiding::Always => true,
            Hiding::Smart => self.covered,
        };
        if tuck && !self.hover && !self.menu_open && !dragging {
            let lingering = self.left_at.is_some_and(|t| (now - t).as_secs_f32() < LINGER);
            moving |= lingering;
            hide |= !lingering;
        }
        moving |= approach(&mut self.slide, hide as u8 as f32, if hide { 11.0 } else { 15.0 }, dt);

        let held = self.press.as_ref().filter(|p| p.dragging).map(|p| p.id);
        let held_inside = held.is_some() && self.held_inside();
        for it in &mut self.items {
            let present = !it.leaving && it.ready();
            let present = present && (held != Some(it.id) || held_inside);
            moving |= approach(&mut it.presence, present as u8 as f32, 13.0, dt);
            moving |= approach(&mut it.drift.0, 0.0, 14.0, dt);
            moving |= approach(&mut it.drift.1, 0.0, 14.0, dt);
        }
        let gfx = &self.gfx;
        self.items.retain(|it| {
            let keep = !it.leaving || it.presence > 0.02;
            if !keep {
                note!("icon gone: {}", it.name);
                gfx.remove(&it.sprite);
            }
            keep
        });

        let m = self.metrics();
        let aim = if dragging { self.cursor_x() } else { self.aim };
        self.layout = layout::arrange(&m, &self.slots(), aim, self.amount);
        let (mid, s) = (self.middle(), self.scale);
        let bar_top = self.canvas_height - self.cfg.edge_gap * s - self.bar_height();
        let floor = self.canvas_height - (self.cfg.edge_gap + PAD_BOTTOM) * s;
        let drop = self.canvas_height - bar_top + 24.0 * s;
        self.gfx.place_bar(&Bar {
            left: mid + self.layout.left,
            width: self.layout.right - self.layout.left,
            top: bar_top,
            height: self.bar_height(),
            slide: self.slide * drop,
            light: (mid + self.cursor_x(), self.canvas_height - self.cursor_up(), self.shine),
        })?;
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
            let lit = self.cfg.running_dots && !it.wins.is_empty() && held != Some(it.id) && it.presence > 0.6;
            self.gfx.place_dot(&it.sprite, lit, mid + p.center, self.canvas_height - (self.cfg.edge_gap + PAD_BOTTOM * 0.48) * s, s)?;
        }

        if self.has_island() {
            let h = self.island.hwnd;
            moving |= self.island.frame(&self.gfx, dt, |r| unsafe {
                let how = SWP_NOACTIVATE;
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, how);
            })?;
        }
        moving |= self.mind_panel(now, away || dragging || self.menu_open)?;
        self.place_label(mid, floor, dragging)?;
        self.place_input();
        // Games run best with nothing at all on top of them.
        let gone = self.shut_out() && self.slide == 1.0;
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
        self.gfx.commit();
        Ok(())
    }

    fn place_label(&mut self, mid: f32, floor: f32, dragging: bool) -> Result<()> {
        let target = (self.hover && self.open.is_none() && !self.menu_open && !dragging && self.slide < 0.3)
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
            Kind::Weather => match (&self.cfg.place, self.current_weather()) {
                (Some(p), Some(w)) => {
                    format!("{}: {}, {}", short(&p.name), weather::degrees(w.celsius, self.fahrenheit()), w.words)
                }
                (Some(p), None) => format!("{}: no weather yet", short(&p.name)),
                _ => "Weather".into(),
            },
            _ => match self.cfg.icons.get(&it.key()) {
                Some(i) if !i.name.is_empty() => i.name.clone(),
                _ => it.name.clone(),
            },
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

    // ---- Panels --------------------------------------------------------------------

    fn in_panel(&self) -> bool {
        let c = self.cursor;
        self.open.as_ref().is_some_and(|o| {
            c.x >= o.area.left && c.x < o.area.right && c.y >= o.area.top && c.y < o.area.bottom
        })
    }

    /// Opens an app's previews once the cursor has settled on it, and closes
    /// whatever is open once it has left. Says whether it is waiting for either.
    fn mind_panel(&mut self, now: Instant, never: bool) -> Result<bool> {
        if never {
            self.close_panel();
            self.resting = None;
            return Ok(false);
        }
        let below_bar = self.open.as_ref().is_some_and(|o| o.id == FROM_BAR);
        let inside = self.in_panel() || (below_bar && self.bar_over == Some(Spot::Weather));
        // On its way up to the panel the pointer may well cross other icons.
        if self.cursor.y < self.rise.0 {
            self.rise.1 = now;
        }
        self.rise.0 = self.cursor.y;
        let rising = self.open.is_some() && !inside && (now - self.rise.1).as_secs_f32() < 0.2;
        let on = (self.hover && !inside && self.slide < 0.3 && self.press.is_none()).then(|| self.under_cursor()).flatten();
        let id = on.map(|i| self.items[i].id);
        if self.resting.map(|r| r.0) != id {
            self.resting = id.map(|id| (id, now));
        }
        if !inside && self.clicked != id {
            self.clicked = None;
        }
        let wanted = on.filter(|&i| self.clicked != Some(self.items[i].id)).filter(|&i| {
            let n = self.items[i].wins.len();
            match self.cfg.previews {
                Previews::Always => n > 0,
                Previews::Several => n > 1,
                Previews::Never => false,
            }
        });
        let opened = self.open.as_ref().map(|o| o.id);
        if let (Some(i), Some((id, since))) = (wanted, self.resting) {
            if opened == Some(id) {
                self.away_since = None;
                return Ok(false);
            }
            // Once one is open, moving along the dock switches at once.
            let patience = if opened.is_some() { 0.08 } else { 0.4 };
            if rising || (now - since).as_secs_f32() < patience {
                return Ok(true);
            }
            self.away_since = None;
            self.open_windows(i)?;
            return Ok(false);
        }
        if opened.is_none() {
            return Ok(false);
        }
        if inside || opened == id {
            self.away_since = None;
            return Ok(false);
        }
        let since = *self.away_since.get_or_insert(now);
        if !rising && (now - since).as_secs_f32() > 0.25 {
            self.close_panel();
            return Ok(false);
        }
        Ok(true)
    }

    fn close_panel(&mut self) {
        self.away_since = None;
        if self.open.take().is_some() {
            unsafe {
                let _ = ShowWindow(self.pane, SW_HIDE);
            }
            self.follow();
        }
    }

    /// Puts the panel's window over an icon. `w`, `h` include the shadow.
    fn place_panel(&self, i: usize, w: f32, h: f32) -> RECT {
        let s = self.scale;
        let mid = self.middle() + self.layout.items[i].center;
        let left = (mid - w / 2.0).clamp(0.0, (self.middle() * 2.0 - w).max(0.0)) as i32 + self.monitor.left;
        let up = self.zoomed() + (PAD_BOTTOM + self.cfg.edge_gap + 8.0 - PANEL_MARGIN) * s;
        let bottom = self.monitor.bottom - up as i32;
        RECT { left, top: bottom - h.ceil() as i32, right: left + w.ceil() as i32, bottom }
    }

    fn reveal_panel(&self, r: RECT) {
        unsafe {
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(self.pane, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
        }
    }

    fn open_windows(&mut self, i: usize) -> Result<()> {
        let s = self.scale;
        let (pad, gap, head, height) = (8.0 * s, 8.0 * s, 24.0 * s, 124.0 * s);
        let m = PANEL_MARGIN * s;
        let it = &self.items[i];
        let id = it.id;
        let wins: Vec<&Win> = it.wins.iter().take(10).collect();
        let shapes: Vec<_> = wins.iter().map(|w| wins::shape(w.hwnd)).collect();
        let room = self.middle() * 2.0 - (m + pad) * 2.0 - 16.0 * s;
        let sizes = layout::previews(&shapes, height, gap + pad * 2.0, room);

        let mut x = m + pad / 2.0;
        let mut tall = 0f32;
        let cells: Vec<Cell> = wins
            .iter()
            .zip(&sizes)
            .map(|(w, &(pw, ph))| {
                let all = D2D_RECT_F { left: x, top: m + pad / 2.0, right: x + pw + pad * 2.0, bottom: m + pad * 1.5 + head + ph };
                let picture = D2D_RECT_F { left: x + pad, top: all.top + head, right: x + pad + pw, bottom: all.top + head + ph };
                let close = D2D_RECT_F { left: picture.right - 16.0 * s, top: all.top + 4.0 * s, right: picture.right, bottom: all.top + 20.0 * s };
                x = all.right;
                tall = tall.max(all.bottom);
                Cell { title: w.title.clone(), all, picture, close }
            })
            .collect();
        let size = (x + pad / 2.0 + m, tall + pad / 2.0 + m);

        let windows: Vec<Preview> = wins
            .iter()
            .zip(&cells)
            .map(|(w, c)| {
                let live = unsafe { DwmRegisterThumbnail(self.pane, wins::hwnd(w.hwnd)) }.ok();
                if let Some(t) = live {
                    let p = &c.picture;
                    let show = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY,
                        rcDestination: RECT { left: p.left as i32, top: p.top as i32, right: p.right as i32, bottom: p.bottom as i32 },
                        opacity: 255,
                        fVisible: true.into(),
                        ..Default::default()
                    };
                    unsafe {
                        let _ = DwmUpdateThumbnailProperties(t, &show);
                    }
                }
                Preview { hwnd: w.hwnd, title: w.title.clone(), live }
            })
            .collect();
        let area = self.place_panel(i, size.0, size.1);
        self.follow_at(Some(area));
        self.gfx.put_panel(&self.panel, &area);
        self.gfx.show_windows(&self.panel, size, s, &self.palette, &cells, None)?;
        self.open = Some(Open { id, windows, cells, size, area, over: None });
        self.reveal_panel(area);
        Ok(())
    }

    /// Windows opened, closed or renamed while their previews are showing.
    fn follow_windows(&mut self) -> Result<()> {
        let Some(o) = self.open.as_ref().filter(|o| !o.windows.is_empty()) else { return Ok(()) };
        let Some(i) = self.items.iter().position(|i| i.id == o.id) else {
            self.close_panel();
            return Ok(());
        };
        // Order changes with every click and doesn't matter here.
        let same = self.items[i].wins.len() == o.windows.len()
            && o.windows.iter().all(|p| self.items[i].wins.iter().any(|w| w.hwnd == p.hwnd && w.title == p.title));
        if same {
            return Ok(());
        }
        if self.items[i].wins.is_empty() {
            self.close_panel();
            return Ok(());
        }
        self.open_windows(i)
    }

    /// Over an icon on the dock, or under the one on the menu bar.
    fn open_forecast(&mut self, i: Option<usize>) -> Result<()> {
        let (Some(place), Some(w)) = (self.cfg.place.clone(), self.current_weather().cloned()) else { return Ok(()) };
        let (s, f) = (self.scale, self.fahrenheit());
        let deg = |c| weather::degrees(c, f);
        let look = tiles::Look { style: tiles::Style::Original, scale: 100 };
        let side = (40.0 * s) as u32;
        let rows: Vec<_> = w
            .days
            .iter()
            .enumerate()
            .map(|(n, d)| {
                let name = if n == 0 { "Today".into() } else { local_weekday(d.weekday) };
                (name, tiles::own(Own::Weather(d.sky), side, look, tiles::Choice::Auto).0, deg(d.low), deg(d.high))
            })
            .collect();
        let words = format!("{}, feels like {}", capital(w.words), deg(w.feels));
        let m = PANEL_MARGIN * s;
        let size = (232.0 * s + m * 2.0, (116.0 + 26.0 * rows.len() as f32) * s + m * 2.0);
        let (id, area) = match i {
            Some(i) => (self.items[i].id, self.place_panel(i, size.0, size.1)),
            None => {
                let (at, m) = (self.below(Spot::Weather), self.monitor);
                let (w, h) = (size.0.ceil() as i32, size.1.ceil() as i32);
                let left = (at.x - w / 2).clamp(m.left, (m.right - w).max(m.left));
                let top = at.y - (PANEL_MARGIN * s) as i32;
                (FROM_BAR, RECT { left, top, right: left + w, bottom: top + h })
            }
        };
        self.follow_at(Some(area));
        self.gfx.put_panel(&self.panel, &area);
        self.gfx.show_forecast(&self.panel, size, s, &self.palette, [&place.name, &deg(w.celsius), &words], &rows)?;
        self.open = Some(Open { id, windows: vec![], cells: vec![], size, area, over: None });
        self.dirty = true;
        self.reveal_panel(area);
        Ok(())
    }

    /// The window under the cursor, and whether it is on the close button.
    fn panel_cell(&self) -> Option<(usize, bool)> {
        let o = self.open.as_ref()?;
        let (x, y) = ((self.cursor.x - o.area.left) as f32, (self.cursor.y - o.area.top) as f32);
        let inside = |r: &D2D_RECT_F| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        o.cells.iter().position(|c| inside(&c.all)).map(|i| (i, inside(&o.cells[i].close)))
    }

    fn panel_move(&mut self) {
        self.dirty = true;
        unsafe {
            let _ = GetCursorPos(&mut self.cursor);
        }
        let over = self.panel_cell().map(|c| c.0);
        if let Some(o) = self.open.as_mut().filter(|o| o.over != over && !o.cells.is_empty()) {
            o.over = over;
            let _ = self.gfx.show_windows(&self.panel, o.size, self.scale, &self.palette, &o.cells, over);
        }
    }

    fn panel_click(&mut self, middle: bool) {
        self.panel_move();
        let Some((i, on_close)) = self.panel_cell() else { return self.close_panel() };
        let Some(h) = self.open.as_ref().map(|o| o.windows[i].hwnd) else { return };
        if middle || on_close {
            wins::close(h);
        } else {
            wins::activate(h);
            self.close_panel();
        }
    }

    /// The canvas lets clicks through, so a second, invisible window sits exactly
    /// over the dock to catch them. It reaches the screen edge: slamming the
    /// mouse down has to hit an icon.
    fn place_input(&mut self) {
        let (mid, m) = (self.middle(), self.monitor);
        let up = if self.slide > 0.5 {
            if (self.cfg.hiding != Hiding::Never || self.summoned) && self.peek.is_none() && !self.shut_out() { 2.0 } else { 0.0 }
        } else if self.hover {
            (self.bar_height() + self.cfg.edge_gap * self.scale).max(self.zoomed() + (PAD_BOTTOM + self.cfg.edge_gap) * self.scale)
        } else {
            self.bar_height() + self.cfg.edge_gap * self.scale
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
        self.cursor_up() < self.bar_height() + (self.cfg.edge_gap + 40.0) * self.scale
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
            let floor = (self.cfg.edge_gap + PAD_BOTTOM) * self.scale;
            self.items[i].drift = (self.cursor_x() - l.items[i].center, floor - self.cursor_up() + self.size / 2.0);
        }
        self.save_pins();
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
            Kind::Weather => 5,
            Kind::Calendar => 6,
            Kind::Bin => 7,
        });
    }

    fn click(&mut self, i: usize, new_window: bool) {
        let win11 = is_windows_11();
        if self.items[i].kind == Kind::App {
            self.close_panel();
            self.clicked = Some(self.items[i].id);
        }
        let it = &self.items[i];
        match it.kind {
            Kind::Launchpad => shell::press(&[VK_LWIN]),
            Kind::Controls if self.cfg.controls_icon == ControlsIcon::Gear => shell::open("ms-settings:", ""),
            Kind::Controls => shell::press(&[VK_LWIN, VK_A]),
            Kind::Calendar if win11 => shell::press(&[VK_LWIN, VK_N]),
            Kind::Calendar => shell::press(&[VK_LWIN, VK_MENU, VK_D]),
            Kind::Weather if self.cfg.place.is_none() => settings::open(Some(settings::WEATHER_PAGE)),
            Kind::Weather => {
                if self.open.is_some() {
                    self.close_panel();
                } else {
                    let _ = self.open_forecast(Some(i));
                }
            }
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
            let (id, tx, pinned) = (it.id, self.tx.clone(), it.pinned);
            shell::start(l, "", move |pin| {
                if pinned {
                    let _ = tx.send(Reply::Moved { id, ident: shell::identify(&pin), pin });
                    post(MSG_REPLY);
                }
            });
            if self.cfg.bounce {
                it.hop = Some(Hop { since: Instant::now(), until_more_than: Some(it.wins.len()) });
            }
            self.dirty = true;
        }
    }

    fn attention(&mut self, h: isize) {
        let front = wins::foreground().0 as isize;
        if let Some(it) = self.items.iter_mut().find(|i| i.wins.iter().any(|w| w.hwnd == h)) {
            if self.cfg.bounce && it.hop.is_none() && h != front {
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
        self.save_pins();
        let _ = self.refresh();
    }

    // ---- Menus -----------------------------------------------------------------------

    fn app_entries(&self, i: usize) -> Vec<Entry> {
        let it = &self.items[i];
        let mut list = vec![];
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
            if self.cfg.menu_bar {
                let on = self.on_bar(it).is_some();
                list.push(item(if on { "Remove from Menu Bar" } else { "Add to Menu Bar" }, Action::ToggleBar));
            }
        }
        if self.file_of(it).is_some() {
            list.push(item("Show in File Explorer", Action::Reveal));
        }
        list.push(item("Change Icon…", Action::Icon));
        if !it.wins.is_empty() {
            list.push(Entry::Line);
            let stuck = it.wins.iter().any(|w| wins::hung(w.hwnd));
            list.push(if stuck { item("Force Quit", Action::ForceQuit) } else { item("Quit", Action::Quit) });
        }
        list
    }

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
        let y = self.monitor.bottom - (size + (PAD_BOTTOM + self.cfg.edge_gap + 10.0) * self.scale) as i32;
        let it = i.map(|i| &self.items[i]);
        let mut list = vec![];
        match it.map(|i| i.kind) {
            Some(Kind::App) => list = self.app_entries(i.unwrap()),
            Some(Kind::Bin) => {
                list.push(item("Open", Action::OpenBin));
                list.push(Entry::Item {
                    text: "Empty Recycle Bin…".into(),
                    action: Action::EmptyBin,
                    ticked: false,
                    enabled: self.bin_empty != Some(true),
                });
                list.push(Entry::Line);
                list.push(item("Change Icon…", Action::Icon));
            }
            _ => {
                let c = &self.cfg;
                let hides = c.hiding != Hiding::Never;
                list.push(item(if hides { "Turn Hiding Off" } else { "Turn Hiding On" }, Action::ToggleHiding));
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
                if it.is_some_and(|i| i.kind != Kind::Line) {
                    list.push(item("Change Icon…", Action::Icon));
                }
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
                self.save_pins();
            }
            (Action::Unpin, Some(i)) => {
                self.unpin(i);
                self.group_pins();
                self.save_pins();
            }
            (Action::ToggleBar, Some(i)) => match (self.on_bar(&self.items[i]), self.items[i].launch.clone()) {
                (Some(n), _) => self.change(|c| drop((n < c.bar_pins.len()).then(|| c.bar_pins.remove(n)))),
                (None, Some(l)) => {
                    let pin = Pin { name: self.items[i].name.clone(), ..l };
                    self.change(|c| c.bar_pins.push(pin));
                }
                _ => {}
            },
            (Action::OpenBarPin(n), _) => self.open_bar_app(n),
            (Action::OffBar(n), _) => self.change(|c| drop((n < c.bar_pins.len()).then(|| c.bar_pins.remove(n)))),
            (Action::Reveal, Some(i)) => {
                if let Some(f) = self.file_of(&self.items[i]) {
                    shell::show_in_explorer(&f);
                }
            }
            (Action::Quit, Some(i)) => self.items[i].wins.iter().for_each(|w| wins::close(w.hwnd)),
            (Action::ForceQuit, Some(i)) => self.items[i].wins.iter().for_each(|w| wins::kill(w.hwnd)),
            (Action::OpenBin, _) => shell::open(shell::BIN, ""),
            (Action::EmptyBin, _) => shell::empty_bin(),
            (Action::ToggleHiding, _) => self.change(|c| {
                c.hiding = if c.hiding == Hiding::Never { Hiding::Always } else { Hiding::Never };
            }),
            (Action::ToggleMagnify, _) => self.change(|c| c.magnify = !c.magnify),
            (Action::Size(s), _) => self.change(|c| {
                c.zoomed = (c.zoomed * s as f32 / c.size).round();
                c.size = s as f32;
            }),
            (Action::ToggleLogin, _) => {
                let on = !setup::opens_at_login();
                let _ = setup::set_login(on);
                self.change(|c| c.open_at_login = on);
            }
            (Action::Settings, _) => settings::open(None),
            (Action::Icon, Some(i)) => settings::open(Some(&self.items[i].key())),
            (Action::Taskbar, _) => {
                self.peek = Some(Instant::now());
                taskbar::reveal();
                // Puts the focus on the tray, which also slides the taskbar up.
                shell::press(&[VK_LWIN, VK_B]);
            }
            (Action::Exit, _) => post(MSG_QUIT),
            (Action::BarSettings, _) => settings::open(Some(settings::BAR_PAGE)),
            (Action::About, _) => shell::open("ms-settings:about", ""),
            (Action::System, _) => shell::open("ms-settings:", ""),
            (Action::Store, _) => shell::open("ms-windows-store:", ""),
            (Action::TaskManager, _) => shell::open("taskmgr.exe", ""),
            (Action::Lock, _) => shell::lock(),
            (Action::Sleep, _) => shell::sleep(),
            (Action::SignOut, _) => shell::end_session("Sign out?", "/l"),
            (Action::Restart, _) => shell::end_session("Restart the computer?", "/r /t 0"),
            (Action::ShutDown, _) => shell::end_session("Shut down the computer?", "/s /t 0"),
            _ => {}
        }
        self.dirty = true;
    }

    // ---- Housekeeping -------------------------------------------------------------------

    fn second(&mut self) -> Result<()> {
        self.seconds = self.seconds.wrapping_add(1);
        let lost = self.gfx.recover_if_lost();
        if lost.is_err() {
            // Liquid glass doesn't get over a lost graphics card, a fresh start does.
            note!("the graphics card went away");
            setup::restart();
        }
        if lost? {
            self.glass = None;
            self.relayout()?;
        }
        self.check_glass()?;
        self.reserve.renew_if_lost(self.monitor);
        self.bar_reserve.renew_if_lost(self.monitor);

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

        // Windows doesn't announce every window, or does so before it shows.
        let front = wins::foreground();
        let known = |h: isize| self.items.iter().any(|i| i.wins.iter().any(|w| w.hwnd == h));
        if front.0 as isize != self.looked_for && wins::listed(front) && !known(front.0 as isize) {
            self.looked_for = front.0 as isize;
            note!("{} was missing", wins::class(front));
            post(MSG_REFRESH);
        }

        let full = wins::foreground_is_fullscreen(self.monitor);
        if full != self.fullscreen {
            self.fullscreen = full;
            self.dirty = true;
        }
        self.mind_edge();
        self.dirty |= self.label.is_some() || self.island.ticks();
        self.sync_bar()?;
        if self.seconds % 10 == 2 {
            self.check_wallpaper()?;
        }

        let t = unsafe { GetLocalTime() };
        if self.today != (t.wMonth, t.wDay) {
            let art = self.calendar();
            if let Some(it) = self.items.iter_mut().find(|i| i.kind == Kind::Calendar) {
                it.art = Some(art);
                let id = it.id;
                self.paint(&[id])?;
            }
        }

        self.reload()?;
        self.ask_weather();
        if self.weather.is_some() && self.current_weather().is_none() {
            self.weather = None;
            self.show_weather()?;
        }
        // Soon after starting, then every six hours.
        if self.seconds % (6 * 3600) == 90 && self.cfg.auto_update && self.update.is_none() {
            let tx = self.tx.clone();
            shell::background(move || {
                if let Some(new) = update::look(update::current()).ok().flatten().and_then(|r| update::fetch(&r)) {
                    let _ = tx.send(Reply::Update(new));
                    post(MSG_REPLY);
                }
            });
        }
        // Changing over takes a second. Do it when nobody is there to notice.
        if self.cfg.auto_update && !self.fullscreen && !self.menu_open && idle_for() > Duration::from_secs(180) {
            if let Some(new) = self.update.take() {
                note!("putting the new version in place");
                setup::close_settings();
                let _ = setup::apply(&new);
            }
        }
        if self.seconds == 30 {
            setup::sweep();
        }
        if self.seconds == 45 {
            self.look_at_taskbar();
        }
        if self.seconds % 5 == 0 {
            self.refresh()?;
        }
        Ok(())
    }

    /// Picks up settings changed in the settings window or by hand.
    fn reload(&mut self) -> Result<()> {
        let seen = config_time();
        if seen.is_none() || seen == self.cfg_seen {
            return Ok(());
        }
        self.cfg_seen = seen;
        match Config::load() {
            Some(Ok(c)) => self.apply(c),
            // A half-typed file is no reason to lose the dock: keep what we have.
            _ => Ok(()),
        }
    }

    fn check_glass(&mut self) -> Result<()> {
        let still = self.slide == 0.0 && self.amount == 0.0 && !self.dirty && self.press.is_none();
        if self.glass.is_some() || !self.palette.blur || self.palette.look != Background::Frosted || self.palette.mirrored || !still {
            return Ok(());
        }
        // The strip of glass above the icons.
        let inset = (self.bar_height() * 0.4) as i32;
        let left = self.monitor.left + (self.middle() + self.layout.left) as i32 + inset;
        let width = (self.layout.right - self.layout.left) as i32 - inset * 2;
        let y = self.monitor.bottom - (self.cfg.edge_gap * self.scale + self.bar_height() - 4.0 * self.scale) as i32;
        let Some(row) = shell::screen_row(left, y, width.max(1)) else { return Ok(()) };
        let real = !self.palette.is_blank_glass(&row);
        self.glass = Some(real);
        if !real {
            self.relayout()?;
        }
        Ok(())
    }

    /// Everything needed to see from afar what is wrong with an icon.
    fn report(&self) {
        let mut out = vec![format!("Dock {}, Windows build {}, {}", env!("CARGO_PKG_VERSION"), windows_build(), std::env::consts::ARCH)];
        out.push(format!("{} frames, {:.1} ms each, {:?}", self.pace.0, self.pace.1 * 1000.0 / self.pace.0.max(1) as f32, self.palette.look));
        out.push(format!("front: {}, fullscreen {}, edge blocked {}, slide {:.2}", wins::class(wins::foreground()), self.fullscreen, self.blocked, self.slide));
        out.push("\r\nICONS".into());
        for it in self.items.iter().filter(|i| i.kind == Kind::App) {
            let l = it.launch.clone().unwrap_or_default();
            let state = if it.pinned { "pinned " } else { "running" };
            out.push(format!("{state}  {}  [{}]  {} {}", it.name, it.key(), l.target, l.args));
            for w in &it.wins {
                out.push(format!("         {:x} {:?} {:?} {:?}", w.hwnd, w.title, w.ident.aumid, w.ident.exe));
            }
        }
        if self.cfg.menu_bar {
            out.push(format!("\r\nMENU BAR\r\nfront: {:?}\r\n{:?}", self.front, self.status));
            out.push(format!("island: {}, {:?}", self.island.describe(), self.island.track));
            let mut spots = vec![Spot::Start, Spot::App, Spot::Hidden, Spot::Weather, Spot::Search, Spot::Controls, Spot::Battery, Spot::Network, Spot::Volume, Spot::Clock];
            spots.extend((0..self.bar_apps.len()).map(Spot::Pin));
            out.push(format!("tray: {}", self.tray.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(" | ")));
            let places: Vec<_> = spots.iter().filter_map(|&s| self.bar.span(s).map(|(l, r)| format!("{s:?} {l:.0}-{r:.0}"))).collect();
            out.push(format!("places: {}, white {}", places.join(", "), self.bar_white));
        }
        out.push(format!("\r\nTASKBAR\r\n{}", shell::taskbar_report()));
        out.push(format!("\r\nLOG\r\n{}", crate::log::all()));
        let _ = std::fs::write(config::report(), out.join("\r\n"));
    }

    /// Whether the dock will be back after the next start of the computer.
    fn stays(&self) -> bool {
        self.cfg.open_at_login && setup::opens_at_login()
    }

    fn shutdown(&mut self) {
        self.reserve.clear();
        self.bar_reserve.clear();
        taskbar::restore();
    }
}

// ---- Windows ----------------------------------------------------------------------

fn show_menu(input: HWND) {
    run_menu(input, false, |d| {
        d.press = None;
        d.menu()
    });
}

fn run_menu(input: HWND, down: bool, make: impl FnOnce(&mut Dock) -> Option<(Option<u32>, i32, i32, Vec<Entry>)>) {
    let Some(Some((id, x, y, entries))) = with(|d| {
        let m = make(d);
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
    let picked = menu::show(input, x, y, down, entries);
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

fn track_leave(h: HWND) {
    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
    unsafe {
        let _ = TrackMouseEvent(&mut t);
    }
}

fn spot(lp: LPARAM) -> (f32, f32) {
    ((lp.0 & 0xFFFF) as i16 as f32, (lp.0 >> 16 & 0xFFFF) as i16 as f32)
}

unsafe extern "system" fn bar_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let input = wins::hwnd(INPUT.load(Relaxed));
    match msg {
        WM_MOUSEMOVE => {
            track_leave(h);
            let (x, y) = spot(lp);
            with(|d| d.bar_move(x, y));
        }
        WM_MOUSELEAVE => {
            with(|d| {
                d.bar_over = None;
                d.dirty = true;
                d.sync_bar()
            });
        }
        WM_LBUTTONDOWN => {
            let (x, y) = spot(lp);
            let hit = with(|d| {
                if d.on_grip(y) {
                    d.bar_grip = Some(d.cfg.bar_height * d.scale - y);
                    SetCapture(h);
                    return None;
                }
                d.island.close();
                let s = d.bar.at(x);
                if let Some(s) = s {
                    d.bar_click(s);
                }
                s
            });
            if let Some(Some(s @ (Spot::Start | Spot::App))) = hit {
                run_menu(input, true, |d| d.bar_menu(Some(s)));
            }
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            with(Dock::bar_release);
        }
        WM_CAPTURECHANGED => {
            with(Dock::bar_release);
        }
        WM_RBUTTONUP => {
            let x = spot(lp).0;
            // An app's icon has a menu of its own.
            let theirs = with(|d| match d.bar.at(x) {
                Some(Spot::Tray(i)) => {
                    d.press_tray(i, true);
                    true
                }
                _ => false,
            });
            if theirs != Some(true) {
                run_menu(input, true, |d| {
                    unsafe {
                        let _ = GetCursorPos(&mut d.cursor);
                    }
                    d.bar_menu(d.bar.at(x).filter(|s| matches!(s, Spot::Pin(_))))
                });
            }
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ScreenToClient(h, &mut p);
            let grip = with(|d| d.bar_grip.is_some() || d.on_grip(p.y as f32)).unwrap_or(false);
            SetCursor(LoadCursorW(None, if grip { IDC_SIZENS } else { IDC_ARROW }).ok());
            return LRESULT(1);
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe extern "system" fn island_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            track_leave(h);
            with(|d| {
                d.island.hover(Some(spot(lp)));
                d.dirty = true;
            });
        }
        WM_MOUSELEAVE => {
            with(|d| {
                d.island.hover(None);
                d.dirty = true;
            });
        }
        WM_LBUTTONDOWN => {
            let (x, y) = spot(lp);
            with(|d| {
                if let (Some(b), Some(p)) = (d.island.click(x, y), &d.player) {
                    p.press(b);
                }
                d.dirty = true;
            });
        }
        WM_RBUTTONUP => run_menu(wins::hwnd(INPUT.load(Relaxed)), true, |d| {
            unsafe {
                let _ = GetCursorPos(&mut d.cursor);
            }
            d.bar_menu(None)
        }),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(None, IDC_ARROW).ok());
            return LRESULT(1);
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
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

unsafe extern "system" fn panel_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut t);
            with(Dock::panel_move);
        }
        WM_MOUSELEAVE => {
            with(Dock::panel_move);
        }
        WM_LBUTTONUP => {
            with(|d| d.panel_click(false));
        }
        WM_MBUTTONUP => {
            with(|d| d.panel_click(true));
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
            if !REFRESHING.swap(true, Relaxed) {
                SetTimer(Some(h), TIMER_REFRESH, 60, None);
            }
        }
        WM_TIMER => match wp.0 {
            TIMER_REFRESH => {
                let _ = KillTimer(Some(h), TIMER_REFRESH);
                REFRESHING.store(false, Relaxed);
                if with(Dock::refresh).is_none() {
                    // Busy. Nobody else is going to say that there is a new window.
                    post(MSG_REFRESH);
                }
            }
            TIMER_BIN => {
                let _ = KillTimer(Some(h), TIMER_BIN);
                with(|d| d.check_bin());
            }
            TIMER_GRACE => {
                let _ = KillTimer(Some(h), TIMER_GRACE);
                with(Dock::refresh);
            }
            TIMER_EDGE => {
                with(Dock::feel_edge);
            }
            TIMER_TASKBAR => {
                let _ = KillTimer(Some(h), TIMER_TASKBAR);
                with(|d| d.look_at_taskbar());
            }
            TIMER_RESERVE => {
                let _ = KillTimer(Some(h), TIMER_RESERVE);
                with(|d| {
                    d.reserve_later = false;
                    d.update_reserve();
                    let _ = d.sync_bar();
                });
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
        MSG_MOVED => {
            MOVED.store(false, Relaxed);
            if with(|d| {
                d.follow();
                d.cfg.hiding == Hiding::Smart
            }) == Some(true)
            {
                post(MSG_REFRESH);
            }
        }
        MSG_TASKBAR => {
            // Explorer writes its shortcuts and its list one after the other.
            SetTimer(Some(h), TIMER_TASKBAR, 800, None);
        }
        // As after a tray icon has changed.
        MSG_PRETEND if wp.0 == 3 => {
            with(|d| {
                d.bar.shown = None;
                d.sync_bar()
            });
        }
        MSG_PRETEND => {
            with(|d| {
                let mut s = d.status.clone().unwrap_or_default();
                let (percent, on) = ((lp.0 & 0xFF) as u8, lp.0 & 0x100 != 0);
                if wp.0 == 1 {
                    s.volume.get_or_insert(status::Volume { percent: 0, muted: true });
                    d.status = Some(s.clone());
                    s.volume = Some(status::Volume { percent, muted: on });
                } else {
                    s.battery.get_or_insert(status::Battery { percent: 0, plugged: !on });
                    d.status = Some(s.clone());
                    s.battery = Some(status::Battery { percent, plugged: on });
                }
                let _ = d.show_status(s);
            });
        }
        MSG_REPORT => {
            with(|d| d.report());
        }
        MSG_RELOAD => {
            with(Dock::reload);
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
        WM_DWMCOLORIZATIONCOLORCHANGED => {
            with(Dock::relayout);
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            with(|d| {
                d.reserve.clear();
                d.bar_reserve.clear();
                d.relayout()
            });
        }
        WM_SETTINGCHANGE => {
            let area = lp.0 != 0 && PCWSTR(lp.0 as *const u16).to_string().is_ok_and(|s| s == "ImmersiveColorSet");
            if area {
                with(Dock::relayout);
            }
        }
        WM_POWERBROADCAST => {
            with(|d| d.status_watch.as_ref().map(|w| w.look()));
            return LRESULT(1);
        }
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_ENDSESSION if wp.0 != 0 => {
            // If Windows starts the dock again, there is no need for the taskbar
            // to come back in between.
            if with(|d| d.stays()) == Some(true) {
                taskbar::leave_hidden();
            }
            with(Dock::shutdown);
        }
        MSG_HAND_OVER => {
            // The taskbar stays hidden, and so does the note of how it was before.
            with(|d| {
                d.reserve.clear();
                d.bar_reserve.clear();
            });
            PostQuitMessage(taskbar::HANDED_OVER);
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
                d.bar_reserve.clear();
                d.update_reserve();
                let _ = d.sync_bar();
            });
            watch_taskbar();
            with(|d| d.tray_watch.as_ref().map(|t| t.look()));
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
        // Buttons and lists move about inside their windows all the time.
        EVENT_OBJECT_LOCATIONCHANGE if GetAncestor(h, GA_ROOT) != h => {}
        EVENT_OBJECT_LOCATIONCHANGE => {
            if !MOVED.swap(true, Relaxed) {
                post(MSG_MOVED);
            }
        }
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

/// Windows report every pixel they move, so this only listens when it matters.
fn watch_moves(on: bool) {
    thread_local!(static HOOK: RefCell<Option<HWINEVENTHOOK>> = const { RefCell::new(None) });
    HOOK.with_borrow_mut(|hook| unsafe {
        if on == hook.is_some() {
            return;
        }
        if let Some(old) = hook.take() {
            let _ = UnhookWinEvent(old);
        } else {
            let how = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let e = EVENT_OBJECT_LOCATIONCHANGE;
            *hook = Some(SetWinEventHook(e, e, None, Some(on_event), 0, 0, how));
        }
    });
}

fn create(class: PCWSTR, proc: WNDPROC, ex: WINDOW_EX_STYLE) -> Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: proc, hInstance: instance, lpszClassName: class, ..Default::default() });
        CreateWindowExW(ex, class, w!("Dock"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)
    }
}

/// Gives the code to end the process with.
pub fn run(crashes: u32) -> Result<i32> {
    unsafe {
        let base = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED;
        let host = create(HOST_CLASS, Some(host_proc), WS_EX_TOOLWINDOW)?;
        HOST.store(host.0 as isize, Relaxed);
        let canvas = create(CANVAS_CLASS, Some(canvas_proc), base | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP)?;
        let pane = create(PANEL_CLASS, Some(panel_proc), (base & !WS_EX_LAYERED) | WS_EX_NOREDIRECTIONBITMAP)?;
        let input = create(INPUT_CLASS, Some(input_proc), base | WS_EX_ACCEPTFILES)?;
        INPUT.store(input.0 as isize, Relaxed);
        let shown = (base & !WS_EX_LAYERED) | WS_EX_NOREDIRECTIONBITMAP;
        let (bar, island) = (create(BAR_CLASS, Some(bar_proc), shown)?, create(ISLAND_CLASS, Some(island_proc), shown)?);
        // Barely there, but enough to count as solid when the mouse asks.
        SetLayeredWindowAttributes(input, COLORREF(0), 1, LWA_ALPHA)?;
        let on = windows::core::BOOL(1);
        for h in [canvas, pane] {
            let _ = DwmSetWindowAttribute(h, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4);
        }

        let mut cfg = match Config::load() {
            Some(Ok(c)) => c,
            Some(Err(e)) => {
                let text = wins::wide(&format!("Dock can't read its settings, so it is using the defaults.\n\n{e}"));
                MessageBoxW(None, &text, w!("Dock"), MB_ICONWARNING);
                Config::default()
            }
            None => {
                let (taskbar, pins) = shell::taskbar_pins(&[]).into_iter().unzip();
                let mut c = Config { pins, taskbar, ..Default::default() };
                if c.pins.is_empty() {
                    c.pins = shell::starter_pins();
                }
                let _ = c.save();
                c
            }
        };
        cfg.pins.dedup();

        // After crashing twice in a row, do without the riskiest part.
        let lens = wants_lens(&cfg) && crashes < 2 && crate::glass::works();
        let mut dock = Dock::new([host, input, canvas, pane, bar, island], cfg, lens)?;
        // Only now that there is something to put in its place.
        taskbar::spawn_guard(crashes);
        if crashes > 0 {
            note!("back after a crash, {crashes} in a row");
        }
        taskbar::hide();
        dock.relayout()?;
        dock.populate()?;
        dock.update_reserve();
        DOCK.set(Some(dock));

        let _ = ShowWindow(canvas, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(input, SW_SHOWNOACTIVATE);
        let _ = RegisterShellHookWindow(host);
        for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)] {
            SetWinEventHook(a, b, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
        watch_taskbar();
        watch_moves(with(|d| d.minds_moves()).unwrap_or(false));
        shell::watch_bin(host, MSG_BIN);
        shell::watch_taskbar_pins(host, MSG_TASKBAR);
        // Whatever was pinned while the dock wasn't running. Right after signing
        // in, Windows needs a while to know its own Store apps, so ask twice.
        post(MSG_TASKBAR);
        SetTimer(Some(host), TIMER_SECOND, 1000, None);

        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    // Left alone, this would be torn down while the process is
                    // unloading, where graphics drivers are known to deadlock.
                    std::mem::forget(DOCK.take());
                    return Ok(msg.wParam.0 as i32);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if with(|d| {
                if !d.dirty {
                    d.gfx.commit();
                }
                d.dirty
            })
            .unwrap_or(false)
            {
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
