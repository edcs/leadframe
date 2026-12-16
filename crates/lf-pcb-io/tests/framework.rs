// Ported from KiCad: none (tests of the board reader and writer framework)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::Path;

use lf_board::BoardChild;
use lf_pcb_io::{
    GENERATOR_VERSION, ReadError, SEXPR_BOARD_FILE_VERSION, WriteError, item_from_sexpr,
    read_board, write_board,
};

fn roundtrip(text: &str) -> String {
    write_board(&read_board(text).unwrap()).unwrap()
}

/// The sections the writer puts after the header for a board with none of its own: a
/// two-layer board with KiCad's defaults.
const DEFAULT_SECTIONS: &str = "\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(9 \"F.Adhes\" user \"F.Adhesive\")\n\t\t(11 \"B.Adhes\" user \"B.Adhesive\")\n\t\t(13 \"F.Paste\" user)\n\t\t(15 \"B.Paste\" user)\n\t\t(5 \"F.SilkS\" user \"F.Silkscreen\")\n\t\t(7 \"B.SilkS\" user \"B.Silkscreen\")\n\t\t(1 \"F.Mask\" user)\n\t\t(3 \"B.Mask\" user)\n\t\t(17 \"Dwgs.User\" user \"User.Drawings\")\n\t\t(19 \"Cmts.User\" user \"User.Comments\")\n\t\t(21 \"Eco1.User\" user \"User.Eco1\")\n\t\t(23 \"Eco2.User\" user \"User.Eco2\")\n\t\t(25 \"Edge.Cuts\" user)\n\t\t(27 \"Margin\" user)\n\t\t(31 \"F.CrtYd\" user \"F.Courtyard\")\n\t\t(29 \"B.CrtYd\" user \"B.Courtyard\")\n\t\t(35 \"F.Fab\" user)\n\t\t(33 \"B.Fab\" user)\n\t\t(39 \"User.1\" user)\n\t\t(41 \"User.2\" user)\n\t\t(43 \"User.3\" user)\n\t\t(45 \"User.4\" user)\n\t)\n\t(setup\n\t\t(pad_to_mask_clearance 0)\n\t\t(allow_soldermask_bridges_in_footprints no)\n\t\t(tenting\n\t\t\t(front yes)\n\t\t\t(back yes)\n\t\t)\n\t\t(covering\n\t\t\t(front no)\n\t\t\t(back no)\n\t\t)\n\t\t(plugging\n\t\t\t(front no)\n\t\t\t(back no)\n\t\t)\n\t\t(capping no)\n\t\t(filling no)\n\t\t(pcbplotparams\n\t\t\t(layerselection 0x00000000_00000000_55555555_5755f5ff)\n\t\t\t(plot_on_all_layers_selection 0x00000000_00000000_00000000_00000000)\n\t\t\t(disableapertmacros no)\n\t\t\t(usegerberextensions no)\n\t\t\t(usegerberattributes yes)\n\t\t\t(usegerberadvancedattributes yes)\n\t\t\t(creategerberjobfile yes)\n\t\t\t(dashed_line_dash_ratio 12)\n\t\t\t(dashed_line_gap_ratio 3)\n\t\t\t(svgprecision 4)\n\t\t\t(pngdpi 300)\n\t\t\t(pngantialias yes)\n\t\t\t(plotframeref no)\n\t\t\t(mode 1)\n\t\t\t(useauxorigin no)\n\t\t\t(pdf_front_fp_property_popups yes)\n\t\t\t(pdf_back_fp_property_popups yes)\n\t\t\t(pdf_metadata yes)\n\t\t\t(pdf_single_document no)\n\t\t\t(dxfpolygonmode yes)\n\t\t\t(dxfimperialunits yes)\n\t\t\t(dxfusepcbnewfont yes)\n\t\t\t(psnegative no)\n\t\t\t(psa4output no)\n\t\t\t(plot_black_and_white yes)\n\t\t\t(sketchpadsonfab no)\n\t\t\t(plotpadnumbers no)\n\t\t\t(hidednponfab no)\n\t\t\t(sketchdnponfab yes)\n\t\t\t(crossoutdnponfab yes)\n\t\t\t(subtractmaskfromsilk no)\n\t\t\t(outputformat 1)\n\t\t\t(mirror no)\n\t\t\t(drillshape 1)\n\t\t\t(scaleselection 1)\n\t\t\t(outputdirectory \"\")\n\t\t)\n\t)\n";

/// The header lines the writer always puts first.
fn stamped_header() -> String {
    format!(
        "(kicad_pcb\n\t(version {SEXPR_BOARD_FILE_VERSION})\n\t(generator \"pcbnew\")\n\t(generator_version \"{GENERATOR_VERSION}\")\n"
    )
}

#[test]
fn lossy_old_format_refused() {
    let board =
        read_board("(kicad_pcb (version 20221018) (generator pcbnew)\n  (stackup_table)\n)\n")
            .unwrap();
    assert_eq!(board.header.version, 20221018);
    assert_eq!(board.raw_node_count(), 1);
    assert_eq!(write_board(&board), Err(WriteError::Lossy { raw_nodes: 1 }));
}

#[test]
fn old_format_without_raw_children_writes() {
    let board = read_board("(kicad_pcb (version 20221018) (generator pcbnew))").unwrap();
    assert_eq!(
        write_board(&board).unwrap(),
        format!(
            "{}{DEFAULT_SECTIONS}\t(embedded_fonts no)\n)\n",
            stamped_header()
        )
    );
}

#[test]
fn board_sections_are_fields_and_untyped_items_are_raw_in_file_order() {
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n  (general (thickness 1.6) (legacy_teardrops no))\n  (paper \"A4\")\n  (footprint \"R\" (layer \"F.Cu\"))\n  (stackup_table)\n  (embedded_fonts no)\n)\n";
    let board = read_board(text).unwrap();
    let heads: Vec<&str> = board
        .children
        .iter()
        .map(|c| match c {
            BoardChild::Raw(n) => n.head().unwrap(),
            BoardChild::Item(_) => "(typed)",
        })
        .collect();
    assert_eq!(heads, ["(typed)", "stackup_table"]);
    assert!(!board.embedded_fonts);
    assert_eq!(board.design_settings.board_thickness, 1_600_000);
    assert_eq!(board.header.generator, "pcbnew");
    assert_eq!(board.header.generator_version.as_deref(), Some("10.99"));
}

#[test]
fn header_is_always_stamped() {
    let out = roundtrip(
        "(kicad_pcb (version 20260206) (generator \"some_script\") (generator_version \"1.0\")\n  (general (thickness 1.6))\n)\n",
    );
    assert_eq!(
        out,
        format!(
            "{}{DEFAULT_SECTIONS}\t(embedded_fonts no)\n)\n",
            stamped_header()
        )
    );
}

#[test]
fn legacy_host_reads_as_generator_and_is_not_written() {
    let board = read_board("(kicad_pcb (version 20171130) (host pcbnew \"(5.1.5)\"))").unwrap();
    assert_eq!(board.header.generator, "pcbnew");
    assert_eq!(board.header.generator_version, None);
    assert!(board.children.is_empty());
}

#[test]
fn missing_version_reads_as_20201115() {
    let board = read_board("(kicad_pcb (host pcbnew 5))").unwrap();
    assert_eq!(board.header.version, 20201115);
}

#[test]
fn future_format_refused() {
    let err = read_board("(kicad_pcb (version 20991231) (generator \"pcbnew\"))").unwrap_err();
    assert_eq!(err, ReadError::FutureFormat { version: 20991231 });
}

#[test]
fn not_a_board_refused() {
    assert!(matches!(
        read_board("(kicad_sch (version 20250114))"),
        Err(ReadError::NotABoard)
    ));
    assert!(matches!(read_board("(kicad_pcb"), Err(ReadError::Parse(_))));
}

#[test]
fn sections_are_written_in_kicad_order() {
    // format( const BOARD* ): header sections, footprints, drawings, points, tracks, zones,
    // groups, generators, constraints, net chains, then embedded fonts and files. Drawings sort
    // by KICAD_T first, so a text comes after every shape. Children of one kind keep their
    // relative order, and a head the writer doesn't know stays behind the child before it.
    let text = "(kicad_pcb (version 20261031)\n\
        (embedded_fonts no)\n\
        (zone (layer \"F.Cu\") (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))\n\
        (segment (start 0 0))\n\
        (gr_text \"T\" (at 0 0 0) (layer \"F.Cu\"))\n\
        (gr_line (start 0 0) (end 1 0) (layer \"F.Cu\"))\n\
        (mystery_item)\n\
        (gr_rect (start 1 1) (end 2 2) (layer \"F.Cu\"))\n\
        (footprint \"R2\")\n\
        (footprint \"R1\")\n\
        (setup (pad_to_mask_clearance 0))\n\
        (general (thickness 1.6))\n\
        )";
    let out = roundtrip(text);
    let order: Vec<&str> = out
        .lines()
        .filter(|l| l.starts_with("\t(") && !l.starts_with("\t\t"))
        .map(|l| {
            l.trim_start_matches("\t(")
                .split([' ', ')'])
                .next()
                .unwrap()
        })
        .collect();
    assert_eq!(
        order,
        [
            "version",
            "generator",
            "generator_version",
            "general",
            "paper",
            "layers",
            "setup",
            "footprint",
            "footprint",
            "gr_line",
            "mystery_item",
            "gr_rect",
            "gr_text",
            "segment",
            "zone",
            "embedded_fonts",
        ]
    );
    let r2 = out.find("\"R2\"").unwrap();
    assert!(r2 < out.find("\"R1\"").unwrap());
}

#[test]
fn dimensions_sort_by_their_type() {
    let text = "(kicad_pcb (version 20261031)\n\
        (dimension (type orthogonal))\n\
        (dimension (type aligned))\n\
        (target plus)\n\
        (gr_text_box \"x\" (start 0 0) (end 1 1) (layer \"F.Cu\"))\n\
        )";
    let out = roundtrip(text);
    let pos = |s: &str| out.find(s).unwrap();
    assert!(pos("gr_text_box") < pos("aligned"));
    assert!(pos("aligned") < pos("orthogonal"));
    assert!(pos("orthogonal") < pos("target"));
}

#[test]
fn untyped_item_text_is_refused() {
    assert_eq!(
        item_from_sexpr("(grid_item (layer \"F.Cu\"))"),
        Err(ReadError::Untyped("grid_item".into()))
    );
}

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../lf-sexpr/tests/data")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// Replaces a KiCad-saved file's first four lines with the header the writer stamps.
fn with_stamped_header(text: &str) -> String {
    let mut lines = text.splitn(5, '\n');
    let first: Vec<&str> = lines.by_ref().take(4).collect();
    assert_eq!(first[0], "(kicad_pcb");
    assert!(first[1].starts_with("\t(version "));
    assert!(first[2].starts_with("\t(generator "));
    assert!(first[3].starts_with("\t(generator_version "));
    format!("{}{}", stamped_header(), lines.next().unwrap())
}

/// Adds what KiCad 11 writes and these older saves lack: the dielectric's specification
/// frequency and model, and the PNG options of the plot parameters.
fn with_kicad_11_defaults(text: &str) -> String {
    text.replace(
        "\t\t\t\t(loss_tangent 0.02)\n",
        "\t\t\t\t(loss_tangent 0.02)\n\t\t\t\t(spec_frequency 1000000000)\n\t\t\t\t(dielectric_model constant)\n",
    )
    .replace(
        "\t\t\t(svgprecision 4)\n",
        "\t\t\t(svgprecision 4)\n\t\t\t(pngdpi 300)\n\t\t\t(pngantialias yes)\n",
    )
}

/// The text without its footprints. These fixtures were saved before footprints were written
/// with a `transform` and their children in the library frame, so KiCad 11 rewrites every
/// footprint in them; the conformance oracle checks footprints against what it writes.
fn without_footprints(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\t(footprint ") {
        out.push_str(&rest[..at]);
        let end = rest[at..].find("\n\t)\n").unwrap() + at + 4;
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// The text with its zone blocks in text order, where the first zone block was. A KiCad that
/// saved a fixture sorted zones by net code, where KiCad 11 sorts them by net name; the
/// zones' own text is what this checks.
fn with_zones_in_text_order(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut zones: Vec<String> = Vec::new();
    let mut at = None;
    let mut block: Option<String> = None;
    for line in text.lines() {
        if let Some(b) = &mut block {
            b.push_str(line);
            b.push('\n');
            if line == "\t)" {
                zones.extend(block.take());
            }
        } else if line == "\t(zone" {
            at.get_or_insert(out.len());
            block = Some(format!("{line}\n"));
        } else {
            out.push(line.to_string());
        }
    }
    zones.sort();
    let Some(at) = at else {
        return out.join("\n");
    };
    format!(
        "{}\n{}{}",
        out[..at].join("\n"),
        zones.concat(),
        out[at..].join("\n")
    )
}

/// The local stand-in for the oracle: KiCad-saved boards come back byte for byte, apart from
/// the stamped header, the defaults KiCad 11 adds to an older save and the footprints.
#[test]
fn kicad_saved_fixtures_roundtrip() {
    for name in [
        "teardrop_spike.kicad_pcb",
        "issue25521_zone_names.kicad_pcb",
    ] {
        let text = fixture(name);
        assert_eq!(
            with_zones_in_text_order(&without_footprints(&roundtrip(&text))),
            with_zones_in_text_order(&without_footprints(&with_kicad_11_defaults(
                &with_stamped_header(&text)
            ))),
            "{name}"
        );
    }
}

/// The text from the first item on: the board-level sections before it are typed, so the
/// writer rebuilds them (KiCad 11's defaults, and no legacy `net` entries).
fn from_first_item(text: &str) -> &str {
    let heads = [
        "version",
        "generator",
        "generator_version",
        "general",
        "paper",
        "title_block",
        "layers",
        "setup",
        "property",
        "variants",
        "net",
        "net_class",
    ];
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("\t(") {
            let head: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !heads.contains(&head.as_str()) {
                return &text[at..];
            }
        }
        at += line.len();
    }
    ""
}

/// This fixture was edited by hand after KiCad saved it: its via and segment sit before the
/// board outline, and they name their net by number. format( const BOARD* ) writes drawings
/// before tracks and the tracks by net name, layer and type (a segment before a via), and a
/// track writes the name of its net, so the writer moves the outline up, swaps the two tracks
/// and names the net, and changes nothing else from the first item on but the footprint,
/// which KiCad 11 writes in its own form.
#[test]
fn hand_ordered_fixture_is_put_in_kicad_order() {
    let text = with_stamped_header(&fixture("teardrop_close_via.kicad_pcb"));
    let rect_at = text.find("\t(gr_rect").unwrap();
    let rect_end = rect_at + text[rect_at..].find("\n\t)\n").unwrap() + 4;
    let via_at = text.find("\t(via").unwrap();
    assert!(via_at < rect_at);
    let segment_at = text.find("\t(segment").unwrap();
    assert!(via_at < segment_at && segment_at < rect_at);
    let named = |block: &str| block.replace("(net 1)", "(net \"Net1\")");
    let expected = format!(
        "{}{}{}{}{}",
        &text[..via_at],
        &text[rect_at..rect_end],
        named(&text[segment_at..rect_at]),
        named(&text[via_at..segment_at]),
        &text[rect_end..]
    );
    assert_eq!(
        without_footprints(from_first_item(&roundtrip(&text))),
        without_footprints(from_first_item(&expected))
    );
}
