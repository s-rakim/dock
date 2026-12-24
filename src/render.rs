//! Drawing. Every icon is painted once into a texture and from then on only moved
//! and scaled by the compositor, so a frame costs a handful of property writes.

use crate::{
    art::Painted,
    config::Background,
    glass::{self, Backdrop, Pane},
    pixels::Image,
    symbols,
    tiles::MARGIN,
};
use std::{cell, mem::ManuallyDrop};
use windows::{
    core::{w, Interface, Result, HSTRING},
    Foundation::Size,
    Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat},
    System::DispatcherQueueController,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::IDCompositionDesktopDevice,
            DirectWrite::*,
            Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice, DXGI_ERROR_DEVICE_REMOVED},
        },
        System::WinRT::{Composition::*, *},
    },
    UI::{
        Composition::{Desktop::DesktopWindowTarget, *},
        ViewManagement::{UIColorType, UISettings},
    },
};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

/// A pane of glass in a window of its own, beside the dock.
pub struct Panel {
    root: ContainerVisual,
    back: SpriteVisual,
    outline: CompositionRoundedRectangleGeometry,
    face: SpriteVisual,
    pane: Option<Pane>,
    /// Where on the screen its window is.
    place: cell::Cell<(f32, f32)>,
    /// What its pane was cut for.
    shape: cell::Cell<(f32, f32, f32, bool)>,
    _target: DesktopWindowTarget,
}

/// Room around a panel for its shadow, at 100% scaling.
pub const PANEL_MARGIN: f32 = 14.0;

/// One window in a preview: where its title, picture and close button go.
pub struct Cell {
    pub title: String,
    pub all: D2D_RECT_F,
    pub picture: D2D_RECT_F,
    pub close: D2D_RECT_F,
}

/// Side of the texture for a tile of this size, shadow included.
pub fn side(tile: f32) -> u32 {
    (tile * (1.0 + MARGIN * 2.0)).ceil() as u32
}

pub struct Palette {
    pub dark: bool,
    pub blur: bool,
    /// Frosted glass made from the pictures that liquid glass is made of, for a
    /// Windows that has no blur to offer.
    pub mirrored: bool,
    pub look: Background,
}

impl Palette {
    fn is_pane(&self) -> bool {
        self.look == Background::Liquid || (self.look == Background::Frosted && self.mirrored)
    }

    fn tint(&self) -> ([u8; 3], f32) {
        match (self.dark, self.blur) {
            (true, true) => ([28, 28, 32], 0.42),
            (true, false) => ([44, 44, 48], 0.96),
            (false, true) => ([246, 246, 250], 0.38),
            (false, false) => ([232, 233, 238], 0.96),
        }
    }

    /// Without a capable GPU Windows accepts the request for a blur and then
    /// hands over plain black. Nothing reports this, but it shows: the glass is
    /// then exactly the tint on black, from one end to the other.
    pub fn is_blank_glass(&self, row: &Image) -> bool {
        let (shade, alpha) = self.tint();
        let on_black = |c: usize| (shade[c] as f32 * alpha).round() as i32;
        row.data.chunks_exact(4).all(|p| (0..3).all(|c| (p[2 - c] as i32 - on_black(c)).abs() <= 3))
    }
}

/// One icon: a crisp texture at resting size and a larger one for magnifying.
pub struct Sprite {
    pub visual: SpriteVisual,
    pub dot: SpriteVisual,
    brushes: Option<[CompositionSurfaceBrush; 2]>,
    zoomed: bool,
}

pub struct Bar {
    pub left: f32,
    pub width: f32,
    pub top: f32,
    pub height: f32,
    /// How far the dock has gone down.
    pub slide: f32,
    /// The pointer, and how much light it brings.
    pub light: (f32, f32, f32),
}

/// What it takes for liquid glass.
struct Lens {
    device: IDCompositionDesktopDevice,
    backdrop: Backdrop,
    pane: Pane,
}

pub struct Renderer {
    pub compositor: Compositor,
    graphics: CompositionGraphicsDevice,
    d3d: ID3D11Device,
    factory: ID2D1Factory1,
    dwrite: IDWriteFactory,
    root: ContainerVisual,
    backdrop: SpriteVisual,
    outline: CompositionRoundedRectangleGeometry,
    frame: SpriteVisual,
    icons: ContainerVisual,
    dots: ContainerVisual,
    label: SpriteVisual,
    dot_brush: Option<CompositionSurfaceBrush>,
    line: CompositionColorBrush,
    frame_margin: f32,
    scale: f32,
    lens: Option<Lens>,
    /// Where on the screen the canvas starts.
    canvas: cell::Cell<(f32, f32)>,
    _target: DesktopWindowTarget,
    _queue: DispatcherQueueController,
}

pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

pub fn rounded(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }
}

fn grow(r: D2D_RECT_F, by: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

pub fn d3d_device() -> Result<ID3D11Device> {
    let create = |kind| {
        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        }
        .map(|_| device.unwrap())
    };
    create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))
}

/// Windows' accent colour.
pub fn accent() -> [u8; 3] {
    UISettings::new()
        .and_then(|s| s.GetColorValue(UIColorType::Accent))
        .map_or([10, 132, 255], |c| [c.R, c.G, c.B])
}

/// What Windows calls the app mode, as opposed to that of its own taskbar.
pub fn apps_are_light() -> bool {
    let text = UISettings::new().and_then(|s| s.GetColorValue(UIColorType::Foreground));
    text.map_or(true, |c| c.R < 128)
}

/// Whether Windows will blur what is behind us: not on weak GPUs, on battery
/// saver, or with "Transparency effects" switched off.
pub fn can_blur() -> bool {
    UISettings::new().and_then(|s| s.AdvancedEffectsEnabled()).unwrap_or(false)
}

/// The compositor won't work without.
pub fn queue() -> Result<DispatcherQueueController> {
    unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        })
    }
}

/// Where a window's visuals go.
pub fn target(c: &Compositor, hwnd: HWND) -> Result<DesktopWindowTarget> {
    unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true) }
}

impl Renderer {
    /// `lens`: get ready for liquid glass, if this Windows can do it.
    pub fn new(hwnd: HWND, lens: bool) -> Result<Self> {
        unsafe {
            let queue = queue()?;
            let d3d = d3d_device()?;
            let special = lens.then(|| crate::glass::compositor(&d3d.cast()?)).and_then(|c| c.ok());
            let (compositor, device) = match special {
                Some((c, d)) => (c, Some(d)),
                None => (Compositor::new()?, None),
            };
            let target = target(&compositor, hwnd)?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&d3d.cast::<IDXGIDevice>()?)?;
            let graphics = compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let root = compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            let backdrop = compositor.CreateSpriteVisual()?;
            let outline = compositor.CreateRoundedRectangleGeometry()?;
            backdrop.SetClip(&compositor.CreateGeometricClipWithGeometry(&outline)?)?;
            let frame = compositor.CreateSpriteVisual()?;
            let dots = compositor.CreateContainerVisual()?;
            let icons = compositor.CreateContainerVisual()?;
            let label = compositor.CreateSpriteVisual()?;
            label.SetIsVisible(false)?;
            let children = root.Children()?;
            children.InsertAtTop(&backdrop)?;
            children.InsertAtTop(&frame)?;
            children.InsertAtTop(&dots)?;
            children.InsertAtTop(&icons)?;
            children.InsertAtTop(&label)?;
            let line = compositor.CreateColorBrush()?;
            let lens = device.map(|device| -> Result<Lens> {
                let backdrop = Backdrop::new(&compositor, &device, hwnd)?;
                let pane = Pane::new(&backdrop)?;
                pane.visual.SetIsVisible(false)?;
                children.InsertAtBottom(&pane.visual)?;
                Ok(Lens { device, backdrop, pane })
            });
            let lens = lens.transpose()?;

            Ok(Renderer {
                compositor,
                graphics,
                d3d,
                factory,
                dwrite,
                root,
                backdrop,
                outline,
                frame,
                icons,
                dots,
                label,
                dot_brush: None,
                line,
                frame_margin: 0.0,
                scale: 1.0,
                lens,
                canvas: Default::default(),
                _target: target,
                _queue: queue,
            })
        }
    }

    /// The driver was updated or crashed. Everything painted is gone after this.
    pub fn recover_if_lost(&mut self) -> Result<bool> {
        unsafe {
            if self.d3d.GetDeviceRemovedReason().is_ok() {
                return Ok(false);
            }
            if self.lens.is_some() {
                return Err(DXGI_ERROR_DEVICE_REMOVED.into());
            }
            self.d3d = d3d_device()?;
            let d2d = self.factory.CreateDevice(&self.d3d.cast::<IDXGIDevice>()?)?;
            self.graphics.cast::<ICompositionGraphicsDeviceInterop>()?.SetRenderingDevice(&d2d)?;
            Ok(true)
        }
    }

    // ---- Liquid glass --------------------------------------------------------

    pub fn has_lens(&self) -> bool {
        self.lens.is_some()
    }

    /// Where on the screen the canvas starts.
    pub fn set_canvas(&self, at: (f32, f32)) {
        self.canvas.set(at);
    }

    /// The part of the screen that has glass in it. Says whether that is news.
    pub fn set_area(&mut self, area: RECT) -> Result<bool> {
        match &mut self.lens {
            Some(l) => l.backdrop.set_area(area),
            None => Ok(false),
        }
    }

    /// Catches up with the windows behind these places.
    pub fn follow(&mut self, places: &[RECT]) -> Result<()> {
        match &mut self.lens {
            Some(l) => l.backdrop.follow(places),
            None => Ok(()),
        }
    }

    /// Hardly to be seen. For the trial.
    pub fn dim(&self) -> Result<()> {
        self.root.SetOpacity(0.01)
    }

    pub fn device(&self) -> Option<&IDCompositionDesktopDevice> {
        self.lens.as_ref().map(|l| &l.device)
    }

    pub fn sees_something(&self) -> bool {
        self.lens.as_ref().is_some_and(|l| !l.backdrop.is_empty())
    }

    /// Cuts a pane to shape.
    fn cut(&self, pane: &Pane, thickness: f32, radius: f32, scale: f32, flat: bool) -> Result<()> {
        let masks = glass::corners(thickness, radius, scale, flat).into_iter().map(|r| {
            let inset = r.ceil() + 1.0;
            let side = inset * 2.0 + 2.0;
            let mask = self.paint(side, side, |c| unsafe {
                let white = c.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)?;
                c.FillRoundedRectangle(&rounded(rect(0.0, 0.0, side, side), r), &white);
                Ok(())
            })?;
            let grid = self.compositor.CreateNineGridBrush()?;
            grid.SetSource(&mask)?;
            grid.SetInsetsWithValues(inset, inset, inset, inset)?;
            Ok(grid)
        });
        let masks = masks.collect::<Result<Vec<_>>>()?;
        let side = glass::GLOW;
        let glow = self.paint(side, side, |c| unsafe {
            let stops = [(0.0, 0.47), (0.4, 0.18), (1.0, 0.0)]
                .map(|(position, a)| D2D1_GRADIENT_STOP { position, color: rgba(255, 255, 255, a) });
            let rt: ID2D1RenderTarget = c.cast()?;
            let stops = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            let mid = Vector2 { X: side / 2.0, Y: side / 2.0 };
            let round = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: mid,
                gradientOriginOffset: Vector2::default(),
                radiusX: side / 2.0,
                radiusY: side / 2.0,
            };
            let brush = c.CreateRadialGradientBrush(&round, None, &stops)?;
            c.FillRectangle(&rect(0.0, 0.0, side, side), &brush);
            Ok(())
        })?;
        pane.cut(&masks, glow)
    }

    /// With a lens nothing shows until this is called.
    pub fn commit(&self) {
        if let Some(l) = &self.lens {
            unsafe {
                let _ = l.device.Commit();
            }
        }
    }

    /// Everything about the glass that doesn't move: the light on its rim, the
    /// tint, and the shadow underneath.
    fn draw_glass(&self, c: &ID2D1DeviceContext, body: D2D_RECT_F, radius: f32, scale: f32, p: &Palette, tint: f32) -> Result<()> {
        unsafe {
            let plain = |r: u8, a: f32| c.CreateSolidColorBrush(&rgba(r, r, r, a), None);
            c.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            c.FillRoundedRectangle(&rounded(body, radius), &if p.dark { plain(16, tint)? } else { plain(255, tint)? });
            c.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);

            // Light gathers inside the rim and fades towards the middle.
            let depth = (7.0 * scale).round();
            for i in 0..depth as i32 {
                let t = i as f32 / depth;
                let a = (1.0 - t).powi(2) * if p.dark { 0.10 } else { 0.20 };
                let r = grow(body, -(i as f32 + 0.5));
                c.DrawRoundedRectangle(&rounded(r, (radius - i as f32 - 0.5).max(1.0)), &plain(255, a)?, 1.0, None);
            }
            // The rim itself catches it from the top left, and again opposite.
            let stops = |list: &[(f32, f32)]| {
                let list: Vec<_> = list
                    .iter()
                    .map(|&(position, a)| D2D1_GRADIENT_STOP { position, color: rgba(255, 255, 255, a) })
                    .collect();
                let rt: ID2D1RenderTarget = c.cast()?;
                rt.CreateGradientStopCollection(&list, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            };
            let k = if p.dark { 0.72 } else { 1.0 };
            let along = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: body.left, Y: body.top },
                endPoint: Vector2 { X: body.right, Y: body.bottom },
            };
            let rim = stops(&[(0.0, 0.95 * k), (0.32, 0.55 * k), (0.52, 0.18 * k), (0.72, 0.4 * k), (1.0, 0.85 * k)])?;
            let rim = c.CreateLinearGradientBrush(&along, None, &rim)?;
            let px = (1.25 * scale).max(1.0);
            c.DrawRoundedRectangle(&rounded(grow(body, -px * 0.5), radius - px * 0.5), &rim, px, None);
            // A hairline outside keeps it apart from a white page.
            let edge = plain(0, if p.dark { 0.35 } else { 0.10 })?;
            c.DrawRoundedRectangle(&rounded(grow(body, 0.5), radius + 0.5), &edge, 1.0, None);
        }
        Ok(())
    }

    pub fn paint(
        &self,
        width: f32,
        height: f32,
        draw: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<CompositionSurfaceBrush> {
        unsafe {
            let surface = self.graphics.CreateDrawingSurface(
                Size { Width: width.ceil().max(1.0), Height: height.ceil().max(1.0) },
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
            let mut at = POINT::default();
            let ctx: ID2D1DeviceContext = interop.BeginDraw(None, &mut at)?;
            ctx.SetDpi(96.0, 96.0);
            ctx.SetTransform(&Matrix3x2::translation(at.x as f32, at.y as f32));
            ctx.Clear(Some(&rgba(0, 0, 0, 0.0)));
            let drawn = draw(&ctx);
            interop.EndDraw()?;
            drawn?;
            let brush = self.compositor.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::Fill)?;
            Ok(brush)
        }
    }

    // ---- The dock itself ---------------------------------------------------

    pub fn set_frame(&mut self, height: f32, scale: f32, p: &Palette) -> Result<()> {
        let radius = height * if p.look == Background::Liquid { 0.40 } else { 0.33 };
        let margin = (22.0 * scale).round();
        let edge = margin + radius.ceil() + 2.0;
        let (w, h) = (edge * 2.0 + 4.0, height + margin * 2.0);
        let px = scale.max(1.0).floor();
        self.scale = scale;
        let liquid = p.look == Background::Liquid;
        if let Some(l) = &mut self.lens {
            l.pane.visual.SetIsVisible(p.is_pane())?;
            if p.is_pane() {
                let (blur, rich) = if liquid { (3.0, 1.35) } else { (20.0, 1.6) };
                l.backdrop.soften(blur * scale, rich)?;
            }
        }
        if let Some(l) = self.lens.as_ref().filter(|_| p.is_pane()) {
            self.cut(&l.pane, height, radius, scale, !liquid)?;
        }
        let brush = self.paint(w, h, |c| unsafe {
            let body = rect(margin, margin, w - margin * 2.0, height);
            if p.look == Background::None {
                return Ok(());
            }
            for i in 0..12 {
                let t = i as f32 / 12.0;
                let mut r = grow(body, margin * 0.8 * (1.0 - t));
                r.top += 4.0 * scale;
                r.bottom += 3.0 * scale;
                let b = c.CreateSolidColorBrush(&rgba(0, 0, 0, 0.004 + 0.012 * t), None)?;
                c.FillRoundedRectangle(&rounded(r, radius + margin * 0.8 * (1.0 - t)), &b);
            }
            // Punch the shadow out from under the glass, then tint it.
            if liquid {
                return self.draw_glass(c, body, radius, scale, p, if p.dark { 0.26 } else { 0.14 });
            }
            let (shade, alpha) = p.tint();
            let tint = rgba(shade[0], shade[1], shade[2], alpha);
            c.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            let b = c.CreateSolidColorBrush(&tint, None)?;
            c.FillRoundedRectangle(&rounded(body, radius), &b);
            c.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);

            let outer = c.CreateSolidColorBrush(&rgba(0, 0, 0, if p.dark { 0.45 } else { 0.14 }), None)?;
            c.DrawRoundedRectangle(&rounded(grow(body, px * 0.5), radius + px * 0.5), &outer, px, None);
            let inner = c.CreateSolidColorBrush(&rgba(255, 255, 255, if p.dark { 0.18 } else { 0.55 }), None)?;
            c.DrawRoundedRectangle(&rounded(grow(body, -px * 0.5), radius - px * 0.5), &inner, px, None);
            Ok(())
        })?;
        let grid = self.compositor.CreateNineGridBrush()?;
        grid.SetSource(&brush)?;
        grid.SetInsetsWithValues(edge, edge, edge, edge)?;
        self.frame.SetBrush(&grid)?;
        self.frame_margin = margin;

        self.outline.SetCornerRadius(Vector2 { X: radius, Y: radius })?;
        if p.blur && p.look == Background::Frosted && !p.mirrored {
            self.backdrop.SetBrush(&self.compositor.CreateHostBackdropBrush()?)?;
        } else {
            self.backdrop.SetBrush(None::<&CompositionBrush>)?;
        }

        let d = (if p.look == Background::Frosted { 4.0 } else { 5.0 } * scale).round();
        let ink = if p.dark { rgba(255, 255, 255, 0.85) } else { rgba(20, 20, 24, 0.75) };
        self.dot_brush = Some(self.paint(d, d, |c| unsafe {
            let center = Vector2 { X: d / 2.0, Y: d / 2.0 };
            let mut ink = ink;
            if p.look != Background::Frosted {
                // There is no telling what is behind it: white, in a dark ring.
                let ring = c.CreateSolidColorBrush(&rgba(0, 0, 0, 0.45), None)?;
                c.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: d / 2.0, radiusY: d / 2.0 }, &ring);
                ink = rgba(255, 255, 255, 0.95);
            }
            let b = c.CreateSolidColorBrush(&ink, None)?;
            let d = if p.look != Background::Frosted { d - 1.5 * scale } else { d };
            c.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: d / 2.0, radiusY: d / 2.0 }, &b);
            Ok(())
        })?);
        self.line.SetColor(if p.look == Background::None {
            windows::UI::Color { A: 0, R: 0, G: 0, B: 0 }
        } else if p.dark {
            windows::UI::Color { A: 70, R: 255, G: 255, B: 255 }
        } else {
            windows::UI::Color { A: 60, R: 0, G: 0, B: 0 }
        })
    }

    pub fn place_bar(&self, b: &Bar) -> Result<()> {
        let (x, w) = (b.left.round(), b.width.round());
        let at = |dx: f32| Vector3 { X: x - dx, Y: b.top - dx, Z: 0.0 };
        self.backdrop.SetOffset(at(0.0))?;
        self.backdrop.SetSize(Vector2 { X: w, Y: b.height })?;
        self.outline.SetSize(Vector2 { X: w, Y: b.height })?;
        if let Some(l) = &self.lens {
            let on_screen = (self.canvas.get().0 + x, self.canvas.get().1 + b.top + b.slide);
            l.pane.place(&l.backdrop, (x, b.top), on_screen, (w, b.height), self.scale)?;
            let (lx, ly, strength) = b.light;
            l.pane.shine(lx - x, ly - b.top, b.height * 3.4, strength)?;
        }
        let m = self.frame_margin;
        self.frame.SetOffset(at(m))?;
        self.frame.SetSize(Vector2 { X: w + m * 2.0, Y: b.height + m * 2.0 })
    }

    /// Slides everything down by `y`.
    pub fn slide(&self, y: f32) -> Result<()> {
        self.root.SetOffset(Vector3 { X: 0.0, Y: y, Z: 0.0 })
    }

    // ---- Icons ---------------------------------------------------------------

    pub fn sprite(&self) -> Result<Sprite> {
        let visual = self.compositor.CreateSpriteVisual()?;
        let dot = self.compositor.CreateSpriteVisual()?;
        dot.SetIsVisible(false)?;
        self.icons.Children()?.InsertAtTop(&visual)?;
        self.dots.Children()?.InsertAtTop(&dot)?;
        Ok(Sprite { visual, dot, brushes: None, zoomed: false })
    }

    pub fn remove(&self, s: &Sprite) {
        let _ = self.icons.Children().and_then(|c| c.Remove(&s.visual));
        let _ = self.dots.Children().and_then(|c| c.Remove(&s.dot));
    }

    pub fn raise(&self, s: &Sprite) {
        if let Ok(c) = self.icons.Children() {
            let _ = c.Remove(&s.visual);
            let _ = c.InsertAtTop(&s.visual);
        }
    }

    pub fn set_line(&self, s: &Sprite) -> Result<()> {
        s.visual.SetBrush(&self.line)
    }

    pub fn set_art(&self, s: &mut Sprite, rest: &Painted, zoomed: &Painted) -> Result<()> {
        s.brushes = Some([self.upload(rest)?, self.upload(zoomed)?]);
        s.visual.SetBrush(&s.brushes.as_ref().unwrap()[s.zoomed as usize])?;
        match &self.dot_brush {
            Some(b) => s.dot.SetBrush(b),
            None => Ok(()),
        }
    }

    fn upload(&self, p: &Painted) -> Result<CompositionSurfaceBrush> {
        let side = p.image.width as f32;
        self.paint(side, side, |c| {
            let whole = rect(0.0, 0.0, side, side);
            let bmp = self.bitmap(c, &p.image)?;
            unsafe { c.DrawBitmap(&bmp, Some(&whole), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None) };
            let t = side / (1.0 + MARGIN * 2.0);
            for l in &p.text {
                let row = rect(0.0, t * (MARGIN + l.y) - 1.0, side, 2.0);
                let [r, g, b] = l.ink;
                if l.halo {
                    let d = (t * 0.02).max(0.7);
                    for (dx, dy, a) in [(-d, 0.0, 0.16), (d, 0.0, 0.16), (0.0, -d, 0.1), (0.0, d, 0.3), (0.0, d * 2.0, 0.18)] {
                        let near = D2D_RECT_F { left: row.left + dx, right: row.right + dx, top: row.top + dy, bottom: row.bottom + dy };
                        self.centred(c, &l.text, t * l.size, l.weight, near, rgba(0, 0, 0, a))?;
                    }
                }
                self.centred(c, &l.text, t * l.size, l.weight, row, rgba(r, g, b, 1.0))?;
            }
            Ok(())
        })
    }

    /// `x`, `bottom`: middle of the tile's lower edge.
    pub fn place(&self, s: &mut Sprite, x: f32, bottom: f32, size: f32, rest: f32) -> Result<()> {
        let still = (size - rest).abs() < 0.05;
        if let Some(b) = &s.brushes {
            if s.zoomed == still {
                s.zoomed = !still;
                s.visual.SetBrush(&b[s.zoomed as usize])?;
            }
        }
        let full = if still { (rest * (1.0 + MARGIN * 2.0)).ceil() } else { size * (1.0 + MARGIN * 2.0) };
        let (mut left, mut top) = (x - full / 2.0, bottom + size * MARGIN - full);
        if still {
            (left, top) = (left.round(), top.round());
        }
        s.visual.SetSize(Vector2 { X: full, Y: full })?;
        s.visual.SetOffset(Vector3 { X: left, Y: top, Z: 0.0 })
    }

    pub fn place_dot(&self, s: &Sprite, show: bool, x: f32, y: f32, scale: f32) -> Result<()> {
        s.dot.SetIsVisible(show)?;
        if show {
            let d = (4.0 * scale).round();
            s.dot.SetSize(Vector2 { X: d, Y: d })?;
            s.dot.SetOffset(Vector3 { X: (x - d / 2.0).round(), Y: (y - d / 2.0).round(), Z: 0.0 })?;
        }
        Ok(())
    }

    pub fn place_line(&self, s: &Sprite, x: f32, top: f32, height: f32, scale: f32) -> Result<()> {
        s.visual.SetSize(Vector2 { X: scale.max(1.0).floor(), Y: height })?;
        s.visual.SetOffset(Vector3 { X: x.round(), Y: top.round(), Z: 0.0 })
    }

    pub fn bitmap(&self, c: &ID2D1DeviceContext, img: &Image) -> Result<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let size = D2D_SIZE_U { width: img.width, height: img.height };
        unsafe { c.CreateBitmap(size, Some(img.data.as_ptr() as _), img.width * 4, &props) }
    }

    // ---- Text ------------------------------------------------------------------

    fn text(&self, s: &str, size: f32, weight: i32, max: f32) -> Result<IDWriteTextLayout> {
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                w!("Segoe UI Variable Display"),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let dots = self.dwrite.CreateEllipsisTrimmingSign(&format)?;
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            format.SetTrimming(&trim, &dots)?;
            let text: Vec<u16> = HSTRING::from(s).to_vec();
            self.dwrite.CreateTextLayout(&text, &format, max, 1000.0)
        }
    }

    pub fn width(&self, s: &str, size: f32, weight: i32) -> Result<f32> {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { self.text(s, size, weight, 10000.0)?.GetMetrics(&mut m)? };
        Ok(m.width.ceil())
    }

    /// One of Windows' own symbols, in the middle of `r`.
    pub fn glyph(&self, c: &ID2D1DeviceContext, s: &str, size: f32, r: D2D_RECT_F, ink: D2D1_COLOR_F, win11: bool) -> Result<()> {
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                if win11 { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") },
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let text: Vec<u16> = s.encode_utf16().collect();
            let layout = self.dwrite.CreateTextLayout(&text, &format, r.right - r.left, r.bottom - r.top)?;
            let rt: ID2D1RenderTarget = c.cast()?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = c.CreateSolidColorBrush(&ink, None)?;
            rt.DrawTextLayout(Vector2 { X: r.left, Y: r.top }, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        Ok(())
    }

    /// A line drawing, `r` wide and high.
    pub fn symbol(&self, c: &ID2D1DeviceContext, d: symbols::Drawing, r: D2D_RECT_F, ink: D2D1_COLOR_F) -> Result<()> {
        use symbols::{Ink, Step};
        let u = (r.right - r.left) / 16.0;
        let at = |x: f32, y: f32| Vector2 { X: r.left + x * u, Y: r.top + y * u };
        unsafe {
            let brush = c.CreateSolidColorBrush(&ink, None)?;
            let round = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                ..Default::default()
            };
            let factory: ID2D1Factory = self.factory.cast()?;
            let round = factory.CreateStrokeStyle(&round, None)?;
            for (how, path) in d {
                let shape = factory.CreatePathGeometry()?;
                let sink = shape.Open()?;
                sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
                let begin = if *how == Ink::Fill { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
                let mut open = false;
                for step in symbols::steps(path) {
                    match step {
                        Step::Move(x, y) => {
                            if std::mem::replace(&mut open, true) {
                                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            }
                            sink.BeginFigure(at(x, y), begin);
                        }
                        Step::Line(x, y) => sink.AddLine(at(x, y)),
                        Step::Arc(radius, long, clockwise, x, y) => sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: at(x, y),
                            size: D2D_SIZE_F { width: radius * u, height: radius * u },
                            rotationAngle: 0.0,
                            sweepDirection: if clockwise { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                            arcSize: if long { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                        }),
                        Step::Close => {
                            open = false;
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        }
                    }
                }
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                sink.Close()?;
                match how {
                    Ink::Fill => c.FillGeometry(&shape, &brush, None),
                    Ink::Line(w) => c.DrawGeometry(&shape, &brush, w * u, &round),
                }
            }
        }
        Ok(())
    }

    fn centred(&self, c: &ID2D1DeviceContext, s: &str, size: f32, weight: i32, r: D2D_RECT_F, ink: D2D1_COLOR_F) -> Result<()> {
        unsafe {
            let layout = self.text(s, size, weight, 1000.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            let at = Vector2 {
                X: (r.left + r.right - m.width) / 2.0,
                Y: (r.top + r.bottom - m.height) / 2.0,
            };
            let rt: ID2D1RenderTarget = c.cast()?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.DrawTextLayout(at, &layout, &c.CreateSolidColorBrush(&ink, None)?, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        Ok(())
    }

    /// Paints the bubble and returns its size.
    pub fn set_label(&self, s: &str, scale: f32, p: &Palette) -> Result<(f32, f32)> {
        let layout = self.text(s, 13.0 * scale, 400, 320.0 * scale)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut m)? };
        let (pad_x, height, arrow) = (11.0 * scale, (26.0 * scale).round(), 6.0 * scale);
        let margin = 8.0 * scale;
        let body = rect(margin, margin, (m.width + pad_x * 2.0).ceil(), height);
        let (w, h) = (body.right + margin, body.bottom + arrow + margin);
        let brush = self.paint(w, h, |c| unsafe {
            for i in 0..4 {
                let b = c.CreateSolidColorBrush(&rgba(0, 0, 0, 0.035), None)?;
                let mut s = grow(body, (4 - i) as f32 * 1.3 * scale);
                s.top += 2.0 * scale;
                s.bottom += 2.0 * scale;
                c.FillRoundedRectangle(&rounded(s, 9.0 * scale), &b);
            }
            let (back, ink) = if p.dark {
                (rgba(52, 52, 56, 1.0), rgba(255, 255, 255, 0.95))
            } else {
                (rgba(246, 246, 248, 1.0), rgba(0, 0, 0, 0.88))
            };
            let b = c.CreateSolidColorBrush(&back, None)?;
            c.FillRoundedRectangle(&rounded(body, 7.0 * scale), &b);
            let tip = self.factory.CreatePathGeometry()?;
            let sink = tip.Open()?;
            let mid = (body.left + body.right) / 2.0;
            sink.BeginFigure(Vector2 { X: mid - arrow * 1.2, Y: body.bottom - 0.5 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(Vector2 { X: mid, Y: body.bottom + arrow });
            sink.AddLine(Vector2 { X: mid + arrow * 1.2, Y: body.bottom - 0.5 });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            c.FillGeometry(&tip, &b, None);
            let rt: ID2D1RenderTarget = c.cast()?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let at = Vector2 { X: body.left + pad_x, Y: body.top + (height - m.height) / 2.0 };
            rt.DrawTextLayout(at, &layout, &c.CreateSolidColorBrush(&ink, None)?, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            Ok(())
        })?;
        self.label.SetBrush(&brush)?;
        self.label.SetSize(Vector2 { X: w.ceil(), Y: h.ceil() })?;
        self.label.SetIsVisible(true)?;
        Ok((w, h - margin))
    }

    pub fn place_label(&self, x: f32, y: f32) -> Result<()> {
        self.label.SetOffset(Vector3 { X: x.round(), Y: y.round(), Z: 0.0 })
    }

    // ---- Panels ------------------------------------------------------------------

    pub fn panel(&self, hwnd: HWND) -> Result<Panel> {
        let c = &self.compositor;
        let target = target(c, hwnd)?;
        let root = c.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let (back, face) = (c.CreateSpriteVisual()?, c.CreateSpriteVisual()?);
        let outline = c.CreateRoundedRectangleGeometry()?;
        back.SetClip(&c.CreateGeometricClipWithGeometry(&outline)?)?;
        root.Children()?.InsertAtTop(&back)?;
        let pane = self.lens.as_ref().map(|l| Pane::new(&l.backdrop)).transpose()?;
        if let Some(p) = &pane {
            root.Children()?.InsertAtTop(&p.visual)?;
        }
        root.Children()?.InsertAtTop(&face)?;
        Ok(Panel { root, back, outline, face, pane, place: Default::default(), shape: Default::default(), _target: target })
    }

    /// Its glass has to know where on the screen it is.
    pub fn put_panel(&self, p: &Panel, at: &RECT) {
        p.place.set((at.left as f32, at.top as f32));
    }

    /// `w` by `h` with the margin; `draw` gets the inks for text and for detail.
    fn fill_panel(
        &self,
        p: &Panel,
        (w, h): (f32, f32),
        scale: f32,
        look: &Palette,
        draw: impl FnOnce(&ID2D1DeviceContext, D2D1_COLOR_F, D2D1_COLOR_F) -> Result<()>,
    ) -> Result<()> {
        let m = PANEL_MARGIN * scale;
        let liquid = look.look == Background::Liquid;
        let radius = if liquid { 20.0 } else { 14.0 } * scale;
        let body = rect(m, m, w - m * 2.0, h - m * 2.0);
        let face = self.paint(w, h, |c| unsafe {
            for i in 0..8 {
                let t = i as f32 / 8.0;
                let mut r = grow(body, m * 0.8 * (1.0 - t));
                r.top += 2.0 * scale;
                r.bottom += 2.0 * scale;
                let b = c.CreateSolidColorBrush(&rgba(0, 0, 0, 0.008 + 0.014 * t), None)?;
                c.FillRoundedRectangle(&rounded(r, radius + m * 0.8 * (1.0 - t)), &b);
            }
            if liquid {
                self.draw_glass(c, body, radius, scale, look, if look.dark { 0.62 } else { 0.58 })?;
            }
            let (shade, alpha) = look.tint();
            // Text has to be readable over anything, so less shows through.
            let tint = rgba(shade[0], shade[1], shade[2], alpha.max(0.62));
            if !liquid {
                c.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
                c.FillRoundedRectangle(&rounded(body, radius), &c.CreateSolidColorBrush(&tint, None)?);
                c.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
                let px = scale.max(1.0).floor();
                let rim = c.CreateSolidColorBrush(&rgba(255, 255, 255, if look.dark { 0.18 } else { 0.55 }), None)?;
                c.DrawRoundedRectangle(&rounded(grow(body, -px * 0.5), radius - px * 0.5), &rim, px, None);
            }
            let level = if look.dark { 255 } else { 0 };
            draw(c, rgba(level, level, level, 0.88), rgba(level, level, level, if look.dark { 0.14 } else { 0.08 }))
        })?;
        p.face.SetBrush(&face)?;
        p.face.SetSize(Vector2 { X: w.ceil(), Y: h.ceil() })?;
        if let (Some(l), Some(pane)) = (&self.lens, &p.pane) {
            let (x, y) = p.place.get();
            pane.visual.SetIsVisible(look.is_pane())?;
            let (bw, bh) = (body.right - body.left, body.bottom - body.top);
            let shape = (bw.min(bh), radius, scale, liquid);
            if look.is_pane() && p.shape.get() != shape {
                self.cut(pane, shape.0, radius, scale, !liquid)?;
                p.shape.set(shape);
            }
            pane.place(&l.backdrop, (m, m), (x + m, y + m), (bw, bh), scale)?;
        }
        if look.blur && !look.is_pane() && look.look != Background::None {
            p.back.SetBrush(&self.compositor.CreateHostBackdropBrush()?)?;
        } else {
            p.back.SetBrush(None::<&CompositionBrush>)?;
        }
        let size = Vector2 { X: body.right - body.left, Y: body.bottom - body.top };
        p.back.SetOffset(Vector3 { X: m, Y: m, Z: 0.0 })?;
        p.back.SetSize(size)?;
        p.outline.SetSize(size)?;
        p.outline.SetCornerRadius(Vector2 { X: radius, Y: radius })?;
        p.root.SetSize(Vector2 { X: w.ceil(), Y: h.ceil() })
    }

    /// The frame around an app's windows. Windows itself paints the pictures.
    pub fn show_windows(
        &self,
        p: &Panel,
        size: (f32, f32),
        scale: f32,
        look: &Palette,
        cells: &[Cell],
        over: Option<usize>,
    ) -> Result<()> {
        self.fill_panel(p, size, scale, look, |c, ink, detail| {
            for (i, cell) in cells.iter().enumerate() {
                let over = over == Some(i);
                let (r, k) = (&cell.close, &cell.all);
                unsafe {
                    let brush = c.CreateSolidColorBrush(&detail, None)?;
                    c.FillRoundedRectangle(&rounded(cell.picture, 4.0 * scale), &brush);
                    if over {
                        c.FillRoundedRectangle(&rounded(cell.all, 8.0 * scale), &brush);
                        let red = c.CreateSolidColorBrush(&rgba(255, 95, 87, 1.0), None)?;
                        let mid = Vector2 { X: (r.left + r.right) / 2.0, Y: (r.top + r.bottom) / 2.0 };
                        let d = 6.5 * scale;
                        c.FillEllipse(&D2D1_ELLIPSE { point: mid, radiusX: d, radiusY: d }, &red);
                        let (x, dark) = (2.4 * scale, c.CreateSolidColorBrush(&rgba(76, 0, 2, 1.0), None)?);
                        let at = |dx: f32, dy: f32| Vector2 { X: mid.X + dx * x, Y: mid.Y + dy * x };
                        c.DrawLine(at(-1.0, -1.0), at(1.0, 1.0), &dark, 1.3 * scale, None);
                        c.DrawLine(at(-1.0, 1.0), at(1.0, -1.0), &dark, 1.3 * scale, None);
                    }
                }
                let end = if over { r.left - 4.0 * scale } else { cell.picture.right };
                let row = rect(cell.picture.left, k.top, end - cell.picture.left, cell.picture.top - k.top);
                self.line(c, &cell.title, 12.0 * scale, 400, row, ink, 0.0)?;
            }
            Ok(())
        })
    }

    /// Today and the days after it. `rows`: day, sky, low, high.
    pub fn show_forecast(
        &self,
        p: &Panel,
        size: (f32, f32),
        scale: f32,
        look: &Palette,
        head: [&str; 3],
        rows: &[(String, Image, String, String)],
    ) -> Result<()> {
        self.fill_panel(p, size, scale, look, |c, ink, detail| {
            let m = PANEL_MARGIN * scale;
            let (left, right) = (m + 16.0 * scale, size.0 - m - 16.0 * scale);
            let row = |y: f32, h: f32| rect(left, m + y * scale, right - left, h * scale);
            let faint = D2D1_COLOR_F { a: 0.6, ..ink };
            let [place, now, words] = head;
            self.line(c, place, 13.0 * scale, 600, row(12.0, 20.0), ink, 0.0)?;
            self.line(c, now, 38.0 * scale, 300, row(30.0, 50.0), ink, 0.0)?;
            self.line(c, words, 12.0 * scale, 400, row(80.0, 18.0), faint, 0.0)?;
            for (i, (day, sky, low, high)) in rows.iter().enumerate() {
                let r = row(108.0 + 26.0 * i as f32, 26.0);
                unsafe {
                    let b = c.CreateSolidColorBrush(&detail, None)?;
                    c.FillRectangle(&rect(left, r.top, right - left, scale.max(1.0).floor()), &b);
                    let side = 26.0 * scale;
                    let to = rect(left + 78.0 * scale, r.top, side, side);
                    let bmp = self.bitmap(c, sky)?;
                    c.DrawBitmap(&bmp, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                }
                self.line(c, day, 12.0 * scale, 400, r, ink, 0.0)?;
                let first = D2D_RECT_F { right: right - 40.0 * scale, ..r };
                self.line(c, low, 12.0 * scale, 400, first, faint, 1.0)?;
                self.line(c, high, 12.0 * scale, 600, r, ink, 1.0)?;
            }
            Ok(())
        })
    }

    /// One line of text, cut short with dots. `side`: 0 for left, 1 for right.
    #[allow(clippy::too_many_arguments)]
    pub fn line(
        &self,
        c: &ID2D1DeviceContext,
        s: &str,
        size: f32,
        weight: i32,
        r: D2D_RECT_F,
        ink: D2D1_COLOR_F,
        side: f32,
    ) -> Result<()> {
        unsafe {
            let layout = self.text(s, size, weight, (r.right - r.left).max(1.0))?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            let at = Vector2 {
                X: r.left + (r.right - r.left - m.width) * side,
                Y: (r.top + r.bottom - m.height) / 2.0,
            };
            let rt: ID2D1RenderTarget = c.cast()?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.DrawTextLayout(at, &layout, &c.CreateSolidColorBrush(&ink, None)?, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        Ok(())
    }

    pub fn hide_label(&self) -> Result<()> {
        self.label.SetIsVisible(false)
    }
}
