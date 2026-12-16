//! # qsch-view
//!
//! Reads QSpice schematic (`.qsch`) and symbol (`.qsym`) files and draws them.
//! The file formats are described in *QSpice Schematic and Symbol File
//! Formats* (an unofficial reference by The QParser2 Project); section names
//! quoted in the documentation of this crate refer to that document.
//!
//! The crate has two layers.
//!
//! **Core (no GUI dependencies).** Always available:
//!
//! ```no_run
//! use qsch_view::{Scene, Theme, ExportOptions};
//!
//! let bytes = std::fs::read("amp.qsch")?;
//! let scene = Scene::from_bytes(&bytes, &Theme::default())?;
//! std::fs::write("amp.svg", qsch_view::svg::to_svg(&scene, &ExportOptions::default()))?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! * [`parse`] – bytes → [`model::Document`]
//! * [`scene`] – document → backend-neutral drawing primitives ([`Scene`])
//! * [`svg`] – scene → SVG text
//! * `raster` (feature `png`) – scene → PNG, via the SVG
//!
//! **GUI (feature `gui`, on by default).** [`viewer::Viewer`] is a complete
//! iced component – toolbar, pan/zoom canvas, native open/save dialogs, SVG
//! and PNG export – that can be placed inside any iced application, and
//! [`viewer::canvas`] is just the drawing surface for hosts that bring
//! their own chrome. The `qsch-view` binary is a thin stand-alone shell
//! around it.

pub mod font;
pub mod geom;
pub mod model;
pub mod parse;
pub mod scene;
pub mod svg;
pub mod theme;

#[cfg(feature = "png")]
pub mod raster;

#[cfg(feature = "gui")]
pub mod viewer;

pub use geom::{Bounds, Pt};
pub use model::{Document, Root};
pub use parse::{parse, ParseError};
pub use scene::{Scene, SceneKind};
pub use svg::{to_svg, ExportOptions};
pub use theme::Theme;

/// Reads and draws a file in one step.
pub fn load_scene(path: impl AsRef<std::path::Path>, theme: &Theme) -> Result<Scene, LoadError> {
    let bytes = std::fs::read(path.as_ref()).map_err(LoadError::Io)?;
    Scene::from_bytes(&bytes, theme).map_err(LoadError::Parse)
}

/// Why a file could not be loaded.
#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    Parse(ParseError),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "{e}"),
            LoadError::Parse(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LoadError {}
