//! Deciding which dock icon a window belongs to.
//!
//! Windows identifies an app by its AppUserModelID when it has one and by its
//! executable otherwise. Shortcuts carry the same two pieces of information.

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Ident {
    pub aumid: Option<String>,
    pub exe: Option<String>,
}

/// Processes that host other people's windows; the exe says nothing about the app.
const HOSTS: &[&str] = &["applicationframehost.exe"];

/// Runtimes where the window's own icon beats the icon in the exe.
const RUNTIMES: &[&str] =
    &["java.exe", "javaw.exe", "python.exe", "pythonw.exe", "mmc.exe", "wscript.exe", "mshta.exe"];

pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

impl Ident {
    pub fn new(aumid: Option<String>, exe: Option<String>) -> Self {
        let clean = |s: Option<String>| s.map(|s| s.to_lowercase()).filter(|s| !s.is_empty());
        let mut id = Ident { aumid: clean(aumid), exe: clean(exe) };
        // Explorer sets its ID on the process, where nobody else can read it.
        if id.aumid.is_none() && id.exe.as_deref().is_some_and(|e| file_name(e) == "explorer.exe") {
            id.aumid = Some("microsoft.windows.explorer".into());
        }
        if id.exe.as_deref().is_some_and(|e| HOSTS.contains(&file_name(e))) {
            id.exe = None;
        }
        id
    }

    /// What settings for this app are filed under.
    pub fn key(&self) -> Option<&str> {
        self.aumid.as_deref().or(self.exe.as_deref())
    }

    pub fn is_runtime(&self) -> bool {
        self.exe.as_deref().is_some_and(|e| RUNTIMES.contains(&file_name(e)))
    }

    /// Installed web apps run inside the browser's exe but are their own app.
    fn is_web_app(&self) -> bool {
        self.aumid.as_deref().is_some_and(|a| a.contains("_crx_"))
    }

    /// 2 for a certain match, 1 for a likely one, 0 for none.
    pub fn score(&self, window: &Ident) -> u8 {
        if self.aumid.is_some() && self.aumid == window.aumid {
            return 2;
        }
        if self.is_web_app() || window.is_web_app() {
            return 0;
        }
        match (&self.exe, &window.exe) {
            (Some(a), Some(b)) if a == b => 1,
            _ => 0,
        }
    }
}

/// `items` pairs each identity with whether it is a pin. Pins may claim a window
/// by exe alone, because some programs never reveal their ID. Two running apps
/// with different IDs, though, are different apps even from the same exe.
pub fn best_match<'a>(items: impl Iterator<Item = (&'a Ident, bool)>, window: &Ident) -> Option<usize> {
    let mut best = (0, None);
    for (i, (id, pinned)) in items.enumerate() {
        let mut s = id.score(window);
        if s == 1 && !pinned && id.aumid.is_some() && window.aumid.is_some() {
            s = 0;
        }
        if s > best.0 {
            best = (s, Some(i));
        }
    }
    best.1
}

/// The exe a Squirrel-style shortcut really starts: `Update.exe --processStart App.exe`.
pub fn squirrel_target(args: &str) -> Option<&str> {
    let rest = args.split_once("--processStart")?.1.trim_start_matches(['=', ' ']);
    let name = if let Some(q) = rest.strip_prefix('"') { q.split('"').next()? } else { rest.split(' ').next()? };
    (!name.is_empty()).then_some(name)
}

/// True for a window that covers a whole monitor on purpose: a game, a video, a
/// slideshow. A maximised window also covers it when nothing reserves space, but
/// keeps its caption or sizing frame.
pub fn is_fullscreen(window: [i32; 4], monitor: [i32; 4], caption: bool, frame: bool, zoomed: bool) -> bool {
    let covers = window[0] <= monitor[0]
        && window[1] <= monitor[1]
        && window[2] >= monitor[2]
        && window[3] >= monitor[3];
    covers && !caption && !(zoomed && frame)
}

/// Splits the taskbar's `Favorites` registry value into shell item ID lists.
/// Each list is walked end to end first: the shell trusts the lengths inside.
pub fn split_favorites(mut data: &[u8]) -> Vec<Vec<u8>> {
    let mut lists = vec![];
    while let [0, a, b, c, d, rest @ ..] = data {
        let len = u32::from_le_bytes([*a, *b, *c, *d]) as usize;
        if len > rest.len() {
            break;
        }
        let (list, tail) = rest.split_at(len);
        if is_id_list(list) {
            lists.push(list.to_vec());
        }
        data = tail;
    }
    lists
}

fn is_id_list(mut list: &[u8]) -> bool {
    while let [a, b, ..] = list {
        match u16::from_le_bytes([*a, *b]) as usize {
            0 => return true,
            n if n < 2 || n > list.len() => return false,
            n => list = &list[n..],
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites() {
        let good = [4, 0, 9, 9, 3, 0, 7, 0, 0];
        let mut blob = vec![0, 9, 0, 0, 0];
        blob.extend(good);
        blob.extend([0, 4, 0, 0, 0, 200, 0, 1, 1]); // claims more than it holds
        blob.extend([0, 9, 0, 0, 0]);
        blob.extend(good);
        blob.push(0xFF);
        assert_eq!(split_favorites(&blob), vec![good.to_vec(), good.to_vec()]);
        assert!(split_favorites(&[0xFF]).is_empty());
        assert!(split_favorites(&[0, 255, 0, 0, 0, 1]).is_empty());
        assert!(split_favorites(&[]).is_empty());
    }

    fn id(aumid: &str, exe: &str) -> Ident {
        Ident::new(Some(aumid.into()), Some(exe.into()))
    }

    #[test]
    fn prefers_app_id_over_exe() {
        let chrome = id("Chrome", r"C:\Chrome\chrome.exe");
        let docs = id("Chrome._crx_docs", r"C:\Chrome\chrome_proxy.exe");
        let pins = [chrome, docs];
        let find = |pinned, w: &Ident| best_match(pins.iter().map(|p| (p, pinned)), w);
        assert_eq!(find(true, &id("Chrome._crx_docs", r"C:\Chrome\chrome.exe")), Some(1));
        assert_eq!(find(true, &id("Chrome.Profile2", r"c:\chrome\CHROME.exe")), Some(0));
        assert_eq!(find(false, &id("Chrome.Profile2", r"C:\Chrome\chrome.exe")), None);
        assert_eq!(find(true, &id("Chrome._crx_mail", r"C:\Chrome\chrome.exe")), None);
    }

    #[test]
    fn explorer_and_store_apps() {
        let pin = id("Microsoft.Windows.Explorer", "");
        assert_eq!(pin.score(&id("", r"C:\Windows\explorer.exe")), 2);
        let calc = id("Calc!App", r"C:\Windows\System32\ApplicationFrameHost.exe");
        let mail = id("Mail!App", r"C:\Windows\System32\ApplicationFrameHost.exe");
        assert_eq!(calc.score(&mail), 0);
        assert_eq!(Ident::default().score(&Ident::default()), 0);
    }

    #[test]
    fn squirrel() {
        assert_eq!(squirrel_target("--processStart Discord.exe"), Some("Discord.exe"));
        assert_eq!(squirrel_target("--processStart \"My App.exe\" --x"), Some("My App.exe"));
        assert_eq!(squirrel_target("--profile a"), None);
    }

    #[test]
    fn fullscreen() {
        let m = [0, 0, 1920, 1080];
        assert!(is_fullscreen(m, m, false, false, false));
        assert!(!is_fullscreen([-8, -8, 1928, 1088], m, true, true, true));
        assert!(!is_fullscreen([-8, -8, 1928, 1088], m, false, true, true));
        assert!(!is_fullscreen([0, 0, 1920, 1000], m, false, false, false));
    }
}
