// Ported from KiCad: qa/tests/pcbnew/pcb_io/kicad_sexpr/test_kicad_sexpr.cpp (Issue23625_CorruptedStackupCapped, Issue24133_DuplicatedStackupNotInflated), qa/tests/common/test_lset.cpp (LSETFormatting) @ 717864d
// Deliberate differences: the KiCad cases load a file through the plugin and inspect the stackup object; these read the same files and inspect the typed stackup. The remaining cases are written for this port: stackup and plot-parameter parsing and defaults.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_board::{
    Board, BoardStackupItemType, DielectricModel, DrillMarks, EdgeConnectorConstraints, LayerSet,
    PcbLayerId, PlotFormat,
};
use lf_geom::mm_to_iu;
use lf_pcb_io::{read_board, write_board};

fn board_text(version: u32, setup: &str) -> String {
    format!(
        "(kicad_pcb (version {version}) (generator \"pcbnew\") (generator_version \"10.0\")\n(general (thickness 1.6))\n(setup {setup})\n)\n"
    )
}

fn read(version: u32, setup: &str) -> Board {
    read_board(&board_text(version, setup)).unwrap()
}

fn written_setup(setup: &str) -> String {
    let mut b = read(20261031, setup);
    b.header.version = lf_pcb_io::CURRENT_FORMAT_VERSION;
    write_board(&b).unwrap()
}

#[cfg(not(target_arch = "wasm32"))]
fn data(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/plugins/kicad_sexpr")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// `Issue23625_CorruptedStackupCapped`: 200 dielectrics are parsed but the count is capped.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_corrupted_stackup_is_capped() {
    let board = read_board(&data(
        "Issue23625_CorruptedStackup/corrupted_stackup.kicad_pcb",
    ))
    .unwrap();
    let count = board.design_settings.stackup.count();
    assert!(count <= 128, "{count}");
    assert!(count > 0);
}

/// `Issue24133_DuplicatedStackupNotInflated`: only the first copy of a repeated layer sequence
/// is kept, so the thickness is that of a single 1.6 mm board.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_duplicated_stackup_keeps_the_first_copy() {
    let board = read_board(&data(
        "Issue24133_DuplicatedStackup/duplicated_stackup.kicad_pcb",
    ))
    .unwrap();
    let stackup = &board.design_settings.stackup;
    assert_eq!(stackup.count(), 9);
    assert_eq!(stackup.build_board_thickness_from_stackup(), mm_to_iu(1.6));
}

const TWO_LAYER_STACKUP: &str = "(stackup
  (layer \"F.SilkS\" (type \"Top Silk Screen\") (color \"White\"))
  (layer \"F.Mask\" (type \"Top Solder Mask\") (color \"#14332440\") (thickness 0.01))
  (layer \"F.Cu\" (type \"copper\") (thickness 0.035))
  (layer \"dielectric 1\" (type \"core\") (thickness 1.51 locked) (material \"FR4\") (epsilon_r 4.5) (loss_tangent 0.02))
  (layer \"B.Cu\" (type \"copper\") (thickness 0.035))
  (copper_finish \"ENIG\")
  (dielectric_constraints yes)
  (edge_connector bevelled)
  (edge_plating yes)
)";

#[test]
fn stackup_items_take_their_types_and_defaults() {
    let b = read(20261031, TWO_LAYER_STACKUP);
    let s = &b.design_settings.stackup;
    assert!(b.design_settings.has_stackup);
    let types: Vec<_> = s.items.iter().map(|i| i.type_).collect();
    assert_eq!(
        types,
        [
            BoardStackupItemType::Silkscreen,
            BoardStackupItemType::SolderMask,
            BoardStackupItemType::Copper,
            BoardStackupItemType::Dielectric,
            BoardStackupItemType::Copper,
        ]
    );
    let diel = &s.items[3];
    assert_eq!(diel.layer_id, PcbLayerId::UNDEFINED);
    assert_eq!(diel.dielectric_layer_id, 1);
    assert!(diel.is_thickness_locked(0));
    // Not in the file: the constructor's default.
    assert_eq!(diel.spec_freq(0), 1e9);
    assert_eq!(diel.dielectric_model(0), DielectricModel::Constant);
    assert_eq!(s.finish_type, "ENIG");
    assert!(s.has_dielectric_constraints);
    assert_eq!(
        s.edge_connector_constraints,
        EdgeConnectorConstraints::Bevelled
    );
    assert!(s.edge_plating);
    assert_eq!(s.items[1].color(0), "#14332440");
}

#[test]
fn stackup_is_written_with_kicad_11_defaults() {
    let out = written_setup(TWO_LAYER_STACKUP);
    assert!(
        out.contains(
            "\t\t\t(layer \"dielectric 1\"\n\t\t\t\t(type \"core\")\n\t\t\t\t(thickness 1.51 locked)\n\t\t\t\t(material \"FR4\")\n\t\t\t\t(epsilon_r 4.5)\n\t\t\t\t(loss_tangent 0.02)\n\t\t\t\t(spec_frequency 1000000000)\n\t\t\t\t(dielectric_model constant)\n\t\t\t)\n"
        ),
        "{out}"
    );
    assert!(
        out.contains("\t\t\t(copper_finish \"ENIG\")\n\t\t\t(dielectric_constraints yes)\n\t\t\t(edge_connector bevelled)\n\t\t\t(edge_plating yes)\n\t\t)\n"),
        "{out}"
    );
}

#[test]
fn sublayers_are_kept_in_order() {
    let setup = "(stackup (layer \"dielectric 1\" (type \"prepreg\") (thickness 0.1) (material \"A\") addsublayer (thickness 0.2) (material \"B\") (dielectric_model djordjevic_sarkar)))";
    let b = read(20261031, setup);
    let item = &b.design_settings.stackup.items[0];
    assert_eq!(item.sublayers_count(), 2);
    assert_eq!(item.material(0), "A");
    assert_eq!(item.material(1), "B");
    assert_eq!(item.thickness(1), mm_to_iu(0.2));
    assert_eq!(item.dielectric_model(0), DielectricModel::Constant);
    assert_eq!(item.dielectric_model(1), DielectricModel::DjordjevicSarkar);
    let out = written_setup(setup);
    assert!(out.contains("(material \"A\")\n"), "{out}");
    assert!(
        out.contains("(dielectric_model constant) addsublayer\n"),
        "{out}"
    );
}

#[test]
fn an_empty_stackup_is_present_but_not_written() {
    let b = read(20261031, "(stackup)");
    assert!(b.design_settings.has_stackup);
    assert_eq!(b.design_settings.stackup.count(), 0);
    assert!(!written_setup("(stackup)").contains("(stackup"));
}

#[test]
fn a_board_with_no_stackup_gets_the_default_one_in_memory_only() {
    let b = read(20261031, "(pad_to_mask_clearance 0)");
    assert!(!b.design_settings.has_stackup);
    assert_eq!(b.design_settings.stackup.count(), 9);
    assert!(!written_setup("(pad_to_mask_clearance 0)").contains("(stackup"));
}

#[test]
fn an_odd_layer_in_a_stackup_is_refused() {
    let err = read_board(&board_text(
        20261031,
        "(stackup (layer \"F.Adhes\" (type \"x\")))",
    ))
    .unwrap_err();
    assert!(err.to_string().contains("layer_name"), "{err}");
}

#[test]
fn legacy_colours_gain_an_alpha() {
    let setup = "(stackup (layer \"F.SilkS\" (type \"Top Silk Screen\") (color \"#FFFFFF\")) (layer \"F.Mask\" (type \"Top Solder Mask\") (color \"#143324\")))";
    let old = read(20200101, setup);
    let items = &old.design_settings.stackup.items;
    assert_eq!(items[0].color(0), "#FFFFFFFF");
    assert_eq!(items[1].color(0), "#143324D4");
    // New files keep the colour as written.
    let new = read(20261031, setup);
    assert_eq!(new.design_settings.stackup.items[0].color(0), "#FFFFFF");
}

#[test]
fn plot_params_default_when_the_file_has_none() {
    let b = read(20261031, "(pad_to_mask_clearance 0)");
    let p = &b.design_settings.plot_params;
    assert_eq!(p.format, PlotFormat::Gerber);
    assert_eq!(p.drill_marks, DrillMarks::SmallDrillShape);
    assert_eq!(p.png_dpi, 300);
    assert_eq!(
        p.layer_selection.fmt_hex(),
        "00000000_00000000_55555555_5755f5ff"
    );
    // KiCad always writes the plot parameters.
    assert!(written_setup("(pad_to_mask_clearance 0)").contains("(pcbplotparams"));
}

#[test]
fn plot_params_are_read_clamped_and_skipped() {
    let setup = "(pcbplotparams (layerselection 0x00000000_00000000_00000000_00000003) (plot_on_all_layers_selection 0x00000000_00000000_00000000_00000001) (gerberprecision 3) (svgprecision 9) (pngdpi 10) (outputformat 4) (drillshape 2) (scaleselection 9) (mirror yes) (dxfimperialunits no) (dxfusepcbnewfont no) (outputdirectory \"out/\") (unknown_thing 1 2) (hpglpennumber 1))";
    let b = read(20261031, setup);
    let p = &b.design_settings.plot_params;
    assert_eq!(p.layer_selection, LayerSet(3));
    assert_eq!(p.plot_on_all_layers, LayerSet(1));
    assert_eq!(p.gerber_precision, 5);
    assert_eq!(p.svg_precision, 6);
    assert_eq!(p.png_dpi, 72);
    assert_eq!(p.format, PlotFormat::Pdf);
    assert_eq!(p.drill_marks, DrillMarks::FullDrillShape);
    assert_eq!(p.scale_selection, 4);
    assert!(p.mirror);
    assert_eq!(p.output_directory, "out/");
    let out = written_setup(setup);
    assert!(out.contains("(gerberprecision 5)"), "{out}");
    assert!(out.contains("(outputdirectory \"out/\")"), "{out}");
    assert!(out.contains("(dxfimperialunits no)"), "{out}");
    assert!(out.contains("(dxfusepcbnewfont no)"), "{out}");
    assert!(!out.contains("unknown_thing"), "{out}");
}

#[test]
fn a_legacy_layer_selection_is_renumbered() {
    // Legacy bits: F.Cu (0), B.Cu (31), F.SilkS (37) and Edge.Cuts (44).
    let legacy: u64 = 1 | (1 << 31) | (1 << 37) | (1 << 44);
    let setup = format!("(pcbplotparams (layerselection 0x{legacy:x}))");
    let b = read(20240101, &setup);
    let want = LayerSet::from_layers(&[
        PcbLayerId::F_CU,
        PcbLayerId::B_CU,
        PcbLayerId::F_SILKS,
        PcbLayerId::EDGE_CUTS,
    ]);
    assert_eq!(b.design_settings.plot_params.layer_selection, want);
    // A file at the current numbering is read as it stands.
    let b = read(20261031, &setup);
    assert_eq!(
        b.design_settings.plot_params.layer_selection,
        LayerSet(u128::from(legacy))
    );
}

#[test]
fn a_decimal_layer_selection_turns_all_copper_on() {
    let b = read(20170101, "(pcbplotparams (layerselection 12345))");
    let want = LayerSet::from_layers(&[PcbLayerId::F_SILKS, PcbLayerId::B_SILKS])
        | LayerSet::all_cu_mask();
    assert_eq!(b.design_settings.plot_params.layer_selection, want);
}

#[test]
fn legacy_viasonmask_sets_the_tenting() {
    let b = read(20200101, "(pcbplotparams (viasonmask yes))");
    assert!(!b.design_settings.tent_vias_front);
    assert!(!b.design_settings.tent_vias_back);
    assert_eq!(
        b.design_settings.plot_params.plot_via_on_mask_layer,
        Some(true)
    );
    // Never written back.
    assert!(!written_setup("(pcbplotparams (viasonmask yes))").contains("viasonmask"));
}

#[test]
fn excludeedgelayer_adds_the_edge_to_the_plot_on_all_layers_set() {
    let b = read(20200101, "(pcbplotparams (excludeedgelayer no))");
    assert!(
        b.design_settings
            .plot_params
            .plot_on_all_layers
            .contains(PcbLayerId::EDGE_CUTS)
    );
}

#[test]
fn bad_plot_params_are_refused() {
    for setup in [
        "(pcbplotparams (mirror maybe))",
        "(pcbplotparams (pngdpi lots))",
        "(pcbplotparams (layerselection foo))",
    ] {
        assert!(read_board(&board_text(20261031, setup)).is_err(), "{setup}");
    }
}

/// `StackupNotSpecifiedMaterialKeepsElectricalValues`: electrical values set on a layer whose
/// material is "Not specified" survive a save.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn stackup_values_survive_a_not_specified_material() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/issue22794.kicad_pcb");
    let mut board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let find = |b: &Board, t: BoardStackupItemType| {
        b.design_settings
            .stackup
            .items
            .iter()
            .position(|i| i.type_ == t)
            .unwrap()
    };
    let (mask, diel) = (
        find(&board, BoardStackupItemType::SolderMask),
        find(&board, BoardStackupItemType::Dielectric),
    );
    let items = &mut board.design_settings.stackup.items;
    assert!(!items[mask].has_material_value(0));
    items[mask].set_epsilon_r(3.8, 0);
    items[mask].set_loss_tangent(0.025, 0);
    items[diel].set_material(lf_board::board_stackup::NOT_SPECIFIED, 0);
    items[diel].set_epsilon_r(3.0, 0);
    items[diel].set_loss_tangent(0.004, 0);
    items[diel].set_spec_freq(10e9, 0);

    let reloaded = read_board(&write_board(&board).unwrap()).unwrap();
    let items = &reloaded.design_settings.stackup.items;
    let (mask, diel) = (
        &items[find(&reloaded, BoardStackupItemType::SolderMask)],
        &items[find(&reloaded, BoardStackupItemType::Dielectric)],
    );
    assert_eq!(mask.epsilon_r(0), 3.8);
    assert_eq!(mask.loss_tangent(0), 0.025);
    assert_eq!(diel.epsilon_r(0), 3.0);
    assert_eq!(diel.loss_tangent(0), 0.004);
    assert_eq!(diel.spec_freq(0), 10e9);
    assert!(!diel.has_material_value(0));
}

const TOLERANCES: &str = "(drill_symbol_profile (group_by size plating) (default_marks shapes_then_letters) (size 1.5) (width 0.15) (freeze_assignments no) (tolerance (plated 0.076 0.05) (non_plated 0.05 0.05) (drill non_plated 3.2 0.1 0) (drill plated 0.3 0.02 0.01)))";

#[test]
fn drill_tolerances_are_read_and_written() {
    let b = read(20261217, TOLERANCES);
    let profile = &b.design_settings.drill_symbol_profile;
    let tol = |plus: f64, minus: f64| lf_board::DrillTolerance {
        plus: mm_to_iu(plus),
        minus: mm_to_iu(minus),
    };
    assert_eq!(profile.plated_tolerance, Some(tol(0.076, 0.05)));
    assert_eq!(profile.non_plated_tolerance, Some(tol(0.05, 0.05)));
    assert_eq!(
        profile.tolerance_for(true, mm_to_iu(3.2)),
        Some(tol(0.1, 0.0))
    );
    assert_eq!(
        profile.tolerance_for(true, mm_to_iu(1.0)),
        Some(tol(0.05, 0.05))
    );
    assert_eq!(
        profile.tolerance_for(false, mm_to_iu(0.3)),
        Some(tol(0.02, 0.01))
    );
    let out = written_setup(TOLERANCES);
    assert!(
        out.contains("\t\t\t(tolerance\n\t\t\t\t(plated 0.076 0.05)\n\t\t\t\t(non_plated 0.05 0.05)\n\t\t\t\t(drill plated 0.3 0.02 0.01)\n\t\t\t\t(drill non_plated 3.2 0.1 0)\n\t\t\t)\n"),
        "{out}"
    );
}

#[test]
fn a_drill_tolerance_names_its_plating() {
    let setup = "(drill_symbol_profile (tolerance (drill npth 3.2 0.1 0)))";
    assert!(read_board(&board_text(20261217, setup)).is_err());
}
