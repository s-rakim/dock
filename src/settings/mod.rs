//! The settings window: a web page in a process of its own, so the dock stays
//! small and nothing here can take it down. The two share the settings file; a
//! nudge tells the dock to read it again.

use crate::{
    apps,
    art::{self, Art, Painted},
    config::{self, Config, Icon, Pin, Place},
    dock,
    ident::{self, Ident},
    net,
    pixels::Image,
    release::{self, Release},
    render, setup, shell,
    tiles::{self, Choice, Look, Own, Sky, Style},
    update, weather, wins,
};
use base64::{prelude::BASE64_STANDARD, Engine};
use serde_json::{json, Map, Value};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    process::Command,
    sync::mpsc::{channel, Receiver, Sender},
    time::SystemTime,
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    core::{w, Interface, Result, BOOL, GUID, HSTRING, PCWSTR, PWSTR},
    Devices::Geolocation::{GeolocationAccessStatus, Geolocator},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
        UI::{
            Controls::MARGINS,
            HiDpi::*,
            Input::KeyboardAndMouse::ReleaseCapture,
            Shell::PropertiesSystem::*,
            WindowsAndMessaging::*,
        },
    },
};

/// Asks `open` for the weather page rather than an icon.
pub const BAR_PAGE: &str = "page:bar";
pub const WEATHER_PAGE: &str = "page:weather";

const GENERAL_PAGE: &str = "page:general";

const CLASS: PCWSTR = w!("DockSettings");
const PROJECT: &str = "https://github.com/s-rakim/dock";
const MSG_NEWS: u32 = WM_APP + 1;
const TIMER_FILE: usize = 1;
const TIMER_RETRY: usize = 2;
/// Larger than any sensible icon, small enough not to be a nuisance.
const PICTURE_LIMIT: usize = 4 * 1024 * 1024;

pub fn open(show: Option<&str>) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("--settings").args(show).spawn();
    }
}

struct Entry {
    key: String,
    name: String,
    art: Art,
    /// How to start it, if it is an app.
    pin: Option<Pin>,
}

/// What background threads found out.
enum News {
    Icons(Vec<Entry>),
    Cities(Option<Vec<Place>>),
    Here(std::result::Result<Place, &'static str>),
    Nothing,
    /// `Err` if there was no asking.
    Latest(std::result::Result<Option<Release>, ()>),
    /// Whether the new version is in place.
    Updated(bool),
}

struct Settings {
    hwnd: HWND,
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
    cfg: Config,
    seen: Option<SystemTime>,
    entries: Vec<Entry>,
    pictures: HashMap<String, Option<Image>>,
    scale: f32,
    solid: bool,
    ready: bool,
    show: Option<String>,
    latest: Option<Release>,
    reopen: bool,
    tx: Sender<News>,
    rx: Receiver<News>,
}

thread_local! {
    static SETTINGS: RefCell<Option<Settings>> = const { RefCell::new(None) };
    /// What was done on the page and hasn't been dealt with yet.
    static DONE: RefCell<VecDeque<Value>> = const { RefCell::new(VecDeque::new()) };
}

/// Says whether `f` ran. Windows can call back in the middle of something else.
fn with(f: impl FnOnce(&mut Settings)) -> bool {
    SETTINGS.with(|s| match s.try_borrow_mut().ok().as_mut().and_then(|s| s.as_mut()) {
        Some(s) => {
            f(s);
            true
        }
        None => false,
    })
}

/// Deals with clicks and news in order. None may be lost, so if this is a bad
/// moment it tries again shortly.
fn catch_up(h: HWND) {
    let ran = with(|s| {
        while let Some(m) = DONE.with_borrow_mut(VecDeque::pop_front) {
            s.command(m);
        }
        s.hear();
    });
    if !ran {
        unsafe { SetTimer(Some(h), TIMER_RETRY, 15, None) };
    }
}

fn modified() -> Option<SystemTime> {
    config::path().metadata().ok()?.modified().ok()
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// A painted icon in the form the page wants: plain RGBA, and its text.
fn to_json(key: &str, p: &Painted) -> Value {
    let mut rgba = Vec::with_capacity(p.image.data.len());
    for px in p.image.data.chunks_exact(4) {
        let a = px[3] as u32;
        let plain = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a / 2) / a).min(255) as u8 };
        rgba.extend([plain(px[2]), plain(px[1]), plain(px[0]), px[3]]);
    }
    let text: Vec<Value> = p
        .text
        .iter()
        .map(|t| json!({ "text": t.text, "size": t.size, "weight": t.weight, "y": t.y, "ink": hex(t.ink), "halo": t.halo }))
        .collect();
    json!({ "key": key, "side": p.image.width, "data": BASE64_STANDARD.encode(rgba), "text": text })
}

/// Everything that is on the dock, or would be if it were switched on.
fn survey(cfg: &Config) -> Vec<Entry> {
    let start = Entry { key: config::LAUNCHPAD.into(), name: "Start".into(), art: Art::Own(Own::Start), pin: None };
    let mut list = vec![start];
    let mut known: Vec<Ident> = vec![];
    // Those only on the menu bar come after those on the dock.
    let on_bar = cfg.bar_pins.iter().filter(|b| !cfg.pins.iter().any(|p| shell::key_of(p) == shell::key_of(b)));
    for pin in cfg.pins.iter().chain(on_bar) {
        let id = shell::identify(pin);
        let key = id.key().map_or_else(|| pin.target.to_lowercase(), str::to_owned);
        let target = apps::mend(pin).map_or_else(|| pin.target.clone(), |p| p.target);
        if let Some(image) = shell::icon(&target).or_else(shell::generic_icon) {
            list.push(Entry { key, name: pin.name.clone(), art: Art::App(image), pin: Some(pin.clone()) });
        }
        known.push(id);
    }
    let pinned = known.len();
    for win in wins::list() {
        let ids = known.iter().enumerate().map(|(i, id)| (id, i < pinned));
        let Some(key) = win.ident.key().map(str::to_owned) else { continue };
        if ident::best_match(ids, &win.ident, None).is_some() || wins::class(wins::hwnd(win.hwnd)) == "DockSettings" {
            continue;
        }
        known.push(win.ident.clone());
        if let (launch, Some(image)) = shell::describe(&win) {
            let name = launch.as_ref().map_or(win.title, |l| l.name.clone());
            list.push(Entry { key, name, art: Art::App(image), pin: launch });
        }
    }
    let (month, day) = dock::today();
    list.push(Entry { key: config::CONTROLS.into(), name: cfg.controls_icon.name().into(), art: Art::Own(Own::Gear), pin: None });
    let sunny = Art::Weather { sky: Sky::SunCloud, degrees: "18°".into() };
    list.push(Entry { key: config::WEATHER.into(), name: "Weather".into(), art: sunny, pin: None });
    list.push(Entry { key: config::CALENDAR.into(), name: "Calendar".into(), art: Art::Calendar { month, day }, pin: None });
    if let Some(bin) = shell::icon(shell::BIN) {
        list.push(Entry { key: config::BIN.into(), name: "Recycle Bin".into(), art: Art::Bin(bin), pin: None });
    }
    list
}

/// Where the user is, if Windows may say, to about a kilometre.
fn locate() -> std::result::Result<Place, &'static str> {
    let unknown = |_| "Windows couldn't tell where you are.";
    let access = Geolocator::RequestAccessAsync().and_then(|a| a.join()).map_err(unknown)?;
    if access != GeolocationAccessStatus::Allowed {
        return Err("Location is off for desktop apps. You can turn it on in Windows Settings, under Privacy.");
    }
    let at = Geolocator::new()
        .and_then(|g| g.GetGeopositionAsync())
        .and_then(|p| p.join())
        .and_then(|p| p.Coordinate()?.Point()?.Position())
        .map_err(unknown)?;
    let round = |x: f64| (x * 100.0).round() / 100.0;
    Ok(Place { name: "Here".into(), latitude: round(at.Latitude), longitude: round(at.Longitude) })
}

impl Settings {
    fn send(&self, message: Value) {
        if self.ready {
            unsafe {
                let _ = self.view.PostWebMessageAsJson(&HSTRING::from(message.to_string()));
            }
        }
    }

    fn in_background(&self, f: impl FnOnce() -> News + Send + 'static) {
        let (tx, to) = (self.tx.clone(), self.hwnd.0 as isize);
        shell::background(move || {
            let _ = tx.send(f());
            unsafe {
                let _ = PostMessageW(Some(wins::hwnd(to)), MSG_NEWS, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn look_around(&self) {
        let cfg = self.cfg.clone();
        self.in_background(move || News::Icons(survey(&cfg)));
    }

    fn send_state(&self) {
        let mut c = serde_json::to_value(&self.cfg).unwrap_or_default();
        if let Some(c) = c.as_object_mut() {
            c.remove("pin");
            c.remove("bar_pin");
        }
        self.send(json!({
            "type": "state",
            "config": c,
            "accent": hex(render::accent()),
            "fahrenheit": shell::uses_fahrenheit(),
            "login": setup::opens_at_login(),
            "version": env!("CARGO_PKG_VERSION"),
            "solid": self.solid,
            "on_bar": self.cfg.bar_pins.iter().map(shell::key_of).collect::<Vec<_>>(),
        }));
    }

    fn send_icons(&mut self) {
        let list: Vec<Value> = self.entries.iter().map(|e| json!({ "key": e.key, "name": e.name, "app": e.pin.is_some() })).collect();
        self.send(json!({ "type": "icons", "list": list }));
        self.send_images();
        if let Some(key) = self.show.take() {
            self.send(json!({ "type": "show", "key": key }));
        }
    }

    /// Paints every icon the way the dock would right now.
    fn send_images(&mut self) {
        if !self.ready || self.entries.is_empty() {
            return;
        }
        for path in self.entries.iter().map(|e| self.cfg.picture(&e.key)).filter(|p| !p.is_empty()) {
            if !self.pictures.contains_key(path) {
                self.pictures.insert(path.to_owned(), shell::picture(path));
            }
        }
        if !self.pictures.contains_key(config::FINDER) {
            self.pictures.insert(config::FINDER.into(), shell::picture(config::FINDER));
        }
        let accent = render::accent();
        let look = self.cfg.look(accent);
        let (large, small) = ((84.0 * self.scale) as u32, (52.0 * self.scale) as u32);
        let start = Art::Own(match self.cfg.start_icon {
            config::StartIcon::Tile => Own::Start,
            config::StartIcon::Logo => Own::Logo,
            config::StartIcon::Grid => Own::Grid,
        });
        let controls = Art::Own(match self.cfg.controls_icon {
            config::ControlsIcon::Gear => Own::Gear,
            config::ControlsIcon::Switches => Own::Controls,
        });

        type Job<'a> = (String, &'a Art, Option<&'a Image>, u32, Look, Choice);
        let mut jobs: Vec<Job> = self
            .entries
            .iter()
            .map(|e| {
                let picture = self.pictures.get(self.cfg.picture(&e.key)).and_then(Option::as_ref);
                let art = match e.key.as_str() {
                    config::LAUNCHPAD => &start,
                    config::CONTROLS => &controls,
                    _ => &e.art,
                };
                (e.key.clone(), art, picture, large, look, self.cfg.choice(&e.key))
            })
            .collect();

        // Samples for the choices that apply to more than one icon.
        let apps: Vec<&Entry> = self.entries.iter().filter(|e| matches!(e.art, Art::App(_))).take(2).collect();
        let tint = tiles::hex(&self.cfg.tint).unwrap_or(accent);
        let styles = [
            ("original", Style::Original),
            ("logos", Style::Bare),
            ("light", Style::Light),
            ("vivid", Style::Vivid),
            ("dark", Style::Dark),
            ("tinted", Style::Tinted(tint)),
        ];
        for (name, style) in styles {
            for (n, e) in apps.iter().enumerate() {
                jobs.push((format!("{name}:{n}"), &e.art, None, small, Look { style, scale: 100 }, Choice::Auto));
            }
        }
        let own = [Own::Start, Own::Logo, Own::Grid, Own::Gear, Own::Controls].map(Art::Own);
        let names = ["start:tile", "start:logo", "start:grid", "controls:gear", "controls:switches"];
        for (name, art) in names.iter().zip(&own) {
            jobs.push((name.to_string(), art, None, small, look, Choice::Auto));
        }
        if let Some(e) = self.entries.iter().find(|e| e.key == config::EXPLORER) {
            jobs.push(("explorer:false".into(), &e.art, None, small, look, Choice::Auto));
            let finder = self.pictures.get(config::FINDER).and_then(Option::as_ref);
            jobs.push(("explorer:true".into(), &e.art, finder, small, look, Choice::Auto));
        }

        let list = art::in_parallel(&jobs, |(key, art, picture, side, look, choice)| {
            to_json(key, &art::paint(art, *picture, *side, *look, *choice))
        });
        self.send(json!({ "type": "images", "list": list }));
    }

    /// Changes the file, starting from what is in it: the dock writes it too.
    fn change(&mut self, f: impl FnOnce(&mut Config)) {
        let mut c = match Config::load() {
            Some(Ok(c)) => c,
            _ => self.cfg.clone(),
        };
        f(&mut c);
        self.cfg = c.tidied();
        let _ = self.cfg.save();
        self.seen = modified();
        unsafe {
            if let Ok(dock) = FindWindowW(dock::HOST_CLASS, None) {
                let _ = PostMessageW(Some(dock), dock::MSG_RELOAD, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn change_icon(&mut self, key: &str, f: impl FnOnce(&mut Icon)) {
        self.change(|c| f(c.icons.entry(key.to_owned()).or_default()));
        self.send_images();
    }

    /// Deletes pictures no icon uses any more. Only ever looks in our own folder.
    fn tidy_pictures(&self) {
        let used: HashSet<&str> = self.cfg.icons.values().map(|i| i.picture.as_str()).collect();
        for e in fs::read_dir(config::pictures()).into_iter().flatten().flatten() {
            if !used.contains(e.path().to_string_lossy().as_ref()) {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    /// Keeps a copy: the original may be on a stick, or in Downloads.
    fn keep_picture(&mut self, key: &str, data: &str) -> Option<()> {
        let png = BASE64_STANDARD.decode(data).ok()?;
        if png.len() > PICTURE_LIMIT || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
            return None;
        }
        // Named after its content, so that a new picture is a new path.
        let mut h = DefaultHasher::new();
        png.hash(&mut h);
        let path = config::pictures().join(format!("{:016x}.png", h.finish()));
        fs::create_dir_all(config::pictures()).ok()?;
        fs::write(&path, png).ok()?;
        let path = path.to_string_lossy().into_owned();
        self.pictures.insert(path.clone(), Some(shell::picture(&path)?));
        self.change_icon(key, |i| i.picture = path);
        self.tidy_pictures();
        Some(())
    }

    /// Something was done on the page.
    fn command(&mut self, m: Value) {
        let text = |k: &str| m[k].as_str().unwrap_or_default().to_owned();
        let (key, what) = (text("key"), text("what"));
        match m["cmd"].as_str().unwrap_or_default() {
            "ready" => {
                self.ready = true;
                self.send_state();
                self.look_around();
            }
            "set" => {
                let patch: Map<String, Value> = m["patch"].as_object().cloned().unwrap_or_default();
                let on_icons = ["icon_style", "tint", "tile_scale", "start_icon", "controls_icon", "finder"];
                let repaint = patch.keys().any(|k| on_icons.contains(&k.as_str()));
                self.change(|c| {
                    if let Ok(new) = c.patched(patch) {
                        *c = new;
                    }
                });
                if repaint {
                    self.send_images();
                }
            }
            "icon" if !key.is_empty() => {
                let field = |k: &str| m["patch"][k].as_str().map(|s| s.chars().take(120).collect::<String>());
                let (name, tile, picture) = (field("name"), field("tile"), field("picture"));
                self.change_icon(&key, |i| {
                    i.name = name.unwrap_or(std::mem::take(&mut i.name));
                    i.tile = tile.unwrap_or(std::mem::take(&mut i.tile));
                    // Pictures arrive by their own command; here one can only go.
                    if picture.is_some() {
                        i.picture.clear();
                    }
                });
                self.tidy_pictures();
            }
            "picture" if !key.is_empty() => {
                let ok = self.keep_picture(&key, m["data"].as_str().unwrap_or_default()).is_some();
                self.send_state();
                if !ok {
                    self.send(json!({ "type": "problem", "text": "That picture couldn't be used." }));
                }
            }
            "bar-pin" => {
                let app = self.entries.iter().find(|e| e.key == key).and_then(|e| Some(Pin { name: e.name.clone(), ..e.pin.clone()? }));
                self.change(|c| {
                    let had = c.bar_pins.len();
                    c.bar_pins.retain(|p| shell::key_of(p) != key);
                    if let Some(pin) = app.filter(|_| c.bar_pins.len() == had) {
                        c.bar_pins.push(pin);
                    }
                });
                self.send_state();
            }
            "icon-reset" => {
                self.change(|c| {
                    c.icons.remove(&key);
                });
                self.send_images();
                self.tidy_pictures();
            }
            "reset-icons" => {
                self.change(|c| c.icons.clear());
                self.send_images();
                self.tidy_pictures();
            }
            "reset" => {
                self.change(|c| {
                    *c = Config {
                        pins: std::mem::take(&mut c.pins),
                        bar_pins: std::mem::take(&mut c.bar_pins),
                        // Or what was taken off the dock would be back.
                        taskbar: std::mem::take(&mut c.taskbar),
                        place: c.place.take(),
                        open_at_login: c.open_at_login,
                        ..Default::default()
                    }
                });
                self.send_state();
                self.send_images();
                self.tidy_pictures();
            }
            "login" => {
                let on = m["on"] == true;
                let _ = setup::set_login(on);
                self.change(|c| c.open_at_login = on);
                self.send_state();
            }
            "cities" => {
                let path = weather::search_path(&text("query"));
                self.in_background(move || {
                    News::Cities(net::get(weather::SEARCH_HOST, &path).as_deref().and_then(weather::cities))
                });
            }
            "locate" => self.in_background(|| News::Here(locate())),
            "update" if what == "check" => self.in_background(|| News::Latest(update::look(update::current()))),
            "update" => {
                if let Some(r) = self.latest.clone() {
                    self.in_background(move || {
                        News::Updated(update::fetch(&r).is_some_and(|new| setup::apply(&new).is_ok()))
                    });
                }
            }
            "open" if what == "report" => self.in_background(|| {
                dock::ask_for_report();
                shell::open("notepad.exe", &format!("\"{}\"", config::report().display()));
                News::Nothing
            }),
            "open" if what == "project" => shell::open(PROJECT, ""),
            "open" if what == "file" => shell::open("notepad.exe", &format!("\"{}\"", config::path().display())),
            "window" => self.window(&what, &text("edge")),
            _ => {}
        }
    }

    fn hear(&mut self) {
        while let Ok(news) = self.rx.try_recv() {
            match news {
                News::Icons(entries) => {
                    self.entries = entries;
                    self.send_icons();
                }
                News::Cities(list) => self.send(json!({ "type": "cities", "list": list })),
                News::Here(Ok(place)) => {
                    self.change(|c| c.place = Some(place));
                    self.send_state();
                }
                News::Nothing => {}
                News::Latest(found) => {
                    let newer = found.as_ref().ok().and_then(|f| f.as_ref()).map(|r| release::show(r.version));
                    self.send(json!({ "type": "update", "newer": newer, "failed": found.is_err() }));
                    self.latest = found.ok().flatten();
                }
                News::Updated(true) => {
                    // This window belongs to the old version: open the new one's.
                    self.reopen = true;
                    self.window("close", "");
                }
                News::Updated(false) => self.send(json!({ "type": "update", "failed": true })),
                News::Here(Err(why)) => self.send(json!({ "type": "cities", "problem": why, "list": [] })),
            }
        }
    }

    /// The file changed under us: a menu on the dock, or an editor.
    fn check_file(&mut self) {
        let now = modified();
        if now == self.seen {
            return;
        }
        self.seen = now;
        if let Some(Ok(c)) = Config::load() {
            let pins = c.pins != self.cfg.pins;
            self.cfg = c;
            self.send_state();
            if pins {
                self.look_around();
            } else {
                self.send_images();
            }
        }
    }

    // ---- The window --------------------------------------------------------------

    fn window(&self, what: &str, edge: &str) {
        let grab = |part: u32| unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ReleaseCapture();
            let at = LPARAM(((p.y as u32) << 16 | (p.x as u32 & 0xffff)) as i32 as isize);
            let _ = PostMessageW(Some(self.hwnd), WM_NCLBUTTONDOWN, WPARAM(part as usize), at);
        };
        unsafe {
            match what {
                "close" => {
                    let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                "minimize" => {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                }
                "zoom" => {
                    let zoomed = IsZoomed(self.hwnd).as_bool();
                    let _ = ShowWindow(self.hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
                }
                "drag" => grab(HTCAPTION),
                "resize" => grab(match edge {
                    "top" => HTTOP,
                    "bottom" => HTBOTTOM,
                    "left" => HTLEFT,
                    "right" => HTRIGHT,
                    "topleft" => HTTOPLEFT,
                    "topright" => HTTOPRIGHT,
                    "bottomleft" => HTBOTTOMLEFT,
                    _ => HTBOTTOMRIGHT,
                }),
                _ => {}
            }
        }
    }

    fn fit(&self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
            let _ = self.controller.SetBounds(r);
        }
    }

    fn come_forward(&mut self, show: Option<String>) {
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(self.hwnd);
        }
        if let Some(key) = show {
            // An app that was opened since isn't in the list yet.
            self.show = Some(key);
            self.look_around();
        }
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // The page draws the title bar, so the whole window is content.
        WM_NCCALCSIZE if wp.0 != 0 => {
            if IsZoomed(h).as_bool() {
                // A maximised window sticks out of the screen by its borders.
                let p = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                let dpi = GetDpiForWindow(h);
                let edge = |i| GetSystemMetricsForDpi(i, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                let (x, y) = (edge(SM_CXSIZEFRAME), edge(SM_CYSIZEFRAME));
                let r = &mut p.rgrc[0];
                *r = RECT { left: r.left + x, top: r.top + y, right: r.right - x, bottom: r.bottom - y };
            }
            return LRESULT(0);
        }
        WM_SIZE => {
            with(|s| s.fit());
        }
        WM_GETMINMAXINFO => {
            let k = GetDpiForWindow(h) as f32 / 96.0;
            let m = &mut *(lp.0 as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT { x: (740.0 * k) as i32, y: (480.0 * k) as i32 };
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER);
            with(|s| {
                s.scale = (wp.0 & 0xffff) as f32 / 96.0;
                s.send_images();
            });
        }
        WM_SETFOCUS => {
            with(|s| {
                let _ = s.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            });
        }
        WM_ERASEBKGND => {
            // Black is what Windows replaces with its frosted glass.
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            FillRect(HDC(wp.0 as _), &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            return LRESULT(1);
        }
        WM_COPYDATA => {
            let d = &*(lp.0 as *const COPYDATASTRUCT);
            let bytes = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
            let show = std::str::from_utf8(bytes).ok().filter(|s| !s.is_empty()).map(str::to_owned);
            with(|s| s.come_forward(show));
            return LRESULT(1);
        }
        MSG_NEWS => catch_up(h),
        WM_TIMER if wp.0 == TIMER_RETRY => {
            let _ = KillTimer(Some(h), TIMER_RETRY);
            catch_up(h);
        }
        WM_TIMER => {
            with(Settings::check_file);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

/// So the dock shows this as an app of its own, and can start it again.
fn introduce(h: HWND) -> Result<()> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h)?;
        let set = |pid, value: &str| {
            let key = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid };
            store.SetValue(&key, &value.into())
        };
        let exe = std::env::current_exe().unwrap_or_default();
        set(2, &format!("\"{}\" --settings", exe.display()))?;
        set(4, "Dock Settings")?;
        set(5, "s-rakim.Dock.Settings")
    }
}

fn create_window() -> Result<(HWND, f32, bool)> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let icon = LoadImageW(Some(instance), PCWSTR(1 as _), IMAGE_ICON, 256, 256, LR_DEFAULTCOLOR)
            .map(|i| HICON(i.0))
            .unwrap_or_default();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: CLASS,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let mut work = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as _), Default::default())?;
        let k = GetDpiForSystem() as f32 / 96.0;
        let (w, h) = (work.right - work.left, work.bottom - work.top);
        let (cw, ch) = (((900.0 * k) as i32).min(w), ((680.0 * k) as i32).min(h));
        let hwnd = CreateWindowExW(
            Default::default(),
            CLASS,
            w!("Dock Settings"),
            // No system menu, or Windows would draw its own buttons over the page's.
            (WS_OVERLAPPEDWINDOW & !WS_SYSMENU) | WS_CLIPCHILDREN,
            work.left + (w - cw) / 2,
            work.top + (h - ch) / 2,
            cw,
            ch,
            None,
            None,
            Some(instance),
            None,
        )?;
        let _ = introduce(hwnd);

        let dark = BOOL::from(!render::apps_are_light());
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let all = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &all);
        let glass = DWMSBT_TRANSIENTWINDOW;
        let frosted = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &glass as *const _ as _, 4).is_ok();
        // Take the new frame rules into account.
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        Ok((hwnd, k, !frosted || !render::can_blur()))
    }
}

fn create_view(hwnd: HWND) -> webview2_com::Result<(ICoreWebView2Controller, ICoreWebView2)> {
    let (tx, rx) = channel();
    let folder = HSTRING::from(config::cache().as_os_str());
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |done| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, None, &done).map_err(Error::WindowsError)
        }),
        Box::new(move |result, env| {
            result?;
            let _ = tx.send(env);
            Ok(())
        }),
    )?;
    let env = rx.recv().ok().flatten().ok_or(windows::core::Error::from(E_POINTER))?;
    let (tx, rx) = channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |done| unsafe { env.CreateCoreWebView2Controller(hwnd, &done).map_err(Error::WindowsError) }),
        Box::new(move |result, controller| {
            result?;
            let _ = tx.send(controller);
            Ok(())
        }),
    )?;
    let controller = rx.recv().ok().flatten().ok_or(windows::core::Error::from(E_POINTER))?;
    let view = unsafe { controller.CoreWebView2()? };
    Ok((controller, view))
}

fn page() -> String {
    include_str!("index.html")
        .replace("/*style*/", include_str!("style.css"))
        .replace("/*script*/", include_str!("app.js"))
}

pub fn run(show: Option<String>) -> std::result::Result<(), String> {
    // One is enough: bring the first one forward.
    if let Ok(h) = unsafe { FindWindowW(CLASS, None) } {
        let show = show.unwrap_or_default();
        let data = COPYDATASTRUCT { dwData: 0, cbData: show.len() as u32, lpData: show.as_ptr() as _ };
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            SendMessageW(h, WM_COPYDATA, Some(WPARAM(0)), Some(LPARAM(&data as *const _ as isize)));
        }
        return Ok(());
    }

    let text = |e: windows::core::Error| e.message().to_string();
    let (hwnd, scale, solid) = create_window().map_err(text)?;
    let Ok((controller, view)) = create_view(hwnd) else {
        // Windows 10 may lack the part of Edge this is drawn with.
        shell::open("notepad.exe", &format!("\"{}\"", config::path().display()));
        return Err("The settings window needs Microsoft Edge WebView2, which isn't on this computer. \
                    The settings file is open in Notepad instead."
            .into());
    };
    unsafe {
        let start = || -> Result<()> {
            let s = view.Settings()?;
            s.SetAreDefaultContextMenusEnabled(false)?;
            s.SetAreDevToolsEnabled(false)?;
            s.SetIsZoomControlEnabled(false)?;
            s.SetIsStatusBarEnabled(false)?;
            if let Ok(s) = s.cast::<ICoreWebView2Settings3>() {
                s.SetAreBrowserAcceleratorKeysEnabled(false)?;
            }
            controller
                .cast::<ICoreWebView2Controller2>()?
                .SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 0, R: 0, G: 0, B: 0 })?;
            let mut token = 0;
            view.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut message = PWSTR::null();
                    args.TryGetWebMessageAsString(&mut message)?;
                    let m = message.to_string().ok();
                    CoTaskMemFree(Some(message.0 as _));
                    if let Some(m) = m.and_then(|m| serde_json::from_str(&m).ok()) {
                        DONE.with_borrow_mut(|d| d.push_back(m));
                        let _ = PostMessageW(Some(hwnd), MSG_NEWS, WPARAM(0), LPARAM(0));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            // The page is loaded once and never leaves, whatever gets dropped on it.
            let loaded = std::cell::Cell::new(false);
            view.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| match args {
                    Some(args) => args.SetCancel(loaded.replace(true)),
                    None => Ok(()),
                })),
                &mut token,
            )
        };
        start().map_err(text)?;
        let (tx, rx) = channel();
        let cfg = Config::load().and_then(|c| c.ok()).unwrap_or_default();
        SETTINGS.set(Some(Settings {
            hwnd,
            controller,
            view: view.clone(),
            cfg,
            seen: modified(),
            entries: vec![],
            pictures: HashMap::new(),
            scale,
            solid,
            ready: false,
            show,
            latest: None,
            reopen: false,
            tx,
            rx,
        }));
        with(|s| s.fit());
        view.NavigateToString(&HSTRING::from(page())).map_err(text)?;
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        with(|s| {
            let _ = s.controller.SetIsVisible(true);
            let _ = s.controller.NotifyParentWindowPositionChanged();
        });
        let _ = SetForegroundWindow(hwnd);
        SetTimer(Some(hwnd), TIMER_FILE, 1000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(s) = SETTINGS.take() {
            let _ = s.controller.Close();
            if s.reopen {
                open(Some(GENERAL_PAGE));
            }
        }
    }
    Ok(())
}
