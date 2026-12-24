//! Liquid glass: whatever is behind a pane, live and sharp enough to recognise,
//! and bent where the glass curves away at its edges.
//!
//! What Windows offers for see-through surfaces is blurred beyond recognition,
//! so there would be nothing to bend. Instead this shows live pictures of the
//! windows behind, as the taskbar's previews and Alt+Tab do. They come from two
//! undocumented corners of Windows, so a process of its own tries them first
//! (see `works`), and without them the dock is frosted.
//!
//! The bending is done with nested layers. Each is a little smaller than the one
//! around it and shows its picture a little less enlarged, which moves what is
//! seen at the edge the way a thick, rounded rim does.

use crate::{
    config::{self, Background},
    note,
    render::{Bar, Palette, Renderer},
    wins,
};
use std::{cell::{Cell, RefCell}, collections::HashMap, ffi::c_void, mem::transmute, process::Command, ptr::null_mut, time::{Duration, Instant}};
use windows::{
    core::{w, IUnknown, Interface, Result, BOOL, GUID, HRESULT, HSTRING, PCSTR, PCWSTR},
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::*,
    UI::Composition::*,
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::*, DirectComposition::*, Dwm::*, Dxgi::IDXGIDevice},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            WinRT::{Graphics::Direct2D::*, RoGetActivationFactory},
        },
        UI::WindowsAndMessaging::*,
    },
};
use windows_core::implement;
use windows_numerics::{Vector2, Vector3};

const LAYERS: usize = 12;

/// A Direct2D effect with one source, as the compositor wants it described.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    id: GUID,
    values: Vec<Value>,
    source: IGraphicsEffectSource,
}

enum Value {
    Float(f32),
    Choice(u32),
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.values.len() as u32)
    }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> {
        match self.values.get(i as usize) {
            Some(Value::Float(f)) => PropertyValue::CreateSingle(*f)?.cast(),
            Some(Value::Choice(n)) => PropertyValue::CreateUInt32(*n)?.cast(),
            None => Err(E_BOUNDS.into()),
        }
    }
    fn GetSource(&self, _: u32) -> Result<IGraphicsEffectSource> {
        Ok(self.source.clone())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

/// A compositor that also takes visuals from elsewhere in Windows. Unlike the
/// usual kind it shows nothing until told to `Commit`.
pub fn compositor(gpu: &IDXGIDevice) -> Result<(Compositor, IDCompositionDesktopDevice)> {
    // IInteropCompositorFactoryPartner. Six functions come with any such thing.
    const PARTNER: GUID = GUID::from_u128(0x22118adf_23f1_4801_bcfa_66cbf48cc51b);
    type Create =
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    unsafe {
        let factory: IUnknown = RoGetActivationFactory(&HSTRING::from("Windows.UI.Composition.Compositor"))?;
        let mut partner = null_mut();
        factory.query(&PARTNER, &mut partner).ok()?;
        let partner = IUnknown::from_raw(partner);
        let create: Create = transmute(*(*(partner.as_raw() as *const *const usize)).add(6));
        let mut made = null_mut();
        create(partner.as_raw(), gpu.as_raw(), null_mut(), &Compositor::IID, &mut made).ok()?;
        let compositor = Compositor::from_raw(made);
        let device = compositor.cast()?;
        Ok((compositor, device))
    }
}

/// DwmpCreateSharedThumbnailVisual: destination, source, flags, properties,
/// device, and out come a visual and the handle to unregister it with.
type Mirror = unsafe extern "system" fn(
    HWND,
    HWND,
    u32,
    *const DWM_THUMBNAIL_PROPERTIES,
    *mut c_void,
    *mut *mut c_void,
    *mut isize,
) -> HRESULT;

/// A live picture of a window.
struct Picture {
    visual: Visual,
    id: isize,
    rect: RECT,
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.id);
        }
    }
}

fn whole(r: &RECT) -> DWM_THUMBNAIL_PROPERTIES {
    const FOR_VISUALS: u32 = 0x0400_0000;
    let all = RECT { left: 0, top: 0, right: r.right - r.left, bottom: r.bottom - r.top };
    let flags = DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY;
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: flags | FOR_VISUALS,
        rcDestination: all,
        rcSource: all,
        opacity: 255,
        fVisible: true.into(),
        fSourceClientAreaOnly: false.into(),
    }
}

fn meet(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// What is behind the dock, softened a little.
pub struct Backdrop {
    compositor: Compositor,
    device: IDCompositionDesktopDevice,
    host: HWND,
    mirror: Mirror,
    /// The pictures, stacked as the windows are.
    stack: ContainerVisual,
    sharp: CompositionVisualSurface,
    softener: SpriteVisual,
    soft: CompositionVisualSurface,
    area: RECT,
    softness: (f32, f32),
    pictures: HashMap<isize, Picture>,
    order: Vec<isize>,
}

impl Backdrop {
    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }

    /// `host`: a window of ours that is on screen whenever the glass is.
    pub fn new(compositor: &Compositor, device: &IDCompositionDesktopDevice, host: HWND) -> Result<Self> {
        let c = compositor;
        let mirror = unsafe { GetProcAddress(GetModuleHandleW(w!("dwmapi.dll"))?, PCSTR(147 as *const u8)) };
        let Some(mirror) = mirror else { return Err(E_NOTIMPL.into()) };
        let (stack, softener) = (c.CreateContainerVisual()?, c.CreateSpriteVisual()?);
        let (sharp, soft) = (c.CreateVisualSurface()?, c.CreateVisualSurface()?);
        sharp.SetSourceVisual(&stack)?;
        soft.SetSourceVisual(&softener)?;
        Ok(Backdrop {
            compositor: c.clone(),
            device: device.clone(),
            host,
            mirror: unsafe { transmute::<unsafe extern "system" fn() -> isize, Mirror>(mirror) },
            stack,
            sharp,
            softener,
            soft,
            area: RECT::default(),
            softness: (0.0, 0.0),
            pictures: HashMap::new(),
            order: vec![],
        })
    }

    fn from(&self, surface: &CompositionVisualSurface) -> Result<CompositionSurfaceBrush> {
        let b = self.compositor.CreateSurfaceBrushWithSurface(surface)?;
        b.SetStretch(CompositionStretch::None)?;
        b.SetHorizontalAlignmentRatio(0.0)?;
        b.SetVerticalAlignmentRatio(0.0)?;
        Ok(b)
    }

    /// The part of the screen that has glass in it right now. The smaller, the
    /// less there is to blur.
    pub fn set_area(&mut self, area: RECT) -> Result<bool> {
        let moved = self.area != area;
        if moved {
            self.area = area;
            let size = Vector2 { X: (area.right - area.left) as f32, Y: (area.bottom - area.top) as f32 };
            self.sharp.SetSourceSize(size)?;
            self.soft.SetSourceSize(size)?;
            self.softener.SetSize(size)?;
            for p in self.pictures.values() {
                p.visual.SetOffset(self.within(&p.rect))?;
            }
        }
        Ok(moved)
    }

    /// How much the picture is blurred, in pixels, and how rich its colours are.
    pub fn soften(&mut self, blur: f32, rich: f32) -> Result<()> {
        if self.softness == (blur, rich) {
            return Ok(());
        }
        self.softness = (blur, rich);
        let source: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&HSTRING::from("behind"))?.cast()?;
        let blur: IGraphicsEffect = Effect {
            id: CLSID_D2D1GaussianBlur,
            // How far, how thoroughly (0: quickly), and 1: nothing seeps in from outside.
            values: vec![Value::Float(blur), Value::Choice(0), Value::Choice(1)],
            source,
        }
        .into();
        let all: IGraphicsEffect =
            Effect { id: CLSID_D2D1Saturation, values: vec![Value::Float(rich)], source: blur.cast()? }.into();
        let brush = self.compositor.CreateEffectFactory(&all)?.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("behind"), &self.from(&self.sharp)?)?;
        self.softener.SetBrush(&brush)
    }

    /// Keeps the pictures where the windows are. `places`: where there is glass.
    pub fn follow(&mut self, places: &[RECT]) -> Result<()> {
        let mut found: Vec<(isize, RECT)> = behind(places);
        found.reverse();
        let mut order = vec![];
        for (h, r) in found {
            let at = self.within(&r);
            let same_size = |a: &RECT| a.right - a.left == r.right - r.left && a.bottom - a.top == r.bottom - r.top;
            match self.pictures.get_mut(&h) {
                Some(p) if p.rect == r => {}
                Some(p) => {
                    if !same_size(&p.rect) {
                        unsafe { DwmUpdateThumbnailProperties(p.id, &whole(&r))? };
                    }
                    p.rect = r;
                    p.visual.SetOffset(at)?;
                }
                None => {
                    let (mut visual, mut id) = (null_mut(), 0);
                    let made = unsafe {
                        (self.mirror)(self.host, wins::hwnd(h), 2, &whole(&r), self.device.as_raw(), &mut visual, &mut id)
                    };
                    // Some windows won't have it. Then there is one fewer.
                    if made.is_err() || visual.is_null() {
                        continue;
                    }
                    let visual: Visual = unsafe { IDCompositionVisual2::from_raw(visual) }.cast()?;
                    visual.SetOffset(at)?;
                    self.pictures.insert(h, Picture { visual, id, rect: r });
                }
            }
            order.push(h);
        }
        if order != self.order {
            let all = self.stack.Children()?;
            all.RemoveAll()?;
            for h in &order {
                all.InsertAtTop(&self.pictures[h].visual)?;
            }
            self.pictures.retain(|h, _| order.contains(h));
            self.order = order;
        }
        Ok(())
    }

    fn within(&self, r: &RECT) -> Vector3 {
        Vector3 { X: (r.left - self.area.left) as f32, Y: (r.top - self.area.top) as f32, Z: 0.0 }
    }
}

/// Windows that can be seen in any of these places, front to back.
fn behind(places: &[RECT]) -> Vec<(isize, RECT)> {
    unsafe extern "system" fn each(h: HWND, all: LPARAM) -> BOOL {
        unsafe { (*(all.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut all: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        let seen = |h: &HWND| {
            let mut r = RECT::default();
            let mut pid = 0;
            GetWindowThreadProcessId(*h, Some(&mut pid));
            // Click-through overlays cover the whole screen and are mostly empty.
            let overlay = (WS_EX_LAYERED | WS_EX_TRANSPARENT).0;
            let ok = IsWindowVisible(*h).as_bool()
                && !IsIconic(*h).as_bool()
                && pid != std::process::id()
                && GetWindowLongW(*h, GWL_EXSTYLE) as u32 & overlay != overlay
                && GetWindowRect(*h, &mut r).is_ok()
                && places.iter().any(|p| meet(p, &r))
                && !wins::is_cloaked(*h);
            ok.then_some((h.0 as isize, r))
        };
        all.iter().filter_map(seen).take(24).collect()
    }
}

/// Side of the picture of the light that follows the pointer.
pub const GLOW: f32 = 128.0;

/// A piece of glass. Its layers are cut out with ready-made masks: cutting them
/// with shapes costs a graphics chip from 2015 most of its time.
pub struct Pane {
    pub visual: ContainerVisual,
    layers: Vec<(SpriteVisual, CompositionMaskBrush, CompositionSurfaceBrush)>,
    glint: SpriteVisual,
    light: CompositionMaskBrush,
    glow: RefCell<Option<CompositionSurfaceBrush>>,
    flat: Cell<bool>,
}

/// How round the corners of each layer are. Flat glass has only the one.
pub fn corners(thickness: f32, radius: f32, scale: f32, flat: bool) -> Vec<f32> {
    let one = |i| (radius - bend(i as f32 / (LAYERS - 1) as f32, thickness, scale).0).max(3.0 * scale);
    (0..if flat { 1 } else { LAYERS }).map(one).collect()
}

impl Pane {
    pub fn new(b: &Backdrop) -> Result<Self> {
        let c = &b.compositor;
        let visual = c.CreateContainerVisual()?;
        let mut layers = vec![];
        for _ in 0..LAYERS {
            let (layer, cut, picture) = (c.CreateSpriteVisual()?, c.CreateMaskBrush()?, b.from(&b.soft)?);
            cut.SetSource(&picture)?;
            layer.SetBrush(&cut)?;
            visual.Children()?.InsertAtTop(&layer)?;
            layers.push((layer, cut, picture));
        }
        let (glint, light) = (c.CreateSpriteVisual()?, c.CreateMaskBrush()?);
        glint.SetBrush(&light)?;
        glint.SetOpacity(0.0)?;
        visual.Children()?.InsertAtTop(&glint)?;
        Ok(Pane { visual, layers, glint, light, glow: RefCell::new(None), flat: Cell::new(false) })
    }

    /// `masks`: one for each of `corners`. `glow`: the light, `GLOW` wide.
    pub fn cut(&self, masks: &[CompositionNineGridBrush], glow: CompositionSurfaceBrush) -> Result<()> {
        self.flat.set(masks.len() == 1);
        for (i, (layer, cut, _)) in self.layers.iter().enumerate() {
            layer.SetIsVisible(i < masks.len())?;
            if let Some(m) = masks.get(i) {
                cut.SetMask(m)?;
            }
        }
        glow.SetStretch(CompositionStretch::None)?;
        glow.SetHorizontalAlignmentRatio(0.0)?;
        glow.SetVerticalAlignmentRatio(0.0)?;
        self.light.SetSource(&glow)?;
        self.light.SetMask(&masks[0])?;
        self.glow.replace(Some(glow));
        Ok(())
    }

    /// `at`: within the parent. `screen`: the same corner on the screen.
    pub fn place(&self, b: &Backdrop, at: (f32, f32), screen: (f32, f32), (w, h): (f32, f32), scale: f32) -> Result<()> {
        let (x, y) = (screen.0 - b.area.left as f32, screen.1 - b.area.top as f32);
        self.visual.SetOffset(Vector3 { X: at.0, Y: at.1, Z: 0.0 })?;
        self.visual.SetSize(Vector2 { X: w, Y: h })?;
        self.glint.SetSize(Vector2 { X: w, Y: h })?;
        for (i, (layer, _, picture)) in self.layers.iter().enumerate() {
            let (d, s) = if self.flat.get() { (0.0, 0.0) } else { bend(i as f32 / (LAYERS - 1) as f32, w.min(h), scale) };
            let size = Vector2 { X: (w - d * 2.0).max(1.0), Y: (h - d * 2.0).max(1.0) };
            let k = Vector2 { X: size.X / (w - s * 2.0).max(1.0), Y: size.Y / (h - s * 2.0).max(1.0) };
            layer.SetOffset(Vector3 { X: d, Y: d, Z: 0.0 })?;
            layer.SetSize(size)?;
            picture.SetScale(k)?;
            picture.SetOffset(Vector2 { X: -(x + s) * k.X, Y: -(y + s) * k.Y })?;
            if self.flat.get() {
                break;
            }
        }
        Ok(())
    }

    /// Where the light falls, from the pane's corner, and how strongly.
    pub fn shine(&self, x: f32, y: f32, size: f32, strength: f32) -> Result<()> {
        self.glint.SetOpacity(strength)?;
        if let Some(g) = &*self.glow.borrow() {
            g.SetScale(Vector2 { X: size / GLOW, Y: size / GLOW })?;
            g.SetOffset(Vector2 { X: x - size / 2.0, Y: y - size / 2.0 })?;
        }
        Ok(())
    }
}

/// For a layer `t` of the way in from the edge (0) to where the glass is flat (1):
/// how far in it starts, and how far in what it shows there really is.
fn bend(t: f32, thickness: f32, scale: f32) -> (f32, f32) {
    let rim = (thickness * 0.25).min(20.0 * scale);
    let reach = rim * 1.35;
    // The slope of a quarter circle: steep at the edge, flat further in.
    let d = rim * t;
    (d, d + reach * (1.0 - (1.0 - (1.0 - t).powi(2)).sqrt()))
}

/// Runs once in a process of its own, where a crash does no harm.
pub fn try_out() -> Result<()> {
    unsafe {
        let class = w!("DockTrial");
        let module = GetModuleHandleW(None)?.into();
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain), hInstance: module, lpszClassName: class, ..Default::default() });
        let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
        let h = CreateWindowExW(style, class, w!(""), WS_POPUP, 0, 0, 64, 64, None, None, Some(module), None)?;
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let mut r = Renderer::new(h, true)?;
        // It has to be on screen to count, but nobody needs to notice.
        r.dim()?;
        let area = RECT { left: 0, top: 0, right: 200, bottom: 200 };
        r.set_area(area)?;
        r.follow(&[area])?;
        for look in [Background::Liquid, Background::Frosted] {
            r.set_frame(60.0, 1.0, &Palette { dark: false, blur: true, mirrored: true, look })?;
            r.place_bar(&Bar { left: 0.0, width: 64.0, top: 0.0, height: 60.0, slide: 0.0, light: (9.0, 9.0, 1.0) })?;
            r.commit();
            DwmFlush()?;
        }
        let (Some(device), true) = (r.device(), r.sees_something()) else { return Err(E_FAIL.into()) };
        for _ in 0..4 {
            device.Commit()?;
            DwmFlush()?;
        }
        // Still in one piece?
        if device.cast::<IDCompositionDevice>()?.CheckDeviceState()?.as_bool() { Ok(()) } else { Err(E_FAIL.into()) }
    }
}

/// Which Windows this is, down to the update.
fn build() -> String {
    use windows::Win32::System::Registry::*;
    let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let mut text = [0u16; 32];
    let (mut size, mut update, mut four) = (64u32, 0u32, 4u32);
    unsafe {
        let _ = RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("CurrentBuildNumber"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr() as _), Some(&mut size));
        let _ = RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("UBR"), RRF_RT_REG_DWORD, None, Some(&mut update as *mut _ as _), Some(&mut four));
    }
    format!("{}.{update} with {}", crate::shell::from_wide(&text), env!("CARGO_PKG_VERSION"))
}

/// What came of earlier trials: whether it worked, or how often it hasn't.
fn earlier(known: &str, build: &str) -> std::result::Result<bool, u32> {
    match known.strip_prefix(build).map(str::trim) {
        Some("yes") => Ok(true),
        // Once may be bad luck, such as a computer still busy starting up.
        Some(no) => match no.strip_prefix("no").and_then(|n| n.trim().parse().ok()).unwrap_or(0) {
            n if n >= 3 => Ok(false),
            n => Err(n),
        },
        None => Err(0),
    }
}

/// Whether this Windows can do it. Finds out once after every update of either.
pub fn works() -> bool {
    let file = config::cache().join("glass");
    let build = build();
    let known = std::fs::read_to_string(&file).unwrap_or_default();
    let failed = match earlier(&known, &build) {
        Ok(answer) => return answer,
        Err(n) => n,
    };
    let tried = || {
        let mut trial = Command::new(std::env::current_exe().ok()?).arg("--try-glass").spawn().ok()?;
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(6) {
            if let Some(end) = trial.try_wait().ok()? {
                return Some(end.success());
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let _ = trial.kill();
        None
    };
    let yes = tried() == Some(true);
    note!("liquid glass on {build}: {}", if yes { "works" } else { "does not work" });
    let _ = std::fs::create_dir_all(config::cache());
    let _ = std::fs::write(file, if yes { format!("{build} yes") } else { format!("{build} no {}", failed + 1) });
    yes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_it_three_chances() {
        assert_eq!(earlier("", "26100.1 with 1.0"), Err(0));
        assert_eq!(earlier("26100.1 with 1.0 yes", "26100.1 with 1.0"), Ok(true));
        assert_eq!(earlier("26100.1 with 1.0 no 1", "26100.1 with 1.0"), Err(1));
        assert_eq!(earlier("26100.1 with 1.0 no 3", "26100.1 with 1.0"), Ok(false));
        assert_eq!(earlier("26100.1 with 1.0 no 3", "26100.2 with 1.0"), Err(0), "another Windows");
    }

    #[test]
    fn bends_most_at_the_edge() {
        let shift = |t| { let (d, s) = bend(t, 71.0, 1.0); s - d };
        assert!(shift(0.0) > 15.0 && shift(1.0).abs() < 0.01);
        assert!((0..10).all(|i| shift(i as f32 / 10.0) > shift((i + 1) as f32 / 10.0)));
        // What a layer shows must never be inside out.
        for h in [30.0, 71.0, 120.0] {
            assert!((0..=10).all(|i| bend(i as f32 / 10.0, h, 1.5).1 * 2.0 < h), "{h}");
        }
    }
}
