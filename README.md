# qs-viewer
A utility for exporting Qsym and Qsch files for Qspice® into image formats
Vibecoded
=======

This project is not affiliated with, endorsed by, sponsored by, or officially connected with Qorvo US, Inc., or Skyworks Solutions, Inc., or any of their subsidiaries or affiliates. All trademarks, service marks, and trade names referenced herein are the property of their respective owners. Use of them does not imply any affiliation with or endorsement by them. 

# qsch-view

View and export QSpice schematics (`.qsch`) and symbols (`.qsym`).

* **Stand-alone viewer** (`qsch-view`) built with [iced]: pan, zoom, native *Open…* dialog, drag-and-drop.
* **Export to SVG and PNG** from the window, or headless from the command line.
* **Embeddable**: the viewer is an ordinary iced component you can drop into your own application, and the
  parser / drawing / SVG / PNG code works with no GUI at all.

It is written from *QSpice Schematic and Symbol File Formats* (an unofficial reference by [The QParser2
Project](https://github.com/robdunn4/QSpice), v0.1) and contains none of that project's code. However, this project *is* vibecoded.

![The viewer showing the sample schematic](docs/window.png)

## Build and run

Needs Rust 1.90 or newer (set by the dependency tree; developed and tested with 1.97).

```sh
cargo run --release                          # empty window; File → Open… (Ctrl+O)
cargo run --release -- samples/showcase.qsch # open a file straight away
```

### Command line (no window)

```sh
qsch-view amp.qsch --export amp.svg
qsch-view amp.qsch --export amp.png --dpi 600 --transparent
```

### In the window

| Action | How |
|---|---|
| Open a file | **Open…**, `Ctrl+O`, or drop a file on the window |
| Export | **Export SVG…** (`Ctrl+S`) / **Export PNG…** (`Ctrl+Shift+S`); resolution and transparency are set in the toolbar |
| Zoom | mouse wheel (about the pointer), `+` / `-`, toolbar buttons |
| Pan | drag with the left or middle button |
| Fit to window | **Fit** or `0` |
| See reading problems | **Show warnings** appears in the status bar when a file had unreadable or unexpected records |

The format has no physical size, so export resolution uses the references' convention of
1000 schematic units = 1 inch: "300 dpi" means 0.3 pixels per unit. Lines are never drawn thinner than
one output pixel.

## Embedding

Hold a `Viewer` in your state and forward its messages (see `examples/embed.rs`, which also loads files
from in-memory bytes):

```rust
use qsch_view::viewer::{self, Viewer};

enum Msg { Viewer(viewer::Message), /* your own messages */ }

fn update(app: &mut App, msg: Msg) -> Task<Msg> {
    match msg { Msg::Viewer(m) => app.viewer.update(m).map(Msg::Viewer), /* … */ }
}
fn view(app: &App) -> Element<'_, Msg> {
    app.viewer.view().map(Msg::Viewer)      // toolbar + canvas + status bar
    // app.viewer.canvas().map(Msg::Viewer) // …or just the drawing surface
}
fn subscription(_: &App) -> Subscription<Msg> {
    Viewer::subscription().map(Msg::Viewer) // file drops and shortcuts
}
```

Other entry points: `Viewer::open(path)`, `Viewer::load_bytes(name, bytes)`, `Viewer::scene()`,
`Viewer::export_svg()`, `Viewer::export_png()`, `Viewer::with_theme(Theme)`.

### Without a GUI

```toml
qsch-view = { path = "../qsch-view", default-features = false, features = ["png"] }  # or no features at all
```

```rust
let scene = qsch_view::Scene::from_bytes(&std::fs::read("amp.qsch")?, &qsch_view::Theme::default())?;
let svg = qsch_view::to_svg(&scene, &qsch_view::ExportOptions::default());
let png = qsch_view::raster::to_png(&scene, &qsch_view::ExportOptions::default())?; // feature "png"
```

| Feature | Default | Adds |
|---|---|---|
| `gui` | yes | iced viewer, native dialogs (`rfd`), the `qsch-view` binary |
| `png` | yes | PNG export (rasterises the SVG with `resvg`) |

## How it is organized

```
parse.rs   bytes → model.rs   (tolerant: bad records become warnings, never abort the file)
scene.rs   model → flat list of paths / text / images   (all geometry, rotation, mirroring, buses …)
svg.rs     scene → SVG text         raster.rs  SVG → PNG
viewer.rs  scene → iced canvas, dialogs, export
```

The window, the SVG and the PNG are all drawn from the same scene, so they agree. Text is converted to
outlines from an embedded font (DejaVu Sans Condensed, licence in `assets/`), so exported SVGs need no fonts.

## What was checked, and what was not

Checked:

* 58 automated tests, including every example and table in the reference that can be checked
  numerically (rotation matrices, coil loop and zigzag peak counts, arc directions, bus taps, encodings,
  overbars, disabled pins), and a sweep of export resolutions for edge artifacts.
* All files in `samples/` read without warnings and export; truncated or corrupted copies do not panic.
  `samples/appendix_a.qsch` is Appendix A of the reference verbatim; `samples/showcase.qsch` is built by
  `tools/make_samples.py` to exercise every record type, all rotation/mirror cases, buses, images and
  both text encodings.
* The window was run for real (Xvfb, iced's software renderer) and driven with synthetic mouse and
  keyboard input: wheel zoom, drag pan, `+`/`-`/`0`, toolbar buttons, and the rotated-image path.
* Builds with every feature combination, with no compiler or clippy warnings.

**Not checked:**

* **The native file dialogs.** The test machine has no desktop session, so the dialogs could not be shown
  (the app did survive pressing Open without one). On Linux they need an XDG desktop portal
  (GNOME, KDE and most desktops provide one). Export to a chosen path, loading by path and
  drag-and-drop use the same code as the command line and the tests, but were not clicked through.
* **Files saved by real QSpice.** No such files were available; everything was tested against files built
  from the reference. Fidelity to QSpice's own picture is therefore only as good as the reference.
* **The GPU renderer, Windows and macOS.** Only Linux with the software renderer was run.
  (`ICED_BACKEND=tiny-skia` forces software rendering if your GPU setup misbehaves.)

## Where the reference is silent, and what this does instead

The reference says what it does not know; these are the places this program had to choose. All colors
are in `Theme` and can be replaced.

* **Default colors** for wires, buses, symbols, text, junctions and so on (the file only says "use the
  default"), and the sizes of port frames, tap triangles and bus thickness. The reference gives only: CAD
  line width 1.5, the yellow "solid annotation" fill, grey hierarchical blocks with a blue border, red
  bus-tap errors.
* **Ground symbols** are not described in the reference beyond the three names. Their shapes were measured
  from screenshots of QSpice and are in schematic units (all start right at the net's anchor; there is no
  stem): `GND` is a hollow triangle 160 wide and 80 deep (its sides at 45°); `EARTH` is three bars 160, 80
  and 40 wide, 30 apart; `CHASSIS` is a bar 160 wide with three hatches (at −50, 0 and 50) that lean back
  30 over a length of 50. No label text is drawn beside them, as in QSpice.
* **Measured from QSpice screenshots, not from the reference:** the width of default lines (below), the
  junction dot (45 units across), the unconnected-pin box (20 units, filled, with a tiny cross), the dashed
  pen (dash 3 and gap 1 pen widths; the dotted and dash-dot pens follow the same proportions without having
  been compared), the coil curve, and where text sits on its anchor.
* **Line widths.** The reference says every line grows thicker as you zoom in. In QSpice's own windows
  lines of the *default* width (width 0: wires, symbol lines, ground symbols, pin markers) stay about
  1.5 pixels thick at every zoom, as three screenshots at very different zoom levels show, so this
  program draws them that way. Lines with an explicit width are still `width + 1` units thick and do grow
  (nothing was measured for them). Exports count the 1.5 pixels in their own resolution; above 300 dpi they
  thicken in proportion (so a 1200 dpi export has 6 px lines, as thick on paper as at 300 dpi).
* **Coil curve.** The reference gives the number of loops and which side they are on, but not the curve.
  The coil is drawn as a spring seen in perspective (a prolate trochoid: smooth bulges on one side, small
  self-crossing loops on the other, starting and ending in the middle of the box). Its proportions were
  fitted to one screenshot of QSpice's own L1 inductor symbol, not derived from QSpice's source (which is
  GPL-3.0 and was not consulted). Very long or very flat coils, and coils placed sideways or mirrored, follow
  the same rule but have not been compared with QSpice.
* **Font**: DejaVu Sans Condensed scaled to the references' cap height (116 units per 1.0 of font size).
  Its widths are close to Tahoma's (the average letter is within a few per cent), but individual letters
  differ, notably `<`, `>` and `=`, which are wider (a label such as `Turns=1 1 1` comes out about 5 % wider).
* **Where text sits on its anchor.** The anchor refers to the font's line box (Tahoma's ascent above the
  baseline and descent below it), not to the top of the capital letters. For a vertically centered
  attribute this reproduces QSpice's own inductor symbol to within about 2 units (both `L1` and `<val>`,
  horizontally and vertically). Top and bottom alignment follow from the same model but have only been
  checked against that one centered case.
* **Unconnected-pin marker**: a small filled box about 20 units across with a tiny cross at the pin's
  end, sized from a screenshot of QSpice. Only its color (red) is our choice. A `.qsym` opened on its own
  shows no markers, because the reference defines them for pins in a schematic.
* **Known difference, cause not found:** in one transformer example, the attribute `Turns=1 1 1` sits about
  50 units lower and 45 to 90 units off sideways compared with QSpice, while the other texts of that
  schematic agree to within a few units. It needs the original `.qsch` and transformer symbol to explain.
* **Mirror bit on arcs**: the reference does not say how start/end directions behave; they are measured
  before mirroring.
* **Pin labels** on mirrored components are kept upright like attribute text; text tied to a disabled pin
  is still shown (only graphics are hidden, as stated).
* **Line widths are not scaled by √2** for odd rotation codes (the reference marks this unknown).
* **Image raster operations** (the different image fill modes) are all drawn as a plain copy.
* `.qsch` files without the header are accepted (QSpice itself requires it).
* The `library file:` property is kept as written and not drawn.

## License

MIT license. The bundled DejaVu Sans Condensed font is under its
own permissive license (`assets/DejaVu-LICENSE.txt`), which must accompany it.

[iced]: https://iced.rs

