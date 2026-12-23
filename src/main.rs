//! `qs-viewer` – a stand-alone viewer and exporter for QSpice `.qsch` / `.qsym` files.
//!
//! ```text
//! qs-viewer [FILE]                         open the viewer (choose a file with Ctrl+O if none is given)
//! qs-viewer FILE --export OUT.svg|OUT.png  no window: write the picture and exit
//!           [--dpi N] [--transparent]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use iced::{Size, Task};
use qs_viewer::viewer::{Message, Viewer};
use qs_viewer::{ExportOptions, Scene, Theme};

const USAGE: &str = "\
qs-viewer - view and export QSpice schematics (.qsch) and symbols (.qsym)

USAGE:
    qs-viewer [FILE]
    qs-viewer FILE --export OUT.svg|OUT.png [--dpi N] [--transparent]

OPTIONS:
    -e, --export OUT   write an SVG or PNG (by extension) without opening a window
        --dpi N        export resolution at 1000 schematic units per inch (default 300)
        --transparent  leave the background transparent
    -h, --help         show this help

In the window:  Ctrl+O open   Ctrl+S export SVG   Ctrl+Shift+S export PNG
                mouse wheel zoom   drag to pan   + / - / 0 zoom in / out / fit
                files can also be dropped onto the window
";

struct Args {
    input: Option<PathBuf>,
    export: Option<PathBuf>,
    dpi: Option<f64>,
    transparent: bool,
}

fn parse_args() -> Result<Option<Args>, String> {
    let mut a = Args {
        input: None,
        export: None,
        dpi: None,
        transparent: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "-e" | "--export" => {
                a.export = Some(it.next().ok_or("--export needs a file name")?.into())
            }
            "--dpi" => {
                let v = it.next().ok_or("--dpi needs a number")?;
                a.dpi = Some(v.parse().map_err(|_| format!("not a number: {v}"))?);
            }
            "--transparent" => a.transparent = true,
            s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option {s}")),
            _ => {
                if a.input.replace(arg.into()).is_some() {
                    return Err("only one input file can be given".into());
                }
            }
        }
    }
    Ok(Some(a))
}

fn export(args: &Args) -> Result<(), String> {
    let input = args.input.as_ref().ok_or("--export needs an input file")?;
    let out = args.export.as_ref().expect("checked by the caller");
    let bytes = std::fs::read(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let doc = qs_viewer::parse(&bytes).map_err(|e| format!("{}: {e}", input.display()))?;
    let scene = Scene::build(&doc, &Theme::default());
    for w in &scene.warnings {
        eprintln!("warning: {w}");
    }
    let mut opts = ExportOptions {
        transparent: args.transparent,
        ..ExportOptions::default()
    };
    if let Some(d) = args.dpi {
        if !(d > 0.0 && d.is_finite()) {
            return Err("--dpi must be a positive number".into());
        }
        opts.dpi = d;
    }
    let ext = out
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let data: Vec<u8> = match ext.as_str() {
        "svg" => qs_viewer::svg::to_svg(&scene, &opts).into_bytes(),
        #[cfg(feature = "png")]
        "png" => qs_viewer::raster::to_png(&scene, &opts).map_err(|e| e.to_string())?,
        #[cfg(not(feature = "png"))]
        "png" => {
            return Err("this build has no PNG support (rebuild with the `png` feature)".into())
        }
        _ => return Err("the output file must end in .svg or .png".into()),
    };
    std::fs::write(out, data).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("wrote {}", out.display());
    Ok(())
}

// Free functions (not closures) so that `view` can return a borrow of the state.
fn update(viewer: &mut Viewer, message: Message) -> Task<Message> {
    viewer.update(message)
}

fn view(viewer: &Viewer) -> iced::Element<'_, Message> {
    viewer.view()
}

fn subscription(_: &Viewer) -> iced::Subscription<Message> {
    Viewer::subscription()
}

fn theme(_: &Viewer) -> iced::Theme {
    iced::Theme::Light
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(Some(a)) => a,
        Ok(None) => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    if args.export.is_some() {
        return match export(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }

    let initial = args.input;
    let result = iced::application(
        move || {
            let mut viewer = Viewer::new();
            let task = match &initial {
                Some(p) => viewer.open(p.clone()),
                None => Task::none(),
            };
            (viewer, task)
        },
        update,
        view,
    )
    .title(Viewer::title)
    .subscription(subscription)
    .theme(theme)
    .window_size(Size::new(1100.0, 760.0))
    .antialiasing(true)
    .run();

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
