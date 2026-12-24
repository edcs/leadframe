// Ported from KiCad: qa/tests/pcbnew/test_reference_image_load.cpp (ReferenceImageLoading, ReferenceImageFlipLayer, ReferenceImagePpiScaleMigration) @ 717864d
// Deliberate differences: the KiCad cases read the corpus board or build an image in memory and check the decoded raster; these check what the model keeps (position, lock, scale, layer) and the file text. Not ported: the pixel size of ReferenceImageLoading (the model keeps the file's bytes, not the raster), and ReferenceImageRotateTransformOrigin and ReferenceImageStoresRotation (the transform origin offset and the bounding box are for drawing and aren't kept).
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, BoardItem, ReferenceImage};
use lf_geom::{FlipDirection, Vector2I};
use lf_pcb_io::{read_board, write_board};

fn boards_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            boards_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad")
}

fn images(board: &Board) -> Vec<ReferenceImage> {
    board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::ReferenceImage(i) => Some((**i).clone()),
            _ => None,
        })
        .collect()
}

/// A 1x1 PNG with a pHYs chunk of 3780 pixels per metre: 96 PPI, which truncating pixels per
/// centimetre to 37 made 94.
const PNG_3780_PPM: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAACXBIWXMAAA7EAAAOxAGVKw4bAAAADElEQVR42mP4z8AAAAMBAQD3A0FDAAAAAElFTkSuQmCC";

fn board_with_image(version: u32, scale: f64) -> String {
    format!(
        "(kicad_pcb (version {version}) (generator \"pcbnew\")\n(image (at 1 2) (layer \"F.Cu\") (scale {scale}) (data \"{PNG_3780_PPM}\") (uuid \"00000000-0000-0000-0000-000000000001\")))"
    )
}

#[test]
fn reference_images_are_typed_on_every_corpus_board() {
    let mut paths = Vec::new();
    boards_under(&root(), &mut paths);
    let mut count = 0;
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        if !text.contains("(image") {
            continue;
        }
        let Ok(board) = read_board(&text) else {
            continue;
        };
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                assert_ne!(node.head(), Some("image"), "{}", path.display());
            }
        }
        count += images(&board).len();
    }
    assert!(count >= 8, "{count} images");
}

/// `ReferenceImageLoading`.
#[test]
fn reference_images_load_save_values() {
    let text =
        std::fs::read_to_string(root().join("qa/data/pcbnew/reference_images_load_save.kicad_pcb"))
            .unwrap();
    let board = read_board(&text).unwrap();
    let by_uuid = |uuid: &str| {
        images(&board)
            .into_iter()
            .find(|i| i.uuid.is_some_and(|u| u.as_string() == uuid))
            .unwrap_or_else(|| panic!("no image {uuid}"))
    };
    let a = by_uuid("7dde345e-020a-4fdd-af77-588b452be5e0");
    assert!(!a.locked);
    assert_eq!(a.pos, Vector2I::new(100_000_000, 46_000_000));
    assert_eq!(a.scale, 1.0);
    let b = by_uuid("e4fd52dd-1d89-4c43-b621-aebfc9788d5c");
    assert!(b.locked);
    assert_eq!(b.pos, Vector2I::new(100_000_000, 65_000_000));
    let c = by_uuid("d402397e-bce0-4cae-a398-b5aeef397e87");
    assert_eq!(c.pos, Vector2I::new(100_000_000, 90_000_000));
    assert!((c.scale - 2.0).abs() < 1e-6);
}

/// `ReferenceImageFlipLayer`.
#[test]
fn flipping_an_image_flips_its_layer_and_keeps_its_position() {
    let text =
        std::fs::read_to_string(root().join("qa/data/pcbnew/reference_images_load_save.kicad_pcb"))
            .unwrap();
    let board = read_board(&text).unwrap();
    let opposites = board.layers.opposites();
    let flip_layer = |l: lf_board::PcbLayerId| opposites[l.0 as usize];
    let mut image = images(&board)
        .into_iter()
        .find(|i| {
            i.uuid
                .is_some_and(|u| u.as_string() == "7dde345e-020a-4fdd-af77-588b452be5e0")
        })
        .unwrap();
    let (layer, pos) = (image.layer, image.pos);
    let pixels = lf_board::bitmap_mirror::Bitmap::read(&image.data).unwrap();
    for direction in [FlipDirection::LeftRight, FlipDirection::TopBottom] {
        image.flip(pos, direction, &flip_layer).unwrap();
        assert_eq!(image.layer, flip_layer(layer));
        assert_eq!(image.pos, pos);
        image.flip(pos, direction, &flip_layer).unwrap();
        assert_eq!(image.layer, layer);
        assert_eq!(image.pos, pos);
        assert_eq!(image.pixels.as_deref(), Some(&pixels));
    }
}

/// `ReferenceImagePpiScaleMigration`: a current-format board keeps its scale, and one older
/// than 20260623 is scaled by the corrected to truncated PPI ratio.
#[test]
fn an_older_board_has_its_scale_corrected_for_the_pixel_density() {
    let scale_of = |version| {
        let board = read_board(&board_with_image(version, 2.0)).unwrap();
        images(&board)[0].scale
    };
    assert_eq!(scale_of(20260623), 2.0);
    assert!((scale_of(20260512) - 2.0 * 96.0 / 94.0).abs() < 1e-9);
    // Written back, the image data and the scale it holds come through.
    let board = read_board(&board_with_image(20260623, 2.0)).unwrap();
    let out = write_board(&board).unwrap();
    assert!(out.contains("(scale 2)"), "{out}");
    let joined: String = out
        .lines()
        .skip_while(|l| !l.contains("(data"))
        .take(2)
        .map(|l| {
            l.trim()
                .trim_start_matches("(data ")
                .trim_end_matches(')')
                .trim_end_matches('"')
                .trim_start_matches('"')
                .to_string()
        })
        .collect();
    assert_eq!(joined, PNG_3780_PPM, "{out}");
    assert_eq!(images(&read_board(&out).unwrap()), images(&board));
}

#[test]
fn a_bad_scale_becomes_one_and_bad_data_is_refused() {
    let board = read_board(&board_with_image(20260623, 0.0)).unwrap();
    assert_eq!(images(&board)[0].scale, 1.0);
    let out = write_board(&board).unwrap();
    assert!(!out.contains("(scale "), "{out}");
    let bad = "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n(image (at 0 0) (layer \"F.Cu\") (data \"AAAA\")))";
    let err = read_board(bad).unwrap_err();
    assert!(
        err.to_string().contains("Failed to read image data"),
        "{err}"
    );
}

#[test]
fn rotation_opacity_and_lock_are_written_when_they_differ_from_the_defaults() {
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n(image (at 1 2) (layer \"F.Cu\") (rotate 30) (opacity 0.5) (locked yes) (data \"{PNG_3780_PPM}\") (custom_property \"a\" \"b\")))"
    );
    let out = write_board(&read_board(&text).unwrap()).unwrap();
    for needle in [
        "(rotate 30)",
        "(opacity 0.5)",
        "(locked yes)",
        "(custom_property \"a\" \"b\")",
    ] {
        assert!(out.contains(needle), "{needle}: {out}");
    }
    assert!(!out.contains("(uuid"));
}

/// A group names a reference image by its UUID: the member resolves, and the group's layers
/// include the image's.
#[test]
fn a_group_member_image_resolves_and_adds_its_layer() {
    let image = board_with_image(20260206, 1.0);
    let group = "\n(group \"g\" (uuid \"00000000-0000-0000-0000-0000000000c1\") (members \"00000000-0000-0000-0000-000000000001\"))";
    let text = format!("{}{group})", image.strip_suffix(')').unwrap());
    let board = read_board(&text).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let group_id = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Group(_)).then_some(*id))
        .unwrap();
    let uuid = lf_board::Kiid::parse("00000000-0000-0000-0000-000000000001").unwrap();
    assert!(board.resolve_uuid(&uuid).is_some());
    assert_eq!(
        board.item_layer_set(&group_id),
        lf_board::LayerSet::from_layers(&[lf_board::PcbLayerId::F_CU])
    );
}
