//! Every file in `samples/` must read, draw and export.

use qs_viewer::{ExportOptions, Root, Scene, SceneKind, Theme};

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/samples/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn appendix_a_reads_cleanly() {
    let doc = qs_viewer::parse(&sample("appendix_a.qsch")).unwrap();
    assert!(doc.had_header);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let Root::Schematic(s) = &doc.root else {
        panic!("not a schematic")
    };
    assert_eq!(s.components.len(), 2);
    assert_eq!(s.wires.len(), 7);
    assert_eq!(s.nets.len(), 2);
    assert_eq!(s.texts[0].text, ".tran 10m");
}

#[test]
fn symbols_with_and_without_header() {
    // installed QSpice symbols have no header; saved ones do
    let plain = qs_viewer::parse(&sample("resistor.qsym")).unwrap();
    assert!(!plain.had_header);
    let with = qs_viewer::parse(&sample("transistor.qsym")).unwrap();
    assert!(with.had_header);
    for d in [&plain, &with] {
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
        assert!(matches!(d.root, Root::Symbol(_)));
    }
    let scene = Scene::from_bytes(&sample("resistor.qsym"), &Theme::default()).unwrap();
    assert_eq!(scene.kind, SceneKind::Symbol);
    assert_eq!(scene.name, "R");
}

#[test]
fn hierarchical_block_symbol() {
    let doc = qs_viewer::parse(&sample("block.qsym")).unwrap();
    let Root::Symbol(s) = &doc.root else { panic!() };
    assert!(s.is_hierarchical_block());
    // the second pin label is stored as UTF-8 with a byte-order mark and overbar markers
    assert_eq!(s.pins[1].label, "\u{ac}E\u{ac}N");
}

#[test]
fn every_sample_exports_to_svg_and_png() {
    for name in [
        "appendix_a.qsch",
        "showcase.qsch",
        "resistor.qsym",
        "transistor.qsym",
        "block.qsym",
        "latch.qsym",
    ] {
        let scene = Scene::from_bytes(&sample(name), &Theme::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!scene.prims.is_empty(), "{name} drew nothing");
        let opts = ExportOptions {
            dpi: 100.0,
            ..Default::default()
        };
        let svg = qs_viewer::to_svg(&scene, &opts);
        assert!(svg.trim_end().ends_with("</svg>"), "{name}");
        #[cfg(feature = "png")]
        {
            let png =
                qs_viewer::raster::to_png(&scene, &opts).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(&png[1..4], b"PNG", "{name}");
        }
    }
}

#[test]
fn showcase_exercises_the_unusual_records() {
    let doc = qs_viewer::parse(&sample("showcase.qsch")).unwrap();
    // the only warnings allowed are drawing hints, never unreadable records
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let scene = Scene::build(&doc, &Theme::default());
    // the upright and the tilted rectangle embed the same picture: it is stored once, drawn twice
    assert_eq!(scene.images.len(), 1);
    let drawn = scene
        .prims
        .iter()
        .filter(|p| matches!(p, qs_viewer::scene::Prim::Image(_)))
        .count();
    assert_eq!(drawn, 2);
    let Root::Schematic(s) = &doc.root else {
        panic!()
    };
    assert!(s.components.iter().any(|c| c.stuffing == 1));
    assert!(s.components.iter().any(|c| c.stuffing == 2));
    assert!(s.components.iter().any(|c| c.rotation & 8 != 0));
    assert_eq!(s.taps.len(), 4);
}

#[test]
fn damaged_files_do_not_panic() {
    let good = sample("showcase.qsch");
    // every prefix of the file, cut at awkward places, must still parse or fail cleanly
    for cut in (0..good.len()).step_by(997) {
        let _ = Scene::from_bytes(&good[..cut], &Theme::default());
    }
    // flipping bytes must not panic either
    let mut bad = good.clone();
    for i in (0..bad.len()).step_by(61) {
        bad[i] ^= 0x5a;
    }
    let _ = Scene::from_bytes(&bad, &Theme::default());
}
