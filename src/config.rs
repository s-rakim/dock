use crate::tiles::{Choice, Look, Style, SCALE};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::{Path, PathBuf}};

/// The dock's own icons, as settings for them are filed.
pub const LAUNCHPAD: &str = "launchpad";
pub const CONTROLS: &str = "control-center";
pub const CALENDAR: &str = "calendar";
pub const WEATHER: &str = "weather";
pub const BIN: &str = "recycle-bin";

/// File Explorer, as Windows identifies it.
pub const EXPLORER: &str = "microsoft.windows.explorer";
/// Stands for the picture that comes with the dock.
pub const FINDER: &str = "finder";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Icon size at rest, in pixels at 100% scaling.
    pub size: f32,
    pub magnify: bool,
    /// Icon size under the cursor.
    pub zoomed: f32,
    pub spacing: Spacing,
    /// Distance from the edge of the screen.
    pub edge_gap: f32,
    pub theme: Theme,
    pub background: Background,

    pub icon_style: IconStyle,
    /// `#rrggbb` for tinted tiles. Empty follows Windows' accent colour.
    pub tint: String,
    /// Tile size in percent.
    pub tile_scale: u32,
    pub start_icon: StartIcon,
    pub controls_icon: ControlsIcon,
    /// Show File Explorer with the Finder's face.
    pub finder: bool,

    pub hiding: Hiding,
    /// Pushing the pointer against the bottom edge brings the dock up even while
    /// an app has the whole screen.
    pub over_fullscreen: bool,
    /// Which apps show their windows while the cursor rests on them.
    pub previews: Previews,
    /// Clicking the app you are already in minimises it, as the taskbar does.
    pub click_minimizes: bool,
    pub open_at_login: bool,
    /// Fetch new versions and put them in place while nobody is looking.
    pub auto_update: bool,
    /// Hop while an app is starting or wants attention.
    pub bounce: bool,
    /// The dots under running apps.
    pub running_dots: bool,

    /// The bar along the top of the screen, and its height at 100% scaling.
    pub menu_bar: bool,
    pub bar_height: f32,
    pub bar_app: bool,
    pub bar_hidden: bool,
    pub bar_weather: bool,
    pub bar_search: bool,
    pub bar_controls: bool,
    pub bar_status: bool,
    pub bar_clock: bool,
    /// The black pill in the middle of it.
    pub island: bool,

    pub launchpad: bool,
    pub control_center: bool,
    pub calendar: bool,
    pub weather: bool,
    pub recycle_bin: bool,
    pub degrees: Degrees,

    // From 1.0, where these were only on or off.
    #[serde(skip_serializing)]
    pub tiles: Option<bool>,
    #[serde(skip_serializing)]
    pub autohide: Option<bool>,

    /// What the taskbar had pinned when last looked at, so that only what is new
    /// there is added here, and what was taken off the dock stays off.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taskbar: Vec<String>,

    /// Where the weather is for. Nothing is looked up until there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,

    #[serde(rename = "pin")]
    pub pins: Vec<Pin>,
    /// Apps on the menu bar.
    #[serde(rename = "bar_pin", skip_serializing_if = "Vec::is_empty")]
    pub bar_pins: Vec<Pin>,
    /// Changes to single icons, by app.
    #[serde(rename = "icon")]
    pub icons: BTreeMap<String, Icon>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Auto,
    Light,
    Dark,
}

/// What the icons sit on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Background {
    /// Clear, and bent at the edges.
    Liquid,
    Frosted,
    /// Nothing at all, only the icons.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Spacing {
    Compact,
    Normal,
    Spacious,
}

impl Spacing {
    /// Space between icons relative to their size.
    pub fn gap(self) -> f32 {
        match self {
            Spacing::Compact => 0.06,
            Spacing::Normal => 0.14,
            Spacing::Spacious => 0.26,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IconStyle {
    Original,
    /// No tiles anywhere, the dock's own icons included.
    Logos,
    Light,
    Vivid,
    Dark,
    Tinted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartIcon {
    Tile,
    Logo,
    Grid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlsIcon {
    /// Opens Settings, as it does on a Mac.
    Gear,
    /// Opens Quick Settings, or the Action Center.
    Switches,
}

impl ControlsIcon {
    pub fn name(self) -> &'static str {
        match self {
            ControlsIcon::Gear => "Settings",
            ControlsIcon::Switches => "Control Center",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hiding {
    Never,
    /// Whenever the cursor is elsewhere.
    Always,
    /// Only while a window is in the way.
    Smart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Previews {
    Always,
    /// Apps with more than one window, where there is a choice to make.
    Several,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Degrees {
    /// As is usual where the user lives.
    Auto,
    Celsius,
    Fahrenheit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub name: String,
    /// A shortcut, a program, a folder or `shell:AppsFolder\\<app id>`.
    pub target: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
}

/// What the user changed about one icon. Empty means as it comes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Icon {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// A picture to use instead of the app's own.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub picture: String,
    /// `#rrggbb`, or `none` for no tile.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tile: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            size: 52.0,
            magnify: true,
            zoomed: 88.0,
            spacing: Spacing::Normal,
            edge_gap: 6.0,
            theme: Theme::Auto,
            background: Background::Liquid,
            icon_style: IconStyle::Light,
            tint: String::new(),
            tile_scale: 100,
            start_icon: StartIcon::Tile,
            controls_icon: ControlsIcon::Gear,
            finder: false,
            hiding: Hiding::Never,
            over_fullscreen: true,
            previews: Previews::Always,
            click_minimizes: true,
            open_at_login: true,
            auto_update: true,
            bounce: true,
            running_dots: true,
            menu_bar: true,
            bar_height: 28.0,
            bar_app: true,
            bar_hidden: true,
            bar_weather: true,
            bar_search: true,
            bar_controls: true,
            bar_status: true,
            bar_clock: true,
            island: true,
            launchpad: true,
            control_center: true,
            calendar: true,
            weather: true,
            recycle_bin: true,
            degrees: Degrees::Auto,
            tiles: None,
            autohide: None,
            taskbar: vec![],
            place: None,
            pins: vec![],
            bar_pins: vec![],
            icons: BTreeMap::new(),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text).map(Self::tidied)
    }

    /// Brings values back into range and drops what says nothing.
    pub fn tidied(mut self) -> Self {
        self.size = self.size.clamp(24.0, 128.0);
        self.zoomed = self.zoomed.clamp(self.size, 256.0);
        self.edge_gap = self.edge_gap.clamp(0.0, 64.0);
        self.tile_scale = self.tile_scale.clamp(*SCALE.start(), *SCALE.end());
        if self.tiles.take() == Some(false) {
            self.icon_style = IconStyle::Original;
        }
        if self.autohide.take() == Some(true) {
            self.hiding = Hiding::Always;
        }
        if self.place.as_ref().is_some_and(|p| !(p.latitude.abs() <= 90.0 && p.longitude.abs() <= 180.0)) {
            self.place = None;
        }
        // Up to 1.1.0 an app that was stuck, or slow to start, could end up here as
        // the part of Windows that was standing in for it.
        self.pins.retain(|p| {
            let file = p.target.rsplit('\\').next().unwrap_or_default().to_lowercase();
            !matches!(file.as_str(), "dwm.exe" | "applicationframehost.exe")
        });
        self.bar_height = if self.bar_height.is_finite() { self.bar_height.clamp(22.0, 64.0) } else { 28.0 };
        self.icons.retain(|_, i| *i != Icon::default());
        self
    }

    /// `None` when there is no file yet, which means this is the first run.
    pub fn load() -> Option<Result<Self, String>> {
        let text = fs::read_to_string(path()).ok()?;
        Some(Self::parse(&text).map_err(|e| e.to_string()))
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(dir())?;
        let text = toml::to_string(self).map_err(io::Error::other)?;
        // Write beside the real file, then swap, so a crash can't leave half of
        // one. The dock and its settings both write, hence the process id.
        let tmp = path().with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, text)?;
        replace(&tmp, &path()).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    pub fn look(&self, accent: [u8; 3]) -> Look {
        let style = match self.icon_style {
            IconStyle::Original => Style::Original,
            IconStyle::Logos => Style::Bare,
            IconStyle::Light => Style::Light,
            IconStyle::Vivid => Style::Vivid,
            IconStyle::Dark => Style::Dark,
            IconStyle::Tinted => Style::Tinted(crate::tiles::hex(&self.tint).unwrap_or(accent)),
        };
        Look { style, scale: self.tile_scale }
    }

    /// The settings with some of them replaced, as the settings window asks.
    /// Pins aren't its business.
    pub fn patched(&self, patch: serde_json::Map<String, serde_json::Value>) -> Result<Self, serde_json::Error> {
        let mut all = serde_json::to_value(self)?;
        if let Some(all) = all.as_object_mut() {
            all.extend(patch.into_iter().filter(|(k, _)| k != "pin" && k != "bar_pin"));
        }
        serde_json::from_value(all).map(Self::tidied)
    }

    /// The picture that should replace an app's own icon. May be `FINDER`.
    pub fn picture(&self, key: &str) -> &str {
        match self.icons.get(key) {
            Some(i) if !i.picture.is_empty() => &i.picture,
            _ if self.finder && key == EXPLORER => FINDER,
            _ => "",
        }
    }

    pub fn choice(&self, key: &str) -> Choice {
        self.icons.get(key).map_or(Choice::Auto, |i| Choice::parse(&i.tile))
    }
}

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Dock")
}

pub fn path() -> PathBuf {
    dir().join("config.toml")
}

/// Where the browser engine behind the settings window keeps its things.
pub fn cache() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Dock")
}

/// Our copies of the shortcuts behind the pins.
pub fn pins() -> PathBuf {
    dir().join("Pins")
}

pub fn report() -> PathBuf {
    dir().join("report.txt")
}

/// Moves a file over another. Windows refuses while something else has that one
/// open, as virus scanners and backups do for a moment, so this asks again.
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut left = 40;
    loop {
        match fs::rename(from, to) {
            // 32: a sharing violation.
            Err(e) if left > 0 && (e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)) => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            done => return done,
        }
    }
}

/// A new version that has been fetched and checked, waiting for a quiet moment.
pub fn update() -> PathBuf {
    cache().join("Update").join("Dock.exe")
}

/// Pictures chosen for icons.
pub fn pictures() -> PathBuf {
    dir().join("Icons")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_round_trip() {
        let mut c = Config { hiding: Hiding::Smart, theme: Theme::Dark, icon_style: IconStyle::Tinted, ..Default::default() };
        c.pins.push(Pin { name: "Edge".into(), target: r"C:\a b\edge.lnk".into(), args: String::new() });
        c.place = Some(Place { name: "Nairobi, Kenya".into(), latitude: -1.28, longitude: 36.82 });
        c.icons.insert(r"c:\a b\x.exe".into(), Icon { tile: "none".into(), ..Default::default() });
        assert_eq!(Config::parse(&toml::to_string(&c).unwrap()).unwrap(), c);
    }

    #[test]
    fn fills_gaps_and_clamps() {
        let c = Config::parse("size = 9000\nzoomed = 1\ntile_scale = 5\n[icon.a]\nname = \"\"").unwrap();
        assert_eq!((c.size, c.zoomed, c.tile_scale), (128.0, 128.0, 75));
        assert!(c.magnify && c.pins.is_empty() && c.icons.is_empty());
        assert!(Config::parse("size = \"big\"").is_err());
    }

    #[test]
    fn understands_1_0() {
        let c = Config::parse("tiles = false\nautohide = true\nsize = 40.0").unwrap();
        assert_eq!((c.icon_style, c.hiding), (IconStyle::Original, Hiding::Always));
        let text = toml::to_string(&c).unwrap();
        assert!(!text.contains("tiles") && !text.contains("autohide"));
        assert_eq!(Config::parse("tiles = true").unwrap().icon_style, IconStyle::Light);
    }

    #[test]
    fn drops_pins_that_were_never_apps() {
        let text = "[[pin]]\nname = 'a'\ntarget = 'C:\\Windows\\System32\\DWM.exe'\n[[pin]]\nname = 'b'\ntarget = 'C:\\b.exe'";
        let pins = Config::parse(text).unwrap().pins;
        assert_eq!(pins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn patches() {
        let mut c = Config::default();
        c.pins.push(Pin { name: "Edge".into(), target: "edge".into(), args: String::new() });
        let patch = |s: &str| c.patched(serde_json::from_str(s).unwrap());
        let n = patch(r#"{"size": 30, "icon_style": "vivid", "pin": [], "nonsense": 1}"#).unwrap();
        assert_eq!((n.size, n.icon_style, n.pins.len()), (30.0, IconStyle::Vivid, 1));
        assert_eq!(patch(r#"{"tile_scale": 900}"#).unwrap().tile_scale, 125);
        assert!(patch(r#"{"theme": "purple"}"#).is_err());
        assert_eq!(patch(r#"{"place": {"name": "x", "latitude": 99, "longitude": 0}}"#).unwrap().place, None);
    }

    #[test]
    fn finder_gives_way_to_an_own_picture() {
        let mut c = Config { finder: true, ..Default::default() };
        assert_eq!((c.picture(EXPLORER), c.picture("other")), (FINDER, ""));
        c.icons.insert(EXPLORER.into(), Icon { picture: "p.png".into(), ..Default::default() });
        assert_eq!(c.picture(EXPLORER), "p.png");
    }

    #[test]
    fn tint_falls_back_to_the_accent() {
        let mut c = Config { icon_style: IconStyle::Tinted, ..Default::default() };
        assert_eq!(c.look([1, 2, 3]).style, Style::Tinted([1, 2, 3]));
        c.tint = "#ff0000".into();
        assert_eq!(c.look([1, 2, 3]).style, Style::Tinted([255, 0, 0]));
    }
}
