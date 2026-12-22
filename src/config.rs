use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Icon size at rest, in pixels at 100% scaling.
    pub size: f32,
    pub magnify: bool,
    /// Icon size under the cursor.
    pub zoomed: f32,
    pub autohide: bool,
    /// Clicking the app you are already in minimises it, as the taskbar does.
    pub click_minimizes: bool,
    /// Put every icon on the same rounded tile.
    pub tiles: bool,
    pub theme: Theme,
    pub launchpad: bool,
    pub control_center: bool,
    pub calendar: bool,
    #[serde(rename = "pin")]
    pub pins: Vec<Pin>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub name: String,
    /// A shortcut, a program, a folder or `shell:AppsFolder\<app id>`.
    pub target: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            size: 52.0,
            magnify: true,
            zoomed: 88.0,
            autohide: false,
            click_minimizes: true,
            tiles: true,
            theme: Theme::Auto,
            launchpad: true,
            control_center: true,
            calendar: true,
            pins: vec![],
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let mut c: Config = toml::from_str(text)?;
        c.size = c.size.clamp(24.0, 128.0);
        c.zoomed = c.zoomed.clamp(c.size, 256.0);
        Ok(c)
    }

    /// `None` when there is no file yet, which means this is the first run.
    pub fn load() -> Option<Result<Self, String>> {
        let text = fs::read_to_string(path()).ok()?;
        Some(Self::parse(&text).map_err(|e| e.to_string()))
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(dir())?;
        let text = toml::to_string(self).map_err(io::Error::other)?;
        // Write beside the real file, then swap, so a crash can't leave half of one.
        let tmp = path().with_extension("tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, path())
    }
}

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Dock")
}

pub fn path() -> PathBuf {
    dir().join("config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_round_trip() {
        let mut c = Config { autohide: true, theme: Theme::Dark, ..Default::default() };
        c.pins.push(Pin { name: "Edge".into(), target: r"C:\a b\edge.lnk".into(), args: String::new() });
        assert_eq!(Config::parse(&toml::to_string(&c).unwrap()).unwrap(), c);
    }

    #[test]
    fn fills_gaps_and_clamps() {
        let c = Config::parse("size = 9000\nzoomed = 1").unwrap();
        assert_eq!((c.size, c.zoomed), (128.0, 128.0));
        assert!(c.magnify && c.pins.is_empty());
        assert!(Config::parse("size = \"big\"").is_err());
    }
}
