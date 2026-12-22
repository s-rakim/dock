//! Drawing. Every icon is painted once into a texture and from then on only moved
//! and scaled by the compositor, so a frame costs a handful of property writes.

use crate::pixels::{Image, Look};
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
        ViewManagement::UISettings,
    },
};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

/// Room around a tile inside its texture for the shadow, relative to the tile.
const MARGIN: f32 = 0.1;

pub enum Art {
    Icon { image: Image, look: Look },
    /// No tile: the picture as it is.
    Bare(Image),
    Launchpad,
    Controls,
    Calendar { month: String, day: String },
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

    pub fn set_art(&self, s: &mut Sprite, art: &Art, rest: f32, zoomed: f32, tiles: bool) -> Result<()> {
        let make = |tile: f32| {
            let full = tile * (1.0 + MARGIN * 2.0);
            self.paint(full, full, |c| self.draw_art(c, art, rect(tile * MARGIN, tile * MARGIN, tile, tile), tiles))
        };
        s.brushes = Some([make(rest)?, make(zoomed)?]);
        s.zoomed = false;
        s.visual.SetBrush(&s.brushes.as_ref().unwrap()[0])?;
        match &self.dot_brush {
            Some(b) => s.dot.SetBrush(b),
            None => Ok(()),
        }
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

    /// Apple-style squircle: a superellipse rather than arcs on a square.
    fn squircle(&self, r: D2D_RECT_F) -> Result<ID2D1PathGeometry1> {
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
            let (rx, ry) = ((r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0);
            let pts: Vec<Vector2> = (0..180)
                .map(|i| {
                    let (s, c) = (i as f32 * std::f32::consts::TAU / 180.0).sin_cos();
                    let bend = |v: f32| v.signum() * v.abs().powf(2.0 / 5.0);
                    Vector2 { X: cx + rx * bend(c), Y: cy + ry * bend(s) }
                })
                .collect();
            sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&pts[1..]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(g)
        }
    }

    fn gradient(
        &self,
        c: &ID2D1DeviceContext,
        r: D2D_RECT_F,
        top: D2D1_COLOR_F,
        bottom: D2D1_COLOR_F,
    ) -> Result<ID2D1LinearGradientBrush> {
        unsafe {
            let rt: ID2D1RenderTarget = c.cast()?;
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: top },
                D2D1_GRADIENT_STOP { position: 1.0, color: bottom },
            ];
            let stops = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: r.left, Y: r.top },
                endPoint: Vector2 { X: r.left, Y: r.bottom },
            };
            rt.CreateLinearGradientBrush(&line, None, &stops)
        }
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

    fn picture(&self, c: &ID2D1DeviceContext, img: &Image, space: D2D_RECT_F) -> Result<()> {
        let (w, h) = (space.right - space.left, space.bottom - space.top);
        let k = (w / img.width as f32).min(h / img.height as f32);
        let (iw, ih) = (img.width as f32 * k, img.height as f32 * k);
        let to = rect(space.left + (w - iw) / 2.0, space.top + (h - ih) / 2.0, iw, ih);
        let bmp = self.bitmap(c, img)?;
        unsafe { c.DrawBitmap(&bmp, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
        Ok(())
    }

    fn plate(&self, c: &ID2D1DeviceContext, r: D2D_RECT_F, top: D2D1_COLOR_F, bottom: D2D1_COLOR_F) -> Result<()> {
        let tile = r.right - r.left;
        unsafe {
            self.tile_shadow(c, r)?;
            let shape = self.squircle(r)?;
            c.FillGeometry(&shape, &self.gradient(c, r, top, bottom)?, None);
            let rim = c.CreateSolidColorBrush(&rgba(0, 0, 0, 0.1), None)?;
            c.DrawGeometry(&shape, &rim, (tile / 110.0).max(0.5), None);
        }
        Ok(())
    }

    fn tile_shadow(&self, c: &ID2D1DeviceContext, r: D2D_RECT_F) -> Result<()> {
        let tile = r.right - r.left;
        for i in 0..5 {
            let mut s = grow(r, tile * 0.05 * (1.0 - i as f32 / 5.0) - tile * 0.01);
            s.top += tile * 0.03;
            s.bottom += tile * 0.03;
            unsafe {
                let b = c.CreateSolidColorBrush(&rgba(0, 0, 0, 0.05), None)?;
                c.FillGeometry(&self.squircle(s)?, &b, None);
            }
        }
        Ok(())
    }

    fn draw_art(&self, c: &ID2D1DeviceContext, art: &Art, r: D2D_RECT_F, tiles: bool) -> Result<()> {
        let t = r.right - r.left;
        let white = (rgba(255, 255, 255, 1.0), rgba(238, 239, 243, 1.0));
        let part = |x: f32, y: f32, w: f32, h: f32| rect(r.left + x * t, r.top + y * t, w * t, h * t);
        unsafe {
            let fill = |r: D2D_RECT_F, radius: f32, col: D2D1_COLOR_F| -> Result<()> {
                let b = c.CreateSolidColorBrush(&col, None)?;
                c.FillRoundedRectangle(&rounded(r, radius * t), &b);
                Ok(())
            };
            match art {
                Art::Bare(img) => self.picture(c, img, r)?,
                Art::Icon { image, .. } if !tiles => self.picture(c, image, r)?,
                Art::Icon { image, look: Look::Full } => {
                    self.tile_shadow(c, r)?;
                    let bmp = self.bitmap(c, image)?;
                    let k = (t / image.width as f32, t / image.height as f32);
                    let brush = c.CreateBitmapBrush(
                        &bmp,
                        Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 {
                            extendModeX: D2D1_EXTEND_MODE_CLAMP,
                            extendModeY: D2D1_EXTEND_MODE_CLAMP,
                            interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                        }),
                        None,
                    )?;
                    brush.SetTransform(&Matrix3x2 { M11: k.0, M12: 0.0, M21: 0.0, M22: k.1, M31: r.left, M32: r.top });
                    c.FillGeometry(&self.squircle(r)?, &brush, None);
                }
                Art::Icon { image, look: Look::Plate { dark } } => {
                    let (top, bottom) = if *dark { (rgba(74, 75, 82, 1.0), rgba(40, 41, 46, 1.0)) } else { white };
                    self.plate(c, r, top, bottom)?;
                    self.picture(c, image, part(0.14, 0.14, 0.72, 0.72))?;
                }
                Art::Launchpad => {
                    self.plate(c, r, white.0, rgba(214, 218, 228, 1.0))?;
                    let colours = [
                        (255, 95, 87), (255, 159, 10), (255, 214, 10),
                        (52, 199, 89), (90, 200, 250), (10, 132, 255),
                        (94, 92, 230), (191, 90, 242), (255, 55, 95),
                    ];
                    for (i, (cr, cg, cb)) in colours.into_iter().enumerate() {
                        let (x, y) = ((i % 3) as f32, (i / 3) as f32);
                        fill(part(0.2 + x * 0.22, 0.2 + y * 0.22, 0.16, 0.16), 0.045, rgba(cr, cg, cb, 1.0))?;
                    }
                }
                Art::Controls => {
                    self.plate(c, r, rgba(142, 146, 156, 1.0), rgba(88, 91, 101, 1.0))?;
                    for (y, on) in [(0.24, true), (0.54, false)] {
                        fill(part(0.2, y, 0.6, 0.22), 0.11, rgba(255, 255, 255, if on { 1.0 } else { 0.38 }))?;
                        let knob = if on { rgba(96, 99, 109, 1.0) } else { rgba(255, 255, 255, 1.0) };
                        fill(part(if on { 0.61 } else { 0.23 }, y + 0.03, 0.16, 0.16), 0.08, knob)?;
                    }
                }
                Art::Calendar { month, day } => {
                    self.plate(c, r, white.0, white.1)?;
                    self.centred(c, month, t * 0.19, 700, part(0.0, 0.1, 1.0, 0.24), rgba(255, 59, 48, 1.0))?;
                    self.centred(c, day, t * 0.54, 300, part(0.0, 0.27, 1.0, 0.66), rgba(28, 28, 30, 1.0))?;
                }
            }
        }
        Ok(())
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

    pub fn hide_label(&self) -> Result<()> {
        self.label.SetIsVisible(false)
    }
}
