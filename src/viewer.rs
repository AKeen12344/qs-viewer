//! The iced viewer.
//!
//! [`Viewer`] is an ordinary iced *component*: it owns its state, handles its
//! own [`Message`]s in [`Viewer::update`] (returning a [`Task`]) and draws
//! itself in [`Viewer::view`]. A host application embeds it by holding a
//! `Viewer` in its own state, wrapping the messages, and forwarding them:
//!
//! ```ignore
//! enum HostMessage { Viewer(qs_viewer::viewer::Message), /* … */ }
//!
//! fn update(host: &mut Host, msg: HostMessage) -> Task<HostMessage> {
//!     match msg {
//!         HostMessage::Viewer(m) => host.viewer.update(m).map(HostMessage::Viewer),
//!     }
//! }
//! fn view(host: &Host) -> Element<'_, HostMessage> {
//!     host.viewer.view().map(HostMessage::Viewer)
//! }
//! fn subscription(_: &Host) -> Subscription<HostMessage> {
//!     Viewer::subscription().map(HostMessage::Viewer)   // drag-and-drop and shortcuts
//! }
//! ```
//!
//! A host that wants its own toolbar can use [`Viewer::canvas`] (only the
//! drawing surface) together with [`Viewer::open`], [`Viewer::load_bytes`],
//! [`Viewer::export_svg`] and [`Viewer::export_png`].

use std::cell::Cell;
use std::fmt;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use iced::widget::canvas::{
    self, Cache, Canvas, Fill, Frame, Geometry, LineCap, LineDash, LineJoin, Path, Stroke,
};
use iced::widget::image::Handle;
use iced::widget::{
    button, checkbox, column, container, pick_list, row, scrollable, space, text, tooltip,
};
use iced::{
    event, keyboard, mouse, window, Color, Element, Event, Length, Point, Radians, Rectangle, Size,
    Subscription, Task,
};

use crate::font::Font;
use crate::geom::{Bounds, Pt};
use crate::model::Document;
use crate::scene::{Prim, Scene, SceneKind, Seg};
use crate::svg::{to_svg, ExportOptions};
use crate::theme::{Rgba, Theme};

/// Screen pixels per scene unit are kept within this range.
const ZOOM_RANGE: (f64, f64) = (0.002, 8.0);
/// Space around the drawing when fitting it to the window, in pixels.
const FIT_PADDING: f64 = 24.0;
/// Text smaller than this many pixels (em) is not drawn: it would be mush.
const MIN_TEXT_EM_PX: f64 = 3.0;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// What part of the drawing is shown: `zoom` screen pixels per scene unit, with
/// the scene point `center` in the middle of the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f64,
    pub center: Pt,
}

impl View {
    /// The view that shows all of `bounds` in a canvas of `size`.
    pub fn fit(bounds: &Bounds, size: Size) -> View {
        let w = (size.width as f64 - 2.0 * FIT_PADDING).max(10.0);
        let h = (size.height as f64 - 2.0 * FIT_PADDING).max(10.0);
        let zoom = (w / bounds.width().max(1.0)).min(h / bounds.height().max(1.0));
        View {
            zoom: zoom.clamp(ZOOM_RANGE.0, ZOOM_RANGE.1),
            center: bounds.center(),
        }
    }

    fn zoomed_about(&self, factor: f64, anchor: Point, size: Size) -> View {
        let zoom = (self.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        let off = Pt::new(
            anchor.x as f64 - size.width as f64 / 2.0,
            anchor.y as f64 - size.height as f64 / 2.0,
        );
        // keep the scene point under `anchor` where it is
        let under = self.center + off * (1.0 / self.zoom);
        View {
            zoom,
            center: under - off * (1.0 / zoom),
        }
    }
}

/// Export resolution, in pixels per inch at the reference’s 1000 units per inch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dpi(pub u32);

impl fmt::Display for Dpi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} dpi", self.0)
    }
}

const DPI_CHOICES: [Dpi; 5] = [Dpi(100), Dpi(150), Dpi(300), Dpi(600), Dpi(1200)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Svg,
    Png,
}

impl ExportFormat {
    fn extension(self) -> &'static str {
        match self {
            ExportFormat::Svg => "svg",
            ExportFormat::Png => "png",
        }
    }
}

/// Messages of the viewer. Most are internal plumbing; hosts normally only
/// wrap and forward them, or send [`Message::Open`] to load a file.
#[derive(Clone, Debug)]
pub enum Message {
    /// Show the native “open” dialog.
    OpenDialog,
    /// Load this file (the dialog result, a dropped file, or sent by the host).
    Open(PathBuf),
    /// Result of a background load.
    Loaded(Result<Arc<Loaded>, String>),
    /// Show the native “save” dialog for an export.
    ExportDialog(ExportFormat),
    ExportTo(ExportFormat, PathBuf),
    Exported(Result<PathBuf, String>),
    SetView(View),
    ZoomIn,
    ZoomOut,
    Fit,
    SetDpi(Dpi),
    SetTransparent(bool),
    ToggleWarnings,
    /// Does nothing (dialog cancelled).
    Ignore,
}

/// A file that has been read, parsed and turned into a drawing.
pub struct Loaded {
    pub path: Option<PathBuf>,
    pub name: String,
    pub document: Document,
    pub scene: Scene,
    handles: Vec<Handle>,
}

impl fmt::Debug for Loaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loaded")
            .field("name", &self.name)
            .field("prims", &self.scene.prims.len())
            .finish()
    }
}

impl Loaded {
    /// Parses `bytes` and builds the drawing.
    pub fn from_bytes(
        name: impl Into<String>,
        path: Option<PathBuf>,
        bytes: &[u8],
        theme: &Theme,
    ) -> Result<Loaded, String> {
        let document = crate::parse::parse(bytes).map_err(|e| e.to_string())?;
        let scene = Scene::build(&document, theme);
        let handles = scene
            .images
            .iter()
            .map(|i| Handle::from_rgba(i.width, i.height, i.rgba.clone()))
            .collect();
        Ok(Loaded {
            path,
            name: name.into(),
            document,
            scene,
            handles,
        })
    }
}

#[derive(Clone, Debug)]
enum Status {
    Ready,
    Loading(String),
    Info(String),
    Error(String),
}

// ---------------------------------------------------------------------------
// The component
// ---------------------------------------------------------------------------

pub struct Viewer {
    theme: Theme,
    loaded: Option<Arc<Loaded>>,
    /// `None` shows the whole drawing, whatever the window size.
    view: Option<View>,
    /// The view last drawn (so toolbar zooming works while fitting).
    measured: Cell<Option<View>>,
    cache: Cache,
    status: Status,
    dpi: Dpi,
    transparent: bool,
    show_warnings: bool,
    last_dir: Option<PathBuf>,
}

impl Default for Viewer {
    fn default() -> Self {
        Viewer::new()
    }
}

impl Viewer {
    pub fn new() -> Self {
        Viewer::with_theme(Theme::default())
    }

    /// A viewer that draws with the given colours.
    pub fn with_theme(theme: Theme) -> Self {
        Viewer {
            theme,
            loaded: None,
            view: None,
            measured: Cell::new(None),
            cache: Cache::new(),
            status: Status::Ready,
            dpi: Dpi(300),
            transparent: false,
            show_warnings: false,
            last_dir: None,
        }
    }

    /// Loads a file in the background. Send the returned task to the runtime.
    pub fn open(&mut self, path: impl Into<PathBuf>) -> Task<Message> {
        self.update(Message::Open(path.into()))
    }

    /// Loads already-read bytes (for hosts that get files from elsewhere).
    pub fn load_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let loaded = Loaded::from_bytes(name, None, bytes, &self.theme)?;
        self.set_loaded(Arc::new(loaded));
        Ok(())
    }

    /// The drawing, if a file is loaded.
    pub fn scene(&self) -> Option<&Scene> {
        self.loaded.as_ref().map(|l| &l.scene)
    }

    /// The parsed file, if one is loaded.
    pub fn document(&self) -> Option<&Document> {
        self.loaded.as_ref().map(|l| &l.document)
    }

    /// The loaded file’s name, if any.
    pub fn file_name(&self) -> Option<&str> {
        self.loaded.as_ref().map(|l| l.name.as_str())
    }

    /// Export options the toolbar currently describes.
    pub fn export_options(&self) -> ExportOptions {
        ExportOptions {
            dpi: self.dpi.0 as f64,
            transparent: self.transparent,
            ..ExportOptions::default()
        }
    }

    /// The loaded drawing as SVG text.
    pub fn export_svg(&self) -> Option<String> {
        self.scene().map(|s| to_svg(s, &self.export_options()))
    }

    /// The loaded drawing as PNG bytes.
    #[cfg(feature = "png")]
    pub fn export_png(&self) -> Option<Result<Vec<u8>, crate::raster::RasterError>> {
        self.scene()
            .map(|s| crate::raster::to_png(s, &self.export_options()))
    }

    /// A suitable window title.
    pub fn title(&self) -> String {
        match &self.loaded {
            Some(l) => format!("{} – QSpice viewer", l.name),
            None => "QSpice viewer".to_owned(),
        }
    }

    /// File drops and keyboard shortcuts (Ctrl+O, Ctrl+S, Ctrl+Shift+S, +, −, 0).
    pub fn subscription() -> Subscription<Message> {
        event::listen_with(handle_event)
    }

    fn set_loaded(&mut self, loaded: Arc<Loaded>) {
        if let Some(dir) = loaded.path.as_ref().and_then(|p| p.parent()) {
            self.last_dir = Some(dir.to_path_buf());
        }
        let warnings = loaded.scene.warnings.len();
        self.status = if warnings == 0 {
            Status::Ready
        } else {
            Status::Info(format!(
                "{} warning{}",
                warnings,
                if warnings == 1 { "" } else { "s" }
            ))
        };
        self.loaded = Some(loaded);
        self.view = None;
        self.cache.clear();
    }

    fn effective_view(&self, size: Size) -> Option<View> {
        let scene = self.scene()?;
        Some(self.view.unwrap_or_else(|| View::fit(&scene.bounds, size)))
    }

    fn zoom_by(&mut self, factor: f64) {
        if let Some(v) = self.view.or(self.measured.get()) {
            // zooming about the middle of the canvas
            self.view = Some(View {
                zoom: (v.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1),
                ..v
            });
            self.cache.clear();
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenDialog => {
                let dir = self.last_dir.clone();
                Task::perform(pick_open(dir), |p| p.map_or(Message::Ignore, Message::Open))
            }
            Message::Open(path) => {
                self.status = Status::Loading(path.display().to_string());
                let theme = self.theme.clone();
                Task::perform(load_file(path, theme), Message::Loaded)
            }
            Message::Loaded(Ok(loaded)) => {
                self.set_loaded(loaded);
                Task::none()
            }
            Message::Loaded(Err(e)) => {
                self.status = Status::Error(e);
                Task::none()
            }
            Message::ExportDialog(format) => {
                let Some(l) = &self.loaded else {
                    return Task::none();
                };
                let stem = FsPath::new(&l.name)
                    .file_stem()
                    .map_or_else(|| "schematic".into(), |s| s.to_string_lossy().into_owned());
                let suggested = format!("{stem}.{}", format.extension());
                let dir = self.last_dir.clone();
                Task::perform(pick_save(format, suggested, dir), move |p| {
                    p.map_or(Message::Ignore, |p| Message::ExportTo(format, p))
                })
            }
            Message::ExportTo(format, mut path) => {
                let Some(l) = self.loaded.clone() else {
                    return Task::none();
                };
                if path.extension().is_none() {
                    path.set_extension(format.extension());
                }
                if let Some(dir) = path.parent() {
                    self.last_dir = Some(dir.to_path_buf());
                }
                self.status = Status::Loading(format!("Writing {}", path.display()));
                let opts = self.export_options();
                Task::perform(
                    async move { export_to(&l.scene, format, &opts, path) },
                    Message::Exported,
                )
            }
            Message::Exported(Ok(path)) => {
                self.status = Status::Info(format!("Saved {}", path.display()));
                Task::none()
            }
            Message::Exported(Err(e)) => {
                self.status = Status::Error(e);
                Task::none()
            }
            Message::SetView(v) => {
                self.view = Some(v);
                self.cache.clear();
                Task::none()
            }
            Message::ZoomIn => {
                self.zoom_by(1.25);
                Task::none()
            }
            Message::ZoomOut => {
                self.zoom_by(0.8);
                Task::none()
            }
            Message::Fit => {
                self.view = None;
                self.cache.clear();
                Task::none()
            }
            Message::SetDpi(d) => {
                self.dpi = d;
                Task::none()
            }
            Message::SetTransparent(t) => {
                self.transparent = t;
                Task::none()
            }
            Message::ToggleWarnings => {
                self.show_warnings = !self.show_warnings;
                Task::none()
            }
            Message::Ignore => Task::none(),
        }
    }

    /// Only the drawing surface: pan by dragging, zoom with the mouse wheel.
    pub fn canvas(&self) -> Element<'_, Message> {
        Canvas::new(SceneCanvas { viewer: self })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// The complete viewer: toolbar, drawing and status bar.
    pub fn view(&self) -> Element<'_, Message> {
        let has_file = self.loaded.is_some();
        let tip = |label: &'static str| {
            container(text(label).size(13))
                .padding(6)
                .style(container::rounded_box)
        };

        let toolbar = row![
            tooltip(
                button("Open…").on_press(Message::OpenDialog),
                tip("Open a .qsch or .qsym file (Ctrl+O)"),
                tooltip::Position::Bottom
            ),
            tooltip(
                button("Export SVG…")
                    .on_press_maybe(has_file.then_some(Message::ExportDialog(ExportFormat::Svg))),
                tip("Ctrl+S"),
                tooltip::Position::Bottom
            ),
            tooltip(
                button("Export PNG…")
                    .on_press_maybe(has_file.then_some(Message::ExportDialog(ExportFormat::Png))),
                tip("Ctrl+Shift+S"),
                tooltip::Position::Bottom
            ),
            pick_list(&DPI_CHOICES[..], Some(self.dpi), Message::SetDpi).text_size(14),
            checkbox(self.transparent)
                .label("Transparent")
                .on_toggle(Message::SetTransparent)
                .size(16)
                .text_size(14),
            space::horizontal(),
            button("−").on_press_maybe(has_file.then_some(Message::ZoomOut)),
            button("+").on_press_maybe(has_file.then_some(Message::ZoomIn)),
            button("Fit").on_press_maybe(has_file.then_some(Message::Fit)),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center);

        let body: Element<'_, Message> = if has_file {
            self.canvas()
        } else {
            container(
                column![
                    text("No file open").size(22),
                    text(
                        "Choose Open…, press Ctrl+O, or drop a .qsch / .qsym file on this window."
                    )
                    .size(14),
                ]
                .spacing(8)
                .align_x(iced::Alignment::Center),
            )
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
        };

        let mut parts: Vec<Element<'_, Message>> = vec![];
        let (msg, is_err) = match &self.status {
            Status::Ready => (self.describe(), false),
            Status::Loading(s) => (format!("{s}…"), false),
            Status::Info(s) => (format!("{}  ·  {}", self.describe(), s), false),
            Status::Error(s) => (s.clone(), true),
        };
        let mut status = row![text(msg).size(13).style(move |t: &iced::Theme| {
            if is_err {
                text::danger(t)
            } else {
                text::default(t)
            }
        })]
        .spacing(12)
        .align_y(iced::Alignment::Center);
        status = status.push(space::horizontal());
        if let Some(l) = &self.loaded {
            let n = l.scene.warnings.len();
            if n > 0 {
                let label = if self.show_warnings {
                    "Hide warnings"
                } else {
                    "Show warnings"
                };
                status = status.push(
                    button(text(label).size(12))
                        .style(button::text)
                        .on_press(Message::ToggleWarnings),
                );
            }
            // (The fitted zoom is only measured while drawing, i.e. after this
            // row is built, so it is reported only once the user has set one.)
            let zoom = match self.view {
                Some(v) => format!("1 grid step = {:.0} px", v.zoom * 100.0),
                None => "Fit".to_owned(),
            };
            status = status.push(text(zoom).size(13));
        }

        parts.push(container(toolbar).padding(8).into());
        parts.push(
            container(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
        );
        if self.show_warnings {
            if let Some(l) = &self.loaded {
                let list = column(
                    l.scene
                        .warnings
                        .iter()
                        .map(|w| text(w.clone()).size(12).into()),
                )
                .spacing(2);
                parts.push(
                    container(scrollable(list))
                        .padding(8)
                        .max_height(140)
                        .style(container::bordered_box)
                        .width(Length::Fill)
                        .into(),
                );
            }
        }
        parts.push(container(status).padding([4, 10]).into());
        column(parts).into()
    }

    fn describe(&self) -> String {
        match &self.loaded {
            None => "Ready".into(),
            Some(l) => {
                let what = match l.scene.kind {
                    SceneKind::Schematic => "Schematic".to_owned(),
                    SceneKind::Symbol => format!("Symbol {}", l.scene.name),
                };
                match &l.path {
                    Some(p) => format!("{what}  ·  {}", p.display()),
                    None => what,
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Events, dialogs and background work
// ---------------------------------------------------------------------------

fn handle_event(event: Event, status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::FileDropped(path)) => Some(Message::Open(path)),
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
            if status == event::Status::Ignored =>
        {
            let command = modifiers.command();
            match key.as_ref() {
                keyboard::Key::Character("o") if command => Some(Message::OpenDialog),
                keyboard::Key::Character("s") if command && modifiers.shift() => {
                    Some(Message::ExportDialog(ExportFormat::Png))
                }
                keyboard::Key::Character("s") if command => {
                    Some(Message::ExportDialog(ExportFormat::Svg))
                }
                keyboard::Key::Character("+" | "=") if !command => Some(Message::ZoomIn),
                keyboard::Key::Character("-") if !command => Some(Message::ZoomOut),
                keyboard::Key::Character("0") if !command => Some(Message::Fit),
                _ => None,
            }
        }
        _ => None,
    }
}

async fn pick_open(dir: Option<PathBuf>) -> Option<PathBuf> {
    let mut dlg = rfd::AsyncFileDialog::new()
        .set_title("Open QSpice schematic or symbol")
        .add_filter("QSpice files (*.qsch, *.qsym)", &["qsch", "qsym"])
        .add_filter("Schematics (*.qsch)", &["qsch"])
        .add_filter("Symbols (*.qsym)", &["qsym"])
        .add_filter("All files", &["*"]);
    if let Some(d) = dir {
        dlg = dlg.set_directory(d);
    }
    dlg.pick_file().await.map(|h| h.path().to_path_buf())
}

async fn pick_save(
    format: ExportFormat,
    suggested: String,
    dir: Option<PathBuf>,
) -> Option<PathBuf> {
    let (title, filter, ext) = match format {
        ExportFormat::Svg => ("Export as SVG", "SVG image (*.svg)", "svg"),
        ExportFormat::Png => ("Export as PNG", "PNG image (*.png)", "png"),
    };
    let mut dlg = rfd::AsyncFileDialog::new()
        .set_title(title)
        .set_file_name(suggested)
        .add_filter(filter, &[ext]);
    if let Some(d) = dir {
        dlg = dlg.set_directory(d);
    }
    dlg.save_file().await.map(|h| h.path().to_path_buf())
}

async fn load_file(path: PathBuf, theme: Theme) -> Result<Arc<Loaded>, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path
        .file_name()
        .map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
    Loaded::from_bytes(name, Some(path.clone()), &bytes, &theme)
        .map(Arc::new)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn export_to(
    scene: &Scene,
    format: ExportFormat,
    opts: &ExportOptions,
    path: PathBuf,
) -> Result<PathBuf, String> {
    let bytes: Vec<u8> = match format {
        ExportFormat::Svg => to_svg(scene, opts).into_bytes(),
        #[cfg(feature = "png")]
        ExportFormat::Png => crate::raster::to_png(scene, opts).map_err(|e| e.to_string())?,
        #[cfg(not(feature = "png"))]
        ExportFormat::Png => {
            return Err("this build has no PNG support (enable the `png` feature)".into())
        }
    };
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// The canvas
// ---------------------------------------------------------------------------

struct SceneCanvas<'a> {
    viewer: &'a Viewer,
}

#[derive(Default)]
struct Interaction {
    /// Last pointer position (window coordinates) while a button is down.
    drag_from: Option<Point>,
}

impl canvas::Program<Message> for SceneCanvas<'_> {
    type State = Interaction;

    fn update(
        &self,
        state: &mut Interaction,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Mouse(ev) = event else { return None };
        let view = self.viewer.effective_view(bounds.size())?;
        match ev {
            mouse::Event::ButtonPressed(mouse::Button::Left | mouse::Button::Middle) => {
                let p = cursor.position_in(bounds)?;
                state.drag_from = cursor.position().map(|w| Point::new(w.x, w.y));
                let _ = p;
                Some(canvas::Action::capture())
            }
            mouse::Event::ButtonReleased(mouse::Button::Left | mouse::Button::Middle) => {
                state.drag_from = None;
                None
            }
            mouse::Event::CursorMoved { position } => {
                let from = state.drag_from?;
                state.drag_from = Some(*position);
                let d = Pt::new((position.x - from.x) as f64, (position.y - from.y) as f64);
                let next = View {
                    center: view.center - d * (1.0 / view.zoom),
                    ..view
                };
                Some(canvas::Action::publish(Message::SetView(next)).and_capture())
            }
            mouse::Event::WheelScrolled { delta } => {
                let anchor = cursor.position_in(bounds)?;
                let steps = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y as f64,
                    mouse::ScrollDelta::Pixels { y, .. } => *y as f64 / 60.0,
                };
                if steps == 0.0 {
                    return None;
                }
                let next = view.zoomed_about(1.15f64.powf(steps), anchor, bounds.size());
                Some(canvas::Action::publish(Message::SetView(next)).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Interaction,
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let (Some(loaded), Some(view)) = (
            &self.viewer.loaded,
            self.viewer.effective_view(bounds.size()),
        ) else {
            return vec![];
        };
        self.viewer.measured.set(Some(view));
        let geometry = self
            .viewer
            .cache
            .draw(renderer, bounds.size(), |frame| paint(frame, loaded, view));
        vec![geometry]
    }

    fn mouse_interaction(
        &self,
        state: &Interaction,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.drag_from.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
}

fn color(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a as f32 / 255.0)
}

/// Draws the whole scene into `frame`. Points are transformed here, by hand,
/// so line widths and dashes scale identically on every iced renderer.
fn paint(frame: &mut Frame, loaded: &Loaded, view: View) {
    let scene = &loaded.scene;
    let size = frame.size();
    let z = view.zoom;
    let (hw, hh) = (size.width as f64 / 2.0, size.height as f64 / 2.0);
    let tf = |p: Pt| {
        Point::new(
            ((p.x - view.center.x) * z + hw) as f32,
            ((p.y - view.center.y) * z + hh) as f32,
        )
    };
    let visible = Bounds::new(
        view.center.x - hw / z,
        view.center.y - hh / z,
        view.center.x + hw / z,
        view.center.y + hh / z,
    );

    frame.fill_rectangle(Point::ORIGIN, size, color(scene.background));

    let font = Font::get();
    for prim in &scene.prims {
        if !prim.bbox().intersects(&visible) {
            continue;
        }
        match prim {
            Prim::Path(p) => {
                let path = Path::new(|b| {
                    for s in &p.segs {
                        match *s {
                            Seg::M(a) => b.move_to(tf(a)),
                            Seg::L(a) => b.line_to(tf(a)),
                            Seg::Q(c, a) => b.quadratic_curve_to(tf(c), tf(a)),
                            Seg::C(c1, c2, a) => b.bezier_curve_to(tf(c1), tf(c2), tf(a)),
                            Seg::Z => b.close(),
                        }
                    }
                });
                if let Some(f) = p.fill {
                    frame.fill(&path, Fill::from(color(f)));
                }
                if let Some(s) = &p.stroke {
                    // Cosmetic lines keep their pixel width at every zoom level.
                    let k = if s.cosmetic { 1.0 } else { z };
                    let dash: Vec<f32> = s.dash.iter().map(|d| (*d * k) as f32).collect();
                    let width = if s.cosmetic {
                        s.width as f32
                    } else {
                        ((s.width * z) as f32).max(1.0)
                    };
                    let mut stroke = Stroke::default()
                        .with_color(color(s.color))
                        .with_width(width);
                    if s.round {
                        stroke = stroke
                            .with_line_cap(LineCap::Round)
                            .with_line_join(LineJoin::Round);
                    } else {
                        stroke = stroke.with_line_cap(LineCap::Butt);
                    }
                    stroke.line_dash = LineDash {
                        segments: &dash,
                        offset: 0,
                    };
                    frame.stroke(&path, stroke);
                }
            }
            Prim::Text(t) => {
                if t.block.em * z < MIN_TEXT_EM_PX {
                    continue;
                }
                let k = t.block.scale;
                let to_scene = |gx: f32, gy: f32, ox: f64, oy: f64| {
                    tf(t.xf.apply(Pt::new(gx as f64 * k + ox, -(gy as f64) * k + oy)))
                };
                let path = Path::new(|b| {
                    for g in &t.block.glyphs {
                        let o = font.outline(g.gid);
                        for c in &o.cmds {
                            use crate::font::GCmd::*;
                            match *c {
                                M(x, y) => b.move_to(to_scene(x, y, g.x, g.y)),
                                L(x, y) => b.line_to(to_scene(x, y, g.x, g.y)),
                                Q(a, c1, x, y) => b.quadratic_curve_to(
                                    to_scene(a, c1, g.x, g.y),
                                    to_scene(x, y, g.x, g.y),
                                ),
                                C(a, c1, d, e, x, y) => b.bezier_curve_to(
                                    to_scene(a, c1, g.x, g.y),
                                    to_scene(d, e, g.x, g.y),
                                    to_scene(x, y, g.x, g.y),
                                ),
                                Z => b.close(),
                            }
                        }
                    }
                });
                frame.fill(&path, Fill::from(color(t.color)));
                if !t.block.bars.is_empty() {
                    let bars = Path::new(|b| {
                        for bar in &t.block.bars {
                            b.move_to(tf(t.xf.apply(Pt::new(bar.x0, bar.y))));
                            b.line_to(tf(t.xf.apply(Pt::new(bar.x1, bar.y))));
                        }
                    });
                    let w = ((t.block.bar_width * t.xf.scale_factor() * z) as f32).max(1.0);
                    frame.stroke(
                        &bars,
                        Stroke::default().with_color(color(t.color)).with_width(w),
                    );
                }
            }
            Prim::Image(i) => {
                let Some(handle) = loaded.handles.get(i.image) else {
                    continue;
                };
                // The image sits on a unit square mapped by an orthogonal affine
                // (a rotation by a multiple of 45° and a scale), which the canvas
                // can draw as an upright rectangle turned about its centre.
                let c = tf(i.xf.apply(Pt::new(0.5, 0.5)));
                let w = (i.xf.m11.hypot(i.xf.m21) * z) as f32;
                let h = (i.xf.m12.hypot(i.xf.m22) * z) as f32;
                let angle = i.xf.m21.atan2(i.xf.m11) as f32;
                let rect = Rectangle {
                    x: c.x - w / 2.0,
                    y: c.y - h / 2.0,
                    width: w,
                    height: h,
                };
                frame.draw_image(
                    rect,
                    canvas::Image::new(handle.clone()).rotation(Radians(angle)),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_shows_everything_centred() {
        let b = Bounds::new(0.0, 0.0, 2000.0, 1000.0);
        let v = View::fit(&b, Size::new(1000.0, 600.0));
        assert_eq!(v.center, Pt::new(1000.0, 500.0));
        // limited by the width: (1000 - 2*24) / 2000
        assert!((v.zoom - 0.476).abs() < 1e-9, "{}", v.zoom);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_cursor_fixed() {
        let size = Size::new(800.0, 600.0);
        let v = View {
            zoom: 0.5,
            center: Pt::new(100.0, -40.0),
        };
        let anchor = Point::new(650.0, 120.0);
        let scene_at = |v: &View, p: Point| {
            Pt::new(
                v.center.x + (p.x as f64 - 400.0) / v.zoom,
                v.center.y + (p.y as f64 - 300.0) / v.zoom,
            )
        };
        let before = scene_at(&v, anchor);
        for factor in [1.15, 0.5, 3.0] {
            let w = v.zoomed_about(factor, anchor, size);
            let after = scene_at(&w, anchor);
            assert!(
                (before.x - after.x).abs() < 1e-9 && (before.y - after.y).abs() < 1e-9,
                "{factor}"
            );
        }
    }

    #[test]
    fn zoom_is_clamped() {
        let v = View {
            zoom: 1.0,
            center: Pt::ZERO,
        };
        let w = v.zoomed_about(1e9, Point::ORIGIN, Size::new(100.0, 100.0));
        assert_eq!(w.zoom, ZOOM_RANGE.1);
        let w = v.zoomed_about(1e-9, Point::ORIGIN, Size::new(100.0, 100.0));
        assert_eq!(w.zoom, ZOOM_RANGE.0);
    }

    #[test]
    fn loading_bytes_builds_a_scene_and_reports_errors() {
        let mut viewer = Viewer::new();
        assert!(viewer.scene().is_none());
        let bytes = include_bytes!("../samples/appendix_a.qsch");
        viewer.load_bytes("appendix_a.qsch", bytes).unwrap();
        assert_eq!(viewer.file_name(), Some("appendix_a.qsch"));
        assert!(viewer.scene().unwrap().prims.len() > 10);
        assert!(viewer.export_svg().unwrap().contains("<svg"));
        // a failed load leaves the previous file in place
        assert!(viewer.load_bytes("junk", b"not a qspice file").is_err());
        assert_eq!(viewer.file_name(), Some("appendix_a.qsch"));
        #[cfg(feature = "png")]
        assert!(viewer
            .export_png()
            .unwrap()
            .unwrap()
            .starts_with(&[0x89, b'P']));
    }

    #[test]
    fn export_writes_real_files() {
        let mut viewer = Viewer::new();
        viewer
            .load_bytes("a.qsch", include_bytes!("../samples/appendix_a.qsch"))
            .unwrap();
        let scene = viewer.scene().unwrap();
        let dir = std::env::temp_dir().join(format!("qs-viewer-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let opts = viewer.export_options();

        let svg = export_to(scene, ExportFormat::Svg, &opts, dir.join("a.svg")).unwrap();
        assert!(std::fs::read_to_string(&svg).unwrap().contains("</svg>"));

        #[cfg(feature = "png")]
        {
            let png = export_to(scene, ExportFormat::Png, &opts, dir.join("a.png")).unwrap();
            let bytes = std::fs::read(&png).unwrap();
            assert_eq!(&bytes[1..4], b"PNG");
            let img = image::load_from_memory(&bytes).unwrap();
            assert_eq!((img.width(), img.height()), opts.pixel_size(scene));
        }

        // an unwritable destination is reported, not panicked on
        let err = export_to(
            scene,
            ExportFormat::Svg,
            &opts,
            dir.join("missing-dir").join("x.svg"),
        )
        .unwrap_err();
        assert!(err.contains("x.svg"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
