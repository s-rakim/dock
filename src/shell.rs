//! Starting things, pressing Windows' own shortcuts, icons and the Recycle Bin.

use crate::{
    config::{self, Pin},
    ident::{self, Ident},
    pixels::Image,
    wins::{self, text, wide, Win},
};
use std::{ffi::c_void, fs, mem::size_of, path::Path, thread};
use windows::{
    core::{w, Interface, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Globalization::GetUserDefaultGeoName,
        Graphics::{Gdi::*, Imaging::*},
        Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_FileDescription},
        System::{Com::*, Registry::*},
        UI::{
            Input::KeyboardAndMouse::*,
            Shell::{Common::ITEMIDLIST, PropertiesSystem::IPropertyStore, *},
            WindowsAndMessaging::*,
        },
    },
};

pub const APPS: &str = r"shell:AppsFolder\";
pub const BIN: &str = "shell:RecycleBinFolder";

/// Runs `f` on a thread that is ready for shell calls, which can take a while.
pub fn background(f: impl FnOnce() + Send + 'static) {
    thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        f();
        CoUninitialize();
    });
}

pub fn open(target: &str, args: &str) {
    let (target, args) = (target.to_owned(), args.to_owned());
    background(move || unsafe {
        let folder = Path::new(&target).parent().filter(|p| p.is_dir()).map(|p| HSTRING::from(p.as_os_str()));
        let (file, params) = (wide(&target), wide(&args));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            lpDirectory: folder.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _ = ShellExecuteExW(&mut info);
    });
}

pub fn show_in_explorer(path: &str) {
    open("explorer.exe", &format!("/select,\"{path}\""));
}

/// Presses a shortcut, e.g. Win+A.
pub fn press(keys: &[VIRTUAL_KEY]) {
    let event = |vk: VIRTUAL_KEY, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if vk == VK_LWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } },
        }
    };
    let mut seq: Vec<INPUT> = keys.iter().map(|&k| event(k, false)).collect();
    seq.extend(keys.iter().rev().map(|&k| event(k, true)));
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
}

fn item(path: &str) -> Option<IShellItem2> {
    unsafe { SHCreateItemFromParsingName(&wide(path), None).ok() }
}

/// A name fit for a label.
pub fn display_name(path: &str) -> Option<String> {
    let it = item(path)?;
    unsafe {
        let take = |p: windows::core::PWSTR| {
            let s = p.to_string().unwrap_or_default().trim().to_owned();
            CoTaskMemFree(Some(p.0 as _));
            (!s.is_empty()).then_some(s)
        };
        if path.to_lowercase().ends_with(".exe") {
            if let Some(s) = it.GetString(&PKEY_FileDescription).ok().and_then(take) {
                return Some(s);
            }
        }
        let name = it.GetDisplayName(SIGDN_NORMALDISPLAY).ok().and_then(take)?;
        let cut = [".lnk", ".exe", ".url"].iter().find_map(|e| name.to_lowercase().ends_with(e).then_some(e.len()));
        Some(name[..name.len() - cut.unwrap_or(0)].to_owned())
    }
}

pub fn exists(path: &str) -> bool {
    item(path).is_some()
}

pub fn icon(path: &str) -> Option<Image> {
    unsafe {
        let factory: IShellItemImageFactory = item(path)?.cast().ok()?;
        let bmp = factory.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let img = read_bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        img
    }
}

/// The picture for an icon: a file, or the one that comes with the dock.
pub fn picture(path: &str) -> Option<Image> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let file = if path == config::FINDER {
            let stream = wic.CreateStream().ok()?;
            stream.InitializeFromMemory(include_bytes!("../assets/finder.png")).ok()?;
            wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?
        } else {
            wic.CreateDecoderFromFilename(&wide(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?
        };
        decode(&wic, &file)
    }
}

/// Any picture Windows can decode, scaled down to a size worth keeping around.
fn decode(wic: &IWICImagingFactory, file: &IWICBitmapDecoder) -> Option<Image> {
    unsafe {
        let frame = file.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        let k = (512.0 / w.max(h).max(1) as f32).min(1.0);
        let (w, h) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
        let convert = wic.CreateFormatConverter().ok()?;
        convert
            .Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)
            .ok()?;
        let scaled = wic.CreateBitmapScaler().ok()?;
        scaled.Initialize(&convert, w, h, WICBitmapInterpolationModeFant).ok()?;
        let mut data = vec![0; (w * h * 4) as usize];
        scaled.CopyPixels(std::ptr::null(), w * 4, &mut data).ok()?;
        Some(Image { width: w, height: h, data })
    }
}

/// The icon a window shows in its own title bar.
pub fn window_icon(h: isize) -> Option<Image> {
    unsafe {
        let h = crate::wins::hwnd(h);
        let mut r = 0usize;
        for kind in [ICON_BIG, ICON_SMALL2] {
            SendMessageTimeoutW(h, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut r));
            if r != 0 {
                break;
            }
        }
        if r == 0 {
            r = GetClassLongPtrW(h, GCLP_HICON);
        }
        (r != 0).then(|| from_hicon(HICON(r as *mut c_void))).flatten()
    }
}

pub fn generic_icon() -> Option<Image> {
    unsafe {
        let mut info = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        SHGetStockIconInfo(SIID_APPLICATION, SHGSI_ICON | SHGSI_LARGEICON, &mut info).ok()?;
        let img = from_hicon(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        img
    }
}

unsafe fn from_hicon(icon: HICON) -> Option<Image> {
    let mut info = ICONINFO::default();
    GetIconInfo(icon, &mut info).ok()?;
    let mut img = read_bitmap(info.hbmColor);
    let _ = DeleteObject(info.hbmColor.into());
    let _ = DeleteObject(info.hbmMask.into());
    if let Some(i) = &mut img {
        for p in i.data.chunks_exact_mut(4) {
            for c in 0..3 {
                p[c] = (p[c] as u16 * p[3] as u16 / 255) as u8;
            }
        }
    }
    img
}

unsafe fn read_bitmap(bmp: HBITMAP) -> Option<Image> {
    let mut b = BITMAP::default();
    if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as _)) == 0 {
        return None;
    }
    let (w, h) = (b.bmWidth, b.bmHeight.abs());
    let mut data = vec![0u8; (w * h * 4) as usize];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = GetDC(None);
    let rows = GetDIBits(dc, bmp, 0, h as u32, Some(data.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    if rows == 0 {
        return None;
    }
    if data.chunks_exact(4).all(|p| p[3] == 0) {
        data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    Some(Image { width: w as u32, height: h as u32, data })
}

/// One row of what is on screen right now.
pub fn screen_row(x: i32, y: i32, width: i32) -> Option<Image> {
    unsafe {
        let screen = GetDC(None);
        let (dc, bmp) = (CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, width, 1));
        let old = SelectObject(dc, bmp.into());
        let copied = BitBlt(dc, 0, 0, width, 1, Some(screen), x, y, SRCCOPY);
        SelectObject(dc, old);
        let row = copied.is_ok().then(|| read_bitmap(bmp)).flatten();
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        row
    }
}

/// The few countries that measure warmth their own way.
pub fn uses_fahrenheit() -> bool {
    let mut buf = [0u16; 16];
    unsafe { GetUserDefaultGeoName(&mut buf) };
    ["US", "BS", "BZ", "KY", "LR", "PW", "FM", "MH"].contains(&from_wide(&buf).as_str())
}

pub fn bin_is_empty() -> bool {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(None, &mut info).is_err() || info.i64NumItems == 0 }
}

/// Has the shell send `msg` whenever something enters or leaves the bin. Asking
/// it over and over instead would keep every hard drive in the machine awake.
pub fn watch_bin(host: HWND, msg: u32) {
    unsafe {
        let Ok(list) = SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None) else { return };
        let entry = SHChangeNotifyEntry { pidl: list, fRecursive: true.into() };
        let how = SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_RecursiveInterrupt;
        SHChangeNotifyRegister(host, how, SHCNE_ALLEVENTS.0 as i32, msg, 1, &entry);
        CoTaskMemFree(Some(list as _));
    }
}

pub fn empty_bin() {
    background(|| unsafe {
        let _ = SHEmptyRecycleBinW(None, None, 0);
    });
}

pub fn recycle(paths: Vec<String>) {
    background(move || unsafe {
        let from: Vec<u16> = paths.iter().flat_map(|p| p.encode_utf16().chain([0])).chain([0]).collect();
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from.as_ptr()),
            fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0) as u16,
            ..Default::default()
        };
        SHFileOperationW(&mut op);
    });
}

// ---- Pins ----------------------------------------------------------------

/// What windows started from this pin will look like.
pub fn identify(pin: &Pin) -> Ident {
    if let Some(app) = pin.target.strip_prefix(APPS) {
        return Ident::new(Some(app.into()), None);
    }
    if !pin.target.to_lowercase().ends_with(".lnk") {
        return Ident::new(None, Some(pin.target.clone()));
    }
    unsafe {
        let read = || -> windows::core::Result<Ident> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.cast::<IPersistFile>()?.Load(&wide(&pin.target), STGM_READ)?;
            let mut buf = [0u16; 1024];
            let _ = link.GetPath(&mut buf, std::ptr::null_mut(), 0);
            let mut exe = from_wide(&buf);
            let mut args = [0u16; 1024];
            let _ = link.GetArguments(&mut args);
            if let Some(name) = ident::squirrel_target(&from_wide(&args)) {
                exe = newest_squirrel(&exe, name).unwrap_or(exe);
            }
            let id = link.cast::<IPropertyStore>()?.GetValue(&PKEY_AppUserModel_ID).ok().as_ref().and_then(text);
            Ok(Ident::new(id, Some(exe)))
        };
        read().unwrap_or_default()
    }
}

/// `…\Discord\Update.exe` + `Discord.exe` → `…\Discord\app-1.0.9\Discord.exe`
fn newest_squirrel(updater: &str, name: &str) -> Option<String> {
    let mut found: Vec<_> = fs::read_dir(Path::new(updater).parent()?)
        .ok()?
        .flatten()
        .map(|e| e.path().join(name))
        .filter(|p| p.is_file())
        .collect();
    found.sort_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    Some(found.pop()?.to_string_lossy().into_owned())
}

pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// What to call a running app, how to start it again, and its icon.
pub fn describe(win: &Win) -> (Option<Pin>, Option<Image>) {
    let app = win.aumid.as_ref().map(|a| format!("{APPS}{a}")).filter(|p| exists(p));
    let launch = match wins::relaunch(win.hwnd) {
        Some((cmd, name)) if app.is_none() => {
            let (target, args) = split_command(&cmd);
            Some(Pin { name: name.unwrap_or_else(|| win.title.clone()), target, args })
        }
        _ => app.or(win.exe.clone()).map(|target| Pin {
            name: display_name(&target).unwrap_or_else(|| win.title.clone()),
            target,
            args: String::new(),
        }),
    };
    let own = win.ident.is_runtime() || launch.as_ref().is_some_and(|l| !l.args.is_empty());
    let from_target = || launch.as_ref().and_then(|l| icon(&l.target));
    let from_window = || window_icon(win.hwnd);
    let image = if own { from_window().or_else(from_target) } else { from_target().or_else(from_window) };
    (launch, image.or_else(generic_icon))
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

/// Everything pinned to the taskbar, left to right.
pub fn taskbar_pins() -> Vec<Pin> {
    let mut pins: Vec<Pin> = favorites().iter().filter_map(|blob| pin_from_id_list(blob)).collect();
    // Anything the registry didn't yield still has its shortcut on disk.
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let folder = Path::new(&appdata).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
        for e in fs::read_dir(folder).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                if let Some(pin) = adopt(&p.to_string_lossy()) {
                    if !pins.iter().any(|q| q.target == pin.target) {
                        pins.push(pin);
                    }
                }
            }
        }
    }
    pins
}

/// Explorer deletes its shortcut when an app is unpinned, so keep our own copy.
pub fn adopt(path: &str) -> Option<Pin> {
    let name = display_name(path)?;
    if !path.to_lowercase().ends_with(".lnk") {
        return Some(Pin { name, target: path.into(), args: String::new() });
    }
    let folder = config::dir().join("Pins");
    let copy = folder.join(Path::new(path).file_name()?);
    if Path::new(path) != copy {
        fs::create_dir_all(&folder).ok()?;
        fs::copy(path, &copy).ok()?;
    }
    Some(Pin { name, target: copy.to_string_lossy().into_owned(), args: String::new() })
}

/// The taskbar's order lives in one registry value: for each pin a zero byte, a
/// length and a shell item ID list, and 0xFF at the end.
fn favorites() -> Vec<Vec<u8>> {
    let mut size = 0u32;
    let mut data = vec![];
    unsafe {
        let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
        let get = |ptr: Option<*mut c_void>, size: &mut u32| {
            RegGetValueW(HKEY_CURRENT_USER, key, w!("Favorites"), RRF_RT_REG_BINARY, None, ptr, Some(size))
        };
        if get(None, &mut size).is_err() {
            return vec![];
        }
        data.resize(size as usize, 0u8);
        if get(Some(data.as_mut_ptr() as _), &mut size).is_err() {
            return vec![];
        }
        data.truncate(size as usize);
    }
    ident::split_favorites(&data)
}

fn pin_from_id_list(list: &[u8]) -> Option<Pin> {
    unsafe {
        let it: IShellItem2 = SHCreateItemFromIDList(list.as_ptr() as *const ITEMIDLIST).ok()?;
        let take = |p: windows::core::PWSTR| {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            s
        };
        let path = it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).map(take).ok()?;
        if path.to_lowercase().ends_with(".lnk") {
            return adopt(&path);
        }
        let id = it.GetString(&PKEY_AppUserModel_ID).map(take).ok()?;
        let target = format!("{APPS}{id}");
        Some(Pin { name: display_name(&target)?, target, args: String::new() })
    }
}

/// For a taskbar with nothing on it.
pub fn starter_pins() -> Vec<Pin> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    [
        format!(r"{}\explorer.exe", env("WINDIR")),
        format!(r"{}\Microsoft\Edge\Application\msedge.exe", env("ProgramFiles(x86)")),
        format!("{APPS}Microsoft.WindowsStore_8wekyb3d8bbwe!App"),
        format!("{APPS}windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"),
    ]
    .into_iter()
    .filter_map(|target| {
        let name = if target.ends_with("explorer.exe") { "File Explorer".into() } else { display_name(&target)? };
        Some(Pin { name, target, args: String::new() })
    })
    .collect()
}
