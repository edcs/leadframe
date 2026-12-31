// Ported from KiCad: pcbnew/pcb_generator.h, pcbnew/pcb_generator.cpp (PCB_GENERATOR, Move, Rotate, Flip, Mirror, baseMirror), pcbnew/generators/pcb_tuning_pattern.h (PCB_TUNING_PATTERN::RequiresMembers, Move, Rotate, Flip, Mirror, baseMirror), pcbnew/generators/pcb_via_stack.cpp (PCB_VIA_STACK::Move, Rotate, Flip, Mirror), pcbnew/generators/pcb_via_stack.h (PCB_VIA_STACK::RequiresMembers), pcbnew/pcb_generator.h (PCB_GENERATOR_POLY::Rotate, Flip, Mirror), pcbnew/generators/pcb_via_stitch.h (PCB_VIA_STITCH::Move), pcbnew/generators_mgr.cpp (GENERATORS_MGR), pcbnew/generators/pcb_tuning_pattern.cpp (PCB_TUNING_PATTERN ctor, GetProperties, SetProperties, tuningFromString, tuningToString, sideFromString, sideToString, statusFromString, statusToString), pcbnew/generators/pcb_via_stack.cpp (PCB_VIA_STACK ctor, GetProperties, SetProperties, styleFromString, styleToString, layerFromName), pcbnew/generators/pcb_via_stitch.cpp (PCB_VIA_STITCH ctor, GetProperties, SetProperties, GetTemplateItems, SetTemplateItem), pcbnew/router/pns_meander.cpp (MEANDER_SETTINGS ctor, SetTargetLength, SetTargetLengthDelay, SetTargetSkew), include/string_any_map.h (STRING_ANY_MAP::get_to, get_to_iu, set, set_iu) @ 97647cd
// Deliberate differences: a generator keeps the properties its class would write, which is what `GetProperties()` returns after `SetProperties()` has read the file's map; the class fields behind them (meander settings, via stack layers, stitch grid) aren't modelled one by one. A property of the wrong type for its key counts as missing, where `wxAny::GetAs` converts between some types. The tuning pattern's `target_length` and `target_skew` start from 0 when the file has none, where KiCad passes an uninitialised local on. The via stitch's net names are kept as written: KiCad looks the net up on the board first, which gives the same name. A generator's name and type token are those of its class, not the file's, as KiCad's constructors set them. `Move` shifts the geometry held in the property map (origin, end, base lines, hops, outline); its members are arena items, which `Board::move_items` moves, and a tuning pattern is never in the middle of an edit, so it always takes its members along. `Rotate`, `Flip` and `Mirror` likewise change the property map here (a via stitching area's outline included, as `PCB_GENERATOR_POLY` transforms it) and leave the members to the board; a via stack's start and end layers are flipped through their names in the map.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::{EdaAngle, FlipDirection, ShapeLineChain, Vector2I, ki_round, mirror_point};

use crate::{Kiid, PcbLayerId, Via};

/// One value of a generator's property map: the types `format( const PCB_GENERATOR* )` writes.
#[derive(Debug, Clone, PartialEq)]
pub enum GeneratorValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Point(Vector2I),
    Chain(ShapeLineChain),
    /// Unitless integer pairs.
    Cells(Vec<Vector2I>),
}

/// The generator classes `GENERATORS_MGR` knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratorKind {
    TuningPattern,
    ViaStack,
    ViaStitch,
}

impl GeneratorKind {
    /// `GENERATORS_MGR::CreateFromType`: `meanders` is the 7.99 name of the tuning pattern.
    pub fn from_type(generator_type: &str) -> Option<GeneratorKind> {
        match generator_type {
            "tuning_pattern" | "meanders" => Some(GeneratorKind::TuningPattern),
            "via_stack" => Some(GeneratorKind::ViaStack),
            "via_stitch" => Some(GeneratorKind::ViaStitch),
            _ => None,
        }
    }

    /// `GENERATOR_TYPE`.
    pub fn type_token(self) -> &'static str {
        match self {
            GeneratorKind::TuningPattern => "tuning_pattern",
            GeneratorKind::ViaStack => "via_stack",
            GeneratorKind::ViaStitch => "via_stitch",
        }
    }

    /// `DISPLAY_NAME`, which the constructor sets as the generator's name.
    pub fn display_name(self) -> &'static str {
        match self {
            GeneratorKind::TuningPattern => "Tuning Pattern",
            GeneratorKind::ViaStack => "Microvia Stack",
            GeneratorKind::ViaStitch => "Via Stitching",
        }
    }

    /// `RequiresMembers`: a tuning pattern and a microvia stack mean nothing without their
    /// members, so a commit that leaves one empty removes it. Via stitching doesn't.
    pub fn requires_members(self) -> bool {
        matches!(self, GeneratorKind::TuningPattern | GeneratorKind::ViaStack)
    }

    /// `LayerFollowsMembers`.
    pub fn layer_follows_members(self) -> bool {
        self != GeneratorKind::ViaStack
    }
}

/// `PCB_GENERATOR`: a tuning pattern, via stack or via stitching area, written as
/// `(generated ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Generator {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub kind: GeneratorKind,
    pub layer: PcbLayerId,
    pub locked: bool,
    /// The UUIDs of the members, as the file gave them.
    pub members: Vec<Kiid>,
    /// `GetProperties()`, by name.
    pub properties: BTreeMap<String, GeneratorValue>,
    /// `GetTemplateItems()`: the via a via stitching area places.
    pub templates: Vec<(String, Via)>,
    pub custom_properties: BTreeMap<String, String>,
}

type Props = BTreeMap<String, GeneratorValue>;

/// `MEANDER_SETTINGS::DEFAULT_LENGTH_TOLERANCE`: 0.1 mm.
const LENGTH_TOLERANCE: i64 = 100_000;
/// `DEFAULT_DELAY_TOLERANCE`: 0.1 ps.
const DELAY_TOLERANCE: i64 = 100_000;
/// `LENGTH_UNCONSTRAINED` and `DELAY_UNCONSTRAINED`: a million mm or ps.
const UNCONSTRAINED: i64 = 1_000_000_000_000;
/// `SKEW_UNCONSTRAINED`.
const SKEW_UNCONSTRAINED: i32 = i32::MAX;
const IU_SCALE: f64 = 1e6;

fn get_bool(p: &Props, key: &str) -> Option<bool> {
    match p.get(key) {
        Some(GeneratorValue::Bool(b)) => Some(*b),
        _ => None,
    }
}

/// `get_to( key, int )`: a double converts by truncation.
fn get_int(p: &Props, key: &str) -> Option<i32> {
    match p.get(key) {
        Some(GeneratorValue::Number(n)) => Some(*n as i32),
        _ => None,
    }
}

fn get_text<'a>(p: &'a Props, key: &str) -> Option<&'a str> {
    match p.get(key) {
        Some(GeneratorValue::Text(s)) => Some(s),
        _ => None,
    }
}

fn get_point(p: &Props, key: &str) -> Option<Vector2I> {
    match p.get(key) {
        Some(GeneratorValue::Point(v)) => Some(*v),
        _ => None,
    }
}

fn get_chain(p: &Props, key: &str) -> Option<ShapeLineChain> {
    match p.get(key) {
        Some(GeneratorValue::Chain(c)) => Some(c.clone()),
        _ => None,
    }
}

/// `get_to_iu` into an `int`: the number times the scale, rounded as `KiROUND`.
fn get_iu(p: &Props, key: &str) -> Option<i32> {
    match p.get(key) {
        Some(GeneratorValue::Number(n)) => Some(ki_round(n * IU_SCALE)),
        _ => None,
    }
}

/// `get_to_iu` into a `long long`.
fn get_iu_i64(p: &Props, key: &str) -> Option<i64> {
    match p.get(key) {
        Some(GeneratorValue::Number(n)) => Some((n * IU_SCALE).round() as i64),
        _ => None,
    }
}

fn number(n: f64) -> GeneratorValue {
    GeneratorValue::Number(n)
}

/// `set_iu`: internal units back to millimetres.
fn iu(n: impl Into<f64>) -> GeneratorValue {
    GeneratorValue::Number(n.into() / IU_SCALE)
}

fn iu_i64(n: i64) -> GeneratorValue {
    GeneratorValue::Number(n as f64 / IU_SCALE)
}

fn text(s: impl Into<String>) -> GeneratorValue {
    GeneratorValue::Text(s.into())
}

/// `MINOPTMAX` of a length: `SetTargetLength( aOpt )` or `SetTargetLengthDelay( aOpt )`.
fn minoptmax_for(opt: i64, tolerance: i64) -> (i64, i64, i64) {
    if opt == UNCONSTRAINED {
        (0, opt, opt)
    } else {
        (opt - tolerance, opt, opt + tolerance)
    }
}

/// `SetTargetSkew( aOpt )`: the `MINOPTMAX<int>` takes `int`s, so the sums wrap.
fn skew_for(opt: i32) -> (i32, i32, i32) {
    if opt == SKEW_UNCONSTRAINED {
        (0, opt, opt)
    } else {
        (
            (i64::from(opt) - LENGTH_TOLERANCE) as i32,
            opt,
            (i64::from(opt) + LENGTH_TOLERANCE) as i32,
        )
    }
}

/// `SetProperties( file )` then `GetProperties()` for a `PCB_TUNING_PATTERN`.
fn tuning_pattern_properties(file: &Props) -> Props {
    let mut out = Props::new();
    let origin = get_point(file, "origin").unwrap_or_default();
    out.insert("origin".into(), GeneratorValue::Point(origin));

    let mode = match get_text(file, "tuning_mode") {
        Some("diff_pair") => "diff_pair",
        Some("diff_pair_skew") => "diff_pair_skew",
        _ => "single",
    };
    out.insert("tuning_mode".into(), text(mode));
    let side = match get_text(file, "initial_side") {
        Some("left") => "left",
        Some("right") => "right",
        _ => "default",
    };
    // `SetProperties` then calls `get_to( "side", m_initialSide )`, but `parseGENERATOR` stores
    // a number, a string or a bool, and wxAny converts none of them to the `MEANDER_SIDE`
    // enum, so `side` never overrides `initial_side`. kicad-cli's output confirms it.
    out.insert("initial_side".into(), text(side));
    let status = match get_text(file, "last_status") {
        Some("too_long") => "too_long",
        Some("too_short") => "too_short",
        _ => "tuned",
    };
    out.insert("last_status".into(), text(status));
    out.insert(
        "is_time_domain".into(),
        GeneratorValue::Bool(get_bool(file, "is_time_domain").unwrap_or(false)),
    );
    out.insert(
        "end".into(),
        GeneratorValue::Point(get_point(file, "end").unwrap_or(Vector2I::new(10_000_000, 0))),
    );
    out.insert(
        "corner_radius_percent".into(),
        number(f64::from(
            get_int(file, "corner_radius_percent").unwrap_or(80),
        )),
    );
    out.insert(
        "single_sided".into(),
        GeneratorValue::Bool(get_bool(file, "single_sided").unwrap_or(false)),
    );
    out.insert(
        "rounded".into(),
        GeneratorValue::Bool(get_bool(file, "rounded").unwrap_or(false)),
    );

    out.insert(
        "max_amplitude".into(),
        iu(get_iu(file, "max_amplitude").unwrap_or(1_000_000)),
    );
    out.insert(
        "min_amplitude".into(),
        iu(get_iu(file, "min_amplitude").unwrap_or(200_000)),
    );
    out.insert(
        "min_spacing".into(),
        iu(get_iu(file, "min_spacing").unwrap_or(600_000)),
    );

    // One `val` carries from key to key: a key the file lacks leaves the last value read.
    let mut val: i64 = 0;
    if let Some(v) = get_iu_i64(file, "target_length") {
        val = v;
    }
    let (mut min, opt, mut max) = minoptmax_for(val, LENGTH_TOLERANCE);
    if let Some(v) = get_iu_i64(file, "target_length_min") {
        val = v;
        min = v;
    }
    if let Some(v) = get_iu_i64(file, "target_length_max") {
        val = v;
        max = v;
    }
    out.insert("target_length_min".into(), iu_i64(min));
    out.insert("target_length".into(), iu_i64(opt));
    out.insert("target_length_max".into(), iu_i64(max));

    if let Some(v) = get_iu_i64(file, "target_delay") {
        val = v;
    }
    let (mut min, opt, mut max) = minoptmax_for(val, DELAY_TOLERANCE);
    if let Some(v) = get_iu_i64(file, "target_delay_min") {
        min = v;
    }
    if let Some(v) = get_iu_i64(file, "target_delay_max") {
        max = v;
    }
    out.insert("target_delay_min".into(), iu_i64(min));
    out.insert("target_delay".into(), iu_i64(opt));
    out.insert("target_delay_max".into(), iu_i64(max));

    let mut int_val: i32 = 0;
    if let Some(v) = get_iu(file, "target_skew") {
        int_val = v;
    }
    let (mut min, opt, mut max) = skew_for(int_val);
    if let Some(v) = get_iu(file, "target_skew_min") {
        min = v;
    }
    if let Some(v) = get_iu(file, "target_skew_max") {
        max = v;
    }
    out.insert("target_skew_min".into(), iu(min));
    out.insert("target_skew".into(), iu(opt));
    out.insert("target_skew_max".into(), iu(max));

    out.insert(
        "last_track_width".into(),
        iu(get_iu(file, "last_track_width").unwrap_or(0)),
    );
    out.insert(
        "last_diff_pair_gap".into(),
        iu(get_iu(file, "last_diff_pair_gap").unwrap_or(0)),
    );
    out.insert(
        "last_tuning_length".into(),
        iu_i64(get_iu_i64(file, "last_tuning_length").unwrap_or(0)),
    );
    out.insert(
        "last_netname".into(),
        text(get_text(file, "last_netname").unwrap_or("")),
    );
    out.insert(
        "override_custom_rules".into(),
        GeneratorValue::Bool(get_bool(file, "override_custom_rules").unwrap_or(false)),
    );
    if let Some(chain) = get_chain(file, "base_line") {
        out.insert("base_line".into(), GeneratorValue::Chain(chain));
    }
    if let Some(chain) = get_chain(file, "base_line_coupled") {
        out.insert("base_line_coupled".into(), GeneratorValue::Chain(chain));
    }
    out
}

/// `layerFromName`: a copper layer of the even numbers, else the fallback.
fn layer_from_name(name: &str, fallback: PcbLayerId) -> PcbLayerId {
    let layer = PcbLayerId::name_to_layer(name);
    if (0..PcbLayerId::COUNT).contains(&layer) && layer & 1 == 0 && PcbLayerId(layer).is_copper() {
        PcbLayerId(layer)
    } else {
        fallback
    }
}

/// `SetProperties( file )` then `GetProperties()` for a `PCB_VIA_STACK`, and the layer
/// `SetStartLayer` gives the stack.
fn via_stack_properties(file: &Props, layer: PcbLayerId) -> (Props, PcbLayerId) {
    let mut out = Props::new();
    out.insert(
        "origin".into(),
        GeneratorValue::Point(get_point(file, "origin").unwrap_or_default()),
    );
    let mut start = PcbLayerId::F_CU;
    let mut layer = layer;
    if let Some(name) = get_text(file, "start_layer") {
        start = layer_from_name(name, start);
        layer = start;
    }
    let mut end = PcbLayerId::IN1_CU;
    if let Some(name) = get_text(file, "end_layer") {
        end = layer_from_name(name, end);
    }
    out.insert("start_layer".into(), text(start.name()));
    out.insert("end_layer".into(), text(end.name()));
    let style = match get_text(file, "style") {
        Some("staggered") => "staggered",
        _ => "stacked",
    };
    out.insert("style".into(), text(style));
    out.insert(
        "filled".into(),
        GeneratorValue::Bool(get_bool(file, "filled").unwrap_or(true)),
    );
    out.insert(
        "capped".into(),
        GeneratorValue::Bool(get_bool(file, "capped").unwrap_or(false)),
    );
    out.insert(
        "use_netclass".into(),
        GeneratorValue::Bool(get_bool(file, "use_netclass").unwrap_or(false)),
    );
    out.insert(
        "preset".into(),
        text(get_text(file, "preset").unwrap_or("")),
    );
    out.insert("pitch".into(), iu(get_iu(file, "pitch").unwrap_or(0)));
    out.insert("via_size".into(), iu(get_iu(file, "via_size").unwrap_or(0)));
    out.insert(
        "via_drill".into(),
        iu(get_iu(file, "via_drill").unwrap_or(0)),
    );
    if let Some(chain) = get_chain(file, "hops") {
        out.insert("hops".into(), GeneratorValue::Chain(chain));
    }
    (out, layer)
}

/// `SetProperties( file )` then `GetProperties()` for a `PCB_VIA_STITCH`.
fn via_stitch_properties(file: &Props) -> Props {
    let mut out = Props::new();
    out.insert(
        "origin".into(),
        GeneratorValue::Point(get_point(file, "origin").unwrap_or_default()),
    );
    out.insert("pitch".into(), iu(get_iu(file, "pitch").unwrap_or(0)));
    out.insert(
        "layout".into(),
        number(f64::from(get_int(file, "layout").unwrap_or(0))),
    );
    out.insert(
        "mode".into(),
        number(f64::from(get_int(file, "mode").unwrap_or(0))),
    );
    out.insert(
        "seed".into(),
        number(f64::from(get_int(file, "seed").unwrap_or(0))),
    );
    out.insert(
        "origin_offset_x".into(),
        iu(get_iu(file, "origin_offset_x").unwrap_or(0)),
    );
    out.insert(
        "origin_offset_y".into(),
        iu(get_iu(file, "origin_offset_y").unwrap_or(0)),
    );
    for key in ["net_name", "guarded_net_name"] {
        if let Some(name) = get_text(file, key).filter(|n| !n.is_empty()) {
            out.insert(key.into(), text(name));
        }
    }
    // `std::set<VECTOR2I>`: ordered, no repeats.
    if let Some(GeneratorValue::Cells(cells)) = file.get("excluded_grid_cells") {
        let mut cells = cells.clone();
        cells.sort_by_key(|c| (c.x, c.y));
        cells.dedup();
        if !cells.is_empty() {
            out.insert("excluded_grid_cells".into(), GeneratorValue::Cells(cells));
        }
    }
    if let Some(chain) = get_chain(file, "excluded_positions") {
        let mut points = chain.points.clone();
        points.sort_by_key(|p| (p.x, p.y));
        points.dedup();
        if !points.is_empty() {
            let mut chain = ShapeLineChain::new();
            for p in points {
                chain.append(p);
            }
            out.insert("excluded_positions".into(), GeneratorValue::Chain(chain));
        }
    }
    if let Some(mut outline) = get_chain(file, "outline") {
        outline.set_closed(true);
        out.insert("outline".into(), GeneratorValue::Chain(outline));
    }
    out
}

impl Generator {
    /// The generator `GENERATORS_MGR::CreateFromType( kind )` makes, given the layer, the
    /// property map and the via template the file gave: `SetLayer`, `SetProperties` and
    /// `SetTemplateItem`, as `resolveGroups` calls them.
    pub fn from_file(
        kind: GeneratorKind,
        file_layer: PcbLayerId,
        file_properties: &BTreeMap<String, GeneratorValue>,
        template: Option<Via>,
    ) -> Generator {
        let (properties, layer) = match kind {
            GeneratorKind::TuningPattern => {
                (tuning_pattern_properties(file_properties), file_layer)
            }
            GeneratorKind::ViaStack => via_stack_properties(file_properties, file_layer),
            GeneratorKind::ViaStitch => (via_stitch_properties(file_properties), file_layer),
        };
        // A via stitching area always has its via template, a default one when the file has none.
        let templates = if kind == GeneratorKind::ViaStitch {
            let mut via = template.unwrap_or_default();
            via.is_free = true;
            vec![("via".to_string(), via)]
        } else {
            Vec::new()
        };
        Generator {
            uuid: None,
            kind,
            layer,
            locked: false,
            members: Vec::new(),
            properties,
            templates,
            custom_properties: BTreeMap::new(),
        }
    }

    /// Whether `Move` takes the members along: every generator's does but a via stitching
    /// area's, which moves only its outline and lets its next update place the vias again.
    pub fn moves_members(&self) -> bool {
        self.kind != GeneratorKind::ViaStitch
    }

    /// The points the class's `Move` shifts in the property map: a tuning pattern's origin,
    /// end and base lines; a via stack's origin and hops; a via stitching area's origin and
    /// outline.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        let (points, chains): (&[&str], &[&str]) = match self.kind {
            GeneratorKind::TuningPattern => {
                (&["origin", "end"], &["base_line", "base_line_coupled"])
            }
            GeneratorKind::ViaStack => (&["origin"], &["hops"]),
            GeneratorKind::ViaStitch => (&["origin"], &["outline"]),
        };
        for name in points {
            if let Some(GeneratorValue::Point(p)) = self.properties.get_mut(*name) {
                f(p);
            }
        }
        for name in chains {
            if let Some(GeneratorValue::Chain(c)) = self.properties.get_mut(*name) {
                c.for_each_point_mut(f);
            }
        }
    }

    /// The generator's own part of `Move` (`PCB_TUNING_PATTERN::Move`, `PCB_VIA_STACK::Move`,
    /// `PCB_VIA_STITCH::Move`): the geometry in its property map. The members are left to
    /// the board (see [`Generator::moves_members`]).
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.moved_points(&mut |p| *p = *p + offset);
    }

    /// The generator's own part of `Rotate` (`PCB_GENERATOR::Rotate`, with
    /// `PCB_TUNING_PATTERN::Rotate` and `PCB_VIA_STACK::Rotate`): the origin turns about
    /// `centre`, and so do a tuning pattern's end and base lines, a via stack's hops and a via
    /// stitching area's outline (`PCB_GENERATOR_POLY::Rotate`). The members are left to the
    /// board.
    pub(crate) fn rotate_own(&mut self, centre: Vector2I, angle: EdaAngle) {
        let r = |p: &mut Vector2I| *p = p.rotate_about(centre, angle);
        self.point_mut("origin", r);
        match self.kind {
            GeneratorKind::TuningPattern => {
                self.point_mut("end", r);
                for name in ["base_line", "base_line_coupled"] {
                    if let Some(GeneratorValue::Chain(c)) = self.properties.get_mut(name) {
                        c.rotate(angle, centre);
                    }
                }
            }
            GeneratorKind::ViaStack => {
                if let Some(GeneratorValue::Chain(c)) = self.properties.get_mut("hops") {
                    c.rotate(angle, centre);
                }
            }
            GeneratorKind::ViaStitch => {
                if let Some(GeneratorValue::Chain(c)) = self.properties.get_mut("outline") {
                    c.rotate(angle, centre);
                }
            }
        }
    }

    /// The point property `name`, if the generator has it, changed by `f`.
    fn point_mut(&mut self, name: &str, f: impl Fn(&mut Vector2I)) {
        if let Some(GeneratorValue::Point(p)) = self.properties.get_mut(name) {
            f(p);
        }
    }

    /// `PCB_GENERATOR::baseMirror`: the origin mirrors about `centre`.
    fn base_mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.point_mut("origin", |p| *p = mirror_point(*p, centre, direction));
    }

    /// `PCB_TUNING_PATTERN::baseMirror`: the origin mirrors; the base line mirrors and the
    /// origin and end become its first and last points; the coupled base line mirrors; and
    /// the meander starts on the other side, a default side becoming the right.
    fn tuning_base_mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.base_mirror(centre, direction);
        if let Some(GeneratorValue::Chain(c)) = self.properties.get_mut("base_line") {
            c.mirror(centre, direction);
            let ends = c.points.first().copied().zip(c.points.last().copied());
            if let Some((first, last)) = ends {
                self.point_mut("origin", |p| *p = first);
                self.point_mut("end", |p| *p = last);
            }
        }
        if let Some(GeneratorValue::Chain(c)) = self.properties.get_mut("base_line_coupled") {
            c.mirror(centre, direction);
        }
        let side = match self.properties.get("initial_side") {
            Some(GeneratorValue::Text(side)) if side == "right" => "left",
            _ => "right",
        };
        self.properties
            .insert("initial_side".into(), GeneratorValue::Text(side.into()));
    }

    /// The chain property `name`, if the generator has it, mirrored about `centre`.
    fn mirror_chain(&mut self, name: &str, centre: Vector2I, direction: FlipDirection) {
        if let Some(GeneratorValue::Chain(c)) = self.properties.get_mut(name) {
            c.mirror(centre, direction);
        }
    }

    /// A via stack's hops mirrored about `centre`.
    fn mirror_hops(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.mirror_chain("hops", centre, direction);
    }

    /// The generator's own part of `Mirror( centre, direction )` (`PCB_GENERATOR::Mirror`,
    /// with `PCB_TUNING_PATTERN::Mirror` and `PCB_VIA_STACK::Mirror`): the origin mirrors, a
    /// tuning pattern's base lines mirror as its `baseMirror` does, a via stack's hops mirror,
    /// and a via stitching area's outline mirrors (`PCB_GENERATOR_POLY::Mirror`). The members are left to the board, which mirrors them in between.
    pub(crate) fn mirror_own(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.base_mirror(centre, direction);
        match self.kind {
            GeneratorKind::TuningPattern => self.tuning_base_mirror(centre, direction),
            GeneratorKind::ViaStack => self.mirror_hops(centre, direction),
            GeneratorKind::ViaStitch => self.mirror_chain("outline", centre, direction),
        }
    }

    /// The generator's own part of `Flip` (`PCB_GENERATOR::Flip`, with
    /// `PCB_TUNING_PATTERN::Flip` and `PCB_VIA_STACK::Flip`): the origin mirrors and the
    /// generator takes the layer opposite `layer`, its `GetLayer()` (for a tuning pattern the
    /// layer of its first track). Then a tuning pattern mirrors its base lines as its
    /// `baseMirror` does, which mirrors the origin back first; a via stack mirrors its hops and
    /// flips its start and end layers; a via stitching area mirrors its outline
    /// (`PCB_GENERATOR_POLY::Flip`). The members are left to the board.
    pub(crate) fn flip_own(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        layer: PcbLayerId,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.base_mirror(centre, direction);
        self.layer = flip_layer(layer);
        match self.kind {
            GeneratorKind::TuningPattern => self.tuning_base_mirror(centre, direction),
            GeneratorKind::ViaStack => {
                self.mirror_hops(centre, direction);
                for (name, fallback) in [
                    ("start_layer", PcbLayerId::F_CU),
                    ("end_layer", PcbLayerId::IN1_CU),
                ] {
                    if let Some(GeneratorValue::Text(text)) = self.properties.get_mut(name) {
                        let flipped = flip_layer(layer_from_name(text, fallback));
                        *text = flipped.name();
                    }
                }
            }
            GeneratorKind::ViaStitch => self.mirror_chain("outline", centre, direction),
        }
    }

    /// `GetName`.
    pub fn name(&self) -> &'static str {
        self.kind.display_name()
    }

    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
