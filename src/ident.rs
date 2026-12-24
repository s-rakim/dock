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

/// Which of the files beside a Store app's logo shows it without a square
/// behind it, at its biggest. They are called things like
/// `Logo.targetsize-96_altform-unplated.png`.
pub fn bare_logo<'a>(logo: &str, files: &'a [String]) -> Option<&'a str> {
    let stem = file_name(logo).rsplit_once('.')?.0.to_lowercase();
    let size = |file: &str| {
        let lower = file.to_lowercase();
        let marks = lower.strip_suffix(".png")?.strip_prefix(&stem)?.strip_prefix('.')?;
        let marks: Vec<&str> = marks.split(['_', '.']).collect();
        let plain = marks.contains(&"altform-unplated") && !marks.iter().any(|m| m.starts_with("contrast-"));
        marks.iter().find_map(|m| m.strip_prefix("targetsize-")?.parse::<u32>().ok()).filter(|_| plain)
    };
    files.iter().filter_map(|f| Some((size(f)?, f.as_str()))).max().map(|(_, f)| f)
}

impl Ident {
    pub fn new(aumid: Option<String>, exe: Option<String>) -> Self {
        let clean = |s: Option<String>| s.map(|s| s.to_lowercase()).filter(|s| !s.is_empty());
        let mut id = Ident { aumid: clean(aumid), exe: clean(exe).map(|e| steady(&e)) };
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
        // Neither does a Store app belong to the browser it happens to run in.
        let store = |i: &Ident| i.aumid.as_deref().is_some_and(is_store_id);
        if (store(window) && self.aumid.is_some()) || (store(self) && window.aumid.is_some()) {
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
///
/// `now` is where the window is already shown; it takes something better, not
/// just as good, to move it.
pub fn best_match<'a>(
    items: impl Iterator<Item = (&'a Ident, bool)>,
    window: &Ident,
    now: Option<usize>,
) -> Option<usize> {
    let mut best = (0, None);
    for (i, (id, pinned)) in items.enumerate() {
        let mut s = id.score(window) * 2;
        if s == 2 && !pinned && id.aumid.is_some() && window.aumid.is_some() {
            s = 0;
        }
        if s > 0 && now == Some(i) {
            s += 1;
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

/// A program's path without the parts that change when it updates itself:
/// `…\discord\app-1.0.9\discord.exe` is `…\discord\discord.exe` in every version.
pub fn steady(path: &str) -> String {
    let path = path.to_lowercase();
    // Steam's windows belong to a helper deep inside its folder.
    if let Some((steam, _)) = path.split_once(r"\bin\cef\").filter(|(_, rest)| rest.ends_with("steamwebhelper.exe")) {
        return format!(r"{steam}\steam.exe");
    }
    let mut parts: Vec<String> = path.split('\\').map(str::to_owned).collect();
    let file = parts.pop();
    parts.retain(|p| !is_version(p));
    for p in &mut parts {
        // Store apps: name_1.23.0.0_x64__publisher
        if let Some((name, publisher)) = p.split_once("__").filter(|_| path.contains(r"\windowsapps\")) {
            *p = format!("{}__{publisher}", name.split('_').next().unwrap_or(name));
        }
    }
    parts.extend(file);
    parts.join(r"\")
}

/// `1.2.3`, `app-1.0.9164`, `v22.1`, `131.0.6778.86`
pub fn is_version(folder: &str) -> bool {
    let f = folder.to_lowercase();
    let f = ["app-", "version-", "v"].iter().find_map(|p| f.strip_prefix(p)).unwrap_or(&f).to_owned();
    let mut numbers = f.split('.');
    let digits = |s: Option<&str>| s.is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()));
    digits(numbers.next()) && digits(numbers.next())
}

/// Something the taskbar's own list of pins mentions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mention {
    /// One of `links`, by its place in that list.
    Link(usize),
    /// A Store app's ID.
    App(String),
}

/// Reads the taskbar's pins, in order, from the `Favorites` value. Its layout is
/// undocumented and has grown over time, so this doesn't try to follow it: it
/// looks for the names of the known shortcuts and for anything shaped like a
/// Store app's ID. The idea is Muelle's (see THIRD-PARTY.md).
pub fn mentions(blob: &[u8], links: &[String]) -> Vec<Mention> {
    let mut found: Vec<(usize, Mention)> = vec![];
    let lower: Vec<u8> = blob.iter().map(u8::to_ascii_lowercase).collect();
    let names: Vec<Vec<u8>> =
        links.iter().map(|n| n.to_ascii_lowercase().encode_utf16().flat_map(u16::to_le_bytes).collect()).collect();
    for (i, name) in names.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
        // "Edge.lnk" is not what "Microsoft Edge.lnk" is about.
        let longer = |at: usize| {
            names.iter().filter(|o| o.len() > name.len() && o.ends_with(name)).any(|o| {
                at.checked_sub(o.len() - name.len()).is_some_and(|from| lower[from..].starts_with(o))
            })
        };
        let at = (0..(lower.len() + 1).saturating_sub(name.len())).find(|&a| lower[a..].starts_with(name) && !longer(a));
        if let Some(at) = at {
            found.push((at, Mention::Link(i)));
        }
    }
    // Text may start on an odd byte.
    for start in 0..2 {
        let mut word = String::new();
        let mut begin = 0;
        let units = blob.get(start..).unwrap_or_default().chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]]));
        for (n, unit) in units.chain([0]).enumerate() {
            match u8::try_from(unit).ok().map(char::from).filter(|c| c.is_ascii_alphanumeric() || "._-!".contains(*c)) {
                Some(c) => {
                    if word.is_empty() {
                        begin = start + n * 2;
                    }
                    word.push(c);
                }
                None => {
                    if is_store_id(&word) {
                        found.push((begin, Mention::App(std::mem::take(&mut word))));
                    }
                    word.clear();
                }
            }
        }
    }
    found.sort_by_key(|f| f.0);
    let mut out: Vec<Mention> = vec![];
    for (_, m) in found {
        if !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// `Name_publisher!App`, where the publisher is 13 letters and digits.
pub fn is_store_id(id: &str) -> bool {
    let Some((family, app)) = id.split_once('!') else { return false };
    let Some((name, publisher)) = family.rsplit_once('_') else { return false };
    !name.is_empty()
        && !app.is_empty()
        && publisher.len() == 13
        && publisher.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// The program and the arguments in a command line, which may name a program
/// with spaces in its path and no quotes. `is_file` settles where it ends.
pub fn split_command(cmd: &str, is_file: impl Fn(&str) -> bool) -> Option<(String, String)> {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        let (exe, args) = rest.split_once('"').unwrap_or((rest, ""));
        return is_file(exe).then(|| (exe.into(), args.trim().into()));
    }
    let ends = cmd.match_indices(' ').map(|(i, _)| i).chain([cmd.len()]);
    ends.map(|i| cmd.split_at(i)).find_map(|(exe, args)| {
        let with = format!("{exe}.exe");
        let exe = if is_file(exe) { exe } else if is_file(&with) { &with } else { return None };
        Some((exe.to_owned(), args.trim().to_owned()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(aumid: &str, exe: &str) -> Ident {
        Ident::new(Some(aumid.into()), Some(exe.into()))
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn taskbar_list() {
        let links = ["Edge.lnk", "Microsoft Edge.lnk", "Gone.lnk"].map(String::from);
        let mut blob = vec![7, 1, 2, 3]; // nothing anyone has seen before
        blob.extend(utf16("Microsoft.WindowsStore_8wekyb3d8bbwe!App\0"));
        blob.push(9); // from here on, text starts on odd bytes
        blob.extend(utf16("Rmicrosoft edge.lnk\0")); // whatever happens to come before it
        blob.extend(utf16("not_an_id!x\0SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        blob.extend(utf16("\0Microsoft.WindowsStore_8wekyb3d8bbwe!App\0Edge.lnk"));
        let app = |s: &str| Mention::App(s.into());
        assert_eq!(
            mentions(&blob, &links),
            [
                app("Microsoft.WindowsStore_8wekyb3d8bbwe!App"),
                Mention::Link(1),
                app("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
                Mention::Link(0),
            ]
        );
        assert!(mentions(&[], &links).is_empty() && mentions(&[1], &links).is_empty());
    }

    #[test]
    fn updates_dont_change_who_an_app_is() {
        assert_eq!(steady(r"C:\U\Discord\app-1.0.9164\Discord.exe"), r"c:\u\discord\discord.exe");
        assert_eq!(steady(r"C:\Program Files\WindowsApps\Sp.Music_1.2.3.0_x64__zpd\Spotify.exe"), r"c:\program files\windowsapps\sp.music__zpd\spotify.exe");
        assert_eq!(steady(r"C:\Steam\bin\cef\cef.win7x64\steamwebhelper.exe"), r"c:\steam\steam.exe");
        assert_eq!(steady(r"C:\Program Files\Vim\vim91\gvim.exe"), r"c:\program files\vim\vim91\gvim.exe");
        for v in ["1.2", "app-1.0.9", "v22.1.0", "131.0.6778.86"] {
            assert!(is_version(v), "{v}");
        }
        for v in ["python312", "7-zip", "app", "vim91", "office16", "net8.0", "2024"] {
            assert!(!is_version(v), "{v}");
        }
    }

    #[test]
    fn command_lines() {
        let files = [r"C:\My Tools\a b.exe", r"C:\x.exe"];
        let split = |c: &str| split_command(c, |f| files.contains(&f));
        let pair = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(split(r#""C:\My Tools\a b.exe" --y "z""#), pair(files[0], r#"--y "z""#));
        assert_eq!(split(r"C:\My Tools\a b.exe --y"), pair(files[0], "--y"));
        assert_eq!(split(r"C:\x"), pair(files[1], ""));
        assert_eq!(split(r"C:\gone.exe --y"), None);
        assert_eq!(split(""), None);
    }

    #[test]
    fn windows_stay_where_they_are() {
        let (a, b) = (id("", r"C:\x.exe"), id("", r"C:\x.exe"));
        let window = id("Late", r"C:\x.exe");
        let find = |pins: &[Ident], now| best_match(pins.iter().map(|p| (p, true)), &window, now);
        assert_eq!(find(&[a.clone(), b.clone()], None), Some(0));
        assert_eq!(find(&[a.clone(), b], Some(1)), Some(1));
        assert_eq!(find(&[a, id("Late", "")], Some(0)), Some(1), "unless there is a better place");
    }

    #[test]
    fn web_apps_from_the_store_arent_the_browser() {
        let edge = id("MSEdge", r"C:\Edge\msedge.exe");
        assert_eq!(edge.score(&id("www.youtube.com-54E21B02_pd8mbgmqs65xy!App", r"C:\Edge\msedge.exe")), 0);
        assert_eq!(edge.score(&id("MSEdge.UserData.Profile1", r"C:\Edge\msedge.exe")), 1);
    }

    #[test]
    fn prefers_app_id_over_exe() {
        let chrome = id("Chrome", r"C:\Chrome\chrome.exe");
        let docs = id("Chrome._crx_docs", r"C:\Chrome\chrome_proxy.exe");
        let pins = [chrome, docs];
        let find = |pinned, w: &Ident| best_match(pins.iter().map(|p| (p, pinned)), w, None);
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
    fn finds_the_logo_without_a_square() {
        let files = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        let whatsapp = files(&[
            "AppList.png",
            "AppList.scale-400.png",
            "AppList.targetsize-256.png",
            "AppList.targetsize-60_altform-unplated.png",
            "AppList.targetsize-96_altform-unplated.png",
            "AppList.targetsize-96_altform-lightunplated.png",
            "AppList.targetsize-256_altform-unplated_contrast-black.png",
            "AppListWide.targetsize-256_altform-unplated.png",
        ]);
        assert_eq!(bare_logo(r"Assets\AppList.png", &whatsapp), Some("AppList.targetsize-96_altform-unplated.png"));
        assert_eq!(bare_logo(r"Assets\AppList.png", &files(&["AppList.png", "AppList.scale-200.png"])), None);
        let one = files(&["SQUARE44x44Logo.targetsize-48_altform-unplated.PNG"]);
        assert_eq!(bare_logo(r"assets\Square44x44Logo.png", &one), Some(one[0].as_str()));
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
