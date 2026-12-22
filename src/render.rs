//! Drawing. Every icon is painted once into a texture and from then on only moved
//! and scaled by the compositor, so a frame costs a handful of property writes.

use crate::{
    art::Painted,
    pixels::Image,
    tiles::MARGIN,
};
use std::mem::ManuallyDrop;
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
            DirectWrite::*,
            Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice},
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
}

impl Palette {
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
}

pub struct Renderer {
    compositor: Compositor,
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
    _target: DesktopWindowTarget,
    _queue: DispatcherQueueController,
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

fn rounded(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }
}

fn grow(r: D2D_RECT_F, by: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

fn d3d_device() -> Result<ID3D11Device> {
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

impl Renderer {
    pub fn new(hwnd: HWND) -> Result<Self> {
        unsafe {
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?;
            let compositor = Compositor::new()?;
            let target = compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true)?;

            let d3d = d3d_device()?;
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
            self.d3d = d3d_device()?;
            let d2d = self.factory.CreateDevice(&self.d3d.cast::<IDXGIDevice>()?)?;
            self.graphics.cast::<ICompositionGraphicsDeviceInterop>()?.SetRenderingDevice(&d2d)?;
            Ok(true)
        }
    }

    fn paint(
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
        let radius = height * 0.33;
        let margin = (22.0 * scale).round();
        let edge = margin + radius.ceil() + 2.0;
        let (w, h) = (edge * 2.0 + 4.0, height + margin * 2.0);
        let px = scale.max(1.0).floor();
        let brush = self.paint(w, h, |c| unsafe {
            let body = rect(margin, margin, w - margin * 2.0, height);
            for i in 0..12 {
                let t = i as f32 / 12.0;
                let mut r = grow(body, margin * 0.8 * (1.0 - t));
                r.top += 4.0 * scale;
                r.bottom += 3.0 * scale;
                let b = c.CreateSolidColorBrush(&rgba(0, 0, 0, 0.004 + 0.012 * t), None)?;
                c.FillRoundedRectangle(&rounded(r, radius + margin * 0.8 * (1.0 - t)), &b);
            }
            // Punch the shadow out from under the glass, then tint it.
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
        if p.blur {
            self.backdrop.SetBrush(&self.compositor.CreateHostBackdropBrush()?)?;
        } else {
            self.backdrop.SetBrush(None::<&CompositionBrush>)?;
        }

        let d = (4.0 * scale).round();
        let ink = if p.dark { rgba(255, 255, 255, 0.85) } else { rgba(20, 20, 24, 0.75) };
        self.dot_brush = Some(self.paint(d, d, |c| unsafe {
            let b = c.CreateSolidColorBrush(&ink, None)?;
            let center = Vector2 { X: d / 2.0, Y: d / 2.0 };
            c.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: d / 2.0, radiusY: d / 2.0 }, &b);
            Ok(())
        })?);
        self.line.SetColor(if p.dark {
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
        s.zoomed = false;
        s.visual.SetBrush(&s.brushes.as_ref().unwrap()[0])?;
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

    fn bitmap(&self, c: &ID2D1DeviceContext, img: &Image) -> Result<ID2D1Bitmap1> {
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
        let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true)? };
        let root = c.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let (back, face) = (c.CreateSpriteVisual()?, c.CreateSpriteVisual()?);
        let outline = c.CreateRoundedRectangleGeometry()?;
        back.SetClip(&c.CreateGeometricClipWithGeometry(&outline)?)?;
        root.Children()?.InsertAtTop(&back)?;
        root.Children()?.InsertAtTop(&face)?;
        Ok(Panel { root, back, outline, face, _target: target })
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
        let (radius, body) = (14.0 * scale, rect(m, m, w - m * 2.0, h - m * 2.0));
        let face = self.paint(w, h, |c| unsafe {
            for i in 0..8 {
                let t = i as f32 / 8.0;
                let mut r = grow(body, m * 0.8 * (1.0 - t));
                r.top += 2.0 * scale;
                r.bottom += 2.0 * scale;
                let b = c.CreateSolidColorBrush(&rgba(0, 0, 0, 0.008 + 0.014 * t), None)?;
                c.FillRoundedRectangle(&rounded(r, radius + m * 0.8 * (1.0 - t)), &b);
            }
            let (shade, alpha) = look.tint();
            // Text has to be readable over anything, so less shows through.
            let tint = rgba(shade[0], shade[1], shade[2], alpha.max(0.62));
            c.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            c.FillRoundedRectangle(&rounded(body, radius), &c.CreateSolidColorBrush(&tint, None)?);
            c.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            let px = scale.max(1.0).floor();
            let rim = c.CreateSolidColorBrush(&rgba(255, 255, 255, if look.dark { 0.18 } else { 0.55 }), None)?;
            c.DrawRoundedRectangle(&rounded(grow(body, -px * 0.5), radius - px * 0.5), &rim, px, None);
            let level = if look.dark { 255 } else { 0 };
            draw(c, rgba(level, level, level, 0.88), rgba(level, level, level, if look.dark { 0.14 } else { 0.08 }))
        })?;
        p.face.SetBrush(&face)?;
        p.face.SetSize(Vector2 { X: w.ceil(), Y: h.ceil() })?;
        if look.blur {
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
    fn line(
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
