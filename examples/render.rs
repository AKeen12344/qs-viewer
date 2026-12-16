//! Headless rendering, no GUI needed:
//!
//! ```text
//! cargo run --example render --no-default-features --features png -- in.qsch out.svg
//! cargo run --example render --no-default-features --features png -- in.qsym out.png 300
//! ```

use qsch_view::{ExportOptions, Scene, Theme};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: render <input.qsch|.qsym> <output.svg|.png> [dpi]");
        std::process::exit(2);
    }
    let bytes = std::fs::read(&args[0])?;
    let doc = qsch_view::parse(&bytes)?;
    for w in &doc.warnings {
        eprintln!("warning: {w}");
    }
    let scene = Scene::build(&doc, &Theme::default());
    for w in scene.warnings.iter().skip(doc.warnings.len()) {
        eprintln!("warning: {w}");
    }
    let mut opts = ExportOptions::default();
    if let Some(d) = args.get(2) {
        opts.dpi = d.parse()?;
    }
    if args[1].to_ascii_lowercase().ends_with(".png") {
        #[cfg(feature = "png")]
        std::fs::write(&args[1], qsch_view::raster::to_png(&scene, &opts)?)?;
        #[cfg(not(feature = "png"))]
        return Err("built without the `png` feature".into());
    } else {
        std::fs::write(&args[1], qsch_view::svg::to_svg(&scene, &opts))?;
    }
    println!("wrote {} ({} primitives)", args[1], scene.prims.len());
    Ok(())
}
