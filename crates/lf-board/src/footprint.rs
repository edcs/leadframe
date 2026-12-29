// Ported from KiCad: pcbnew/footprint.h, pcbnew/footprint.cpp (FOOTPRINT constructor, AddVariant, GetNextFieldOrdinal, SetStackupMode, IsNetTie), common/lib_id.cpp (LIB_ID::Parse, Format, HasIllegalChars, FixIllegalLibItemChars, GetLibIdForbiddenChars, GetLibFilenameForbiddenChars), common/jumper_group.cpp (JUMPER_GROUP::Make), include/case_insensitive_map.h, pcbnew/pcb_3d_body.h (EXTRUDED_3D_BODY), include/embedded_files.h @ e3efa3e
// Deliberate differences: a footprint lists its fields, drawings and pads by arena key, as the board lists its items. A dimension in the file format before 6.0, which isn't read, stays inside the footprint as a raw node with its place among the file's children. The footprint keeps the names of its component classes, as written, where KiCad resolves them to a class object shared across the board. An embedded file keeps the text of its data, which is checked when the board is read.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use lf_geom::{EdaAngle, TransformTrs, Vector2I};
use lf_sexpr::Node;

use crate::stroke_params::Color4;
use crate::{ItemId, Kiid, LayerSet, PcbLayerId};

/// `FOOTPRINT_ATTR_T`.
pub const FP_THROUGH_HOLE: u32 = 0x0001;
pub const FP_SMD: u32 = 0x0002;
pub const FP_EXCLUDE_FROM_POS_FILES: u32 = 0x0004;
pub const FP_EXCLUDE_FROM_BOM: u32 = 0x0008;
pub const FP_BOARD_ONLY: u32 = 0x0010;
pub const FP_JUST_ADDED: u32 = 0x0020;
pub const FP_DNP: u32 = 0x0040;
pub const FP_EXCLUDE_FROM_SIM: u32 = 0x0080;

/// `GetDefaultVariantName()`.
pub const DEFAULT_VARIANT_NAME: &str = "< Default >";

/// `GetLibIdForbiddenChars()`: what a library item name may not hold.
const LIB_ID_FORBIDDEN_CHARS: &str = "<>\"\\:\t\n\r";

/// `GetLibIdForbiddenChars()` plus the characters a file name forbids:
/// `GetLibFilenameForbiddenChars()`.
const LIB_FILENAME_FORBIDDEN_CHARS: &str = "<>\"\\:\t\n\r%$/?|*";

/// `LIB_ID`: a library nickname and an item name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibId {
    pub nickname: String,
    pub item_name: String,
}

impl LibId {
    /// `LIB_ID::Parse( aId, true )`: the nickname is what comes before the first colon. An item
    /// name holding a character a `LIB_ID` forbids (`HasIllegalChars`) has every character a
    /// file name forbids replaced with `_` (`FixIllegalLibItemChars`); any other name is kept.
    pub fn parse(id: &str) -> LibId {
        let (nickname, item) = match id.find(':') {
            Some(i) => (&id[..i], &id[i + 1..]),
            None => ("", id),
        };
        let item_name = if item.chars().any(|c| LIB_ID_FORBIDDEN_CHARS.contains(c)) {
            item.chars()
                .map(|c| {
                    if LIB_FILENAME_FORBIDDEN_CHARS.contains(c) {
                        '_'
                    } else {
                        c
                    }
                })
                .collect()
        } else {
            item.to_string()
        };
        LibId {
            nickname: nickname.to_string(),
            item_name,
        }
    }

    /// `LIB_ID::Format`.
    pub fn format(&self) -> String {
        if self.nickname.is_empty() {
            self.item_name.clone()
        } else {
            format!("{}:{}", self.nickname, self.item_name)
        }
    }
}

/// `FOOTPRINT_STACKUP`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FootprintStackup {
    /// A single inner layer (In1) that rule areas expand to every inner layer of the board.
    #[default]
    ExpandInnerLayers,
    /// The footprint names its own copper layers.
    CustomLayers,
}

/// `FOOTPRINT::FP_UNIT_INFO`: one unit of a multi-unit footprint and its pins.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FpUnitInfo {
    pub name: String,
    pub pins: Vec<String>,
}

/// `FOOTPRINT_VARIANT`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FootprintVariant {
    pub name: String,
    pub dnp: bool,
    pub excluded_from_bom: bool,
    pub excluded_from_sim: bool,
    pub excluded_from_pos_files: bool,
    /// Field values that differ in this variant, by field name.
    pub fields: BTreeMap<String, String>,
}

/// `wxString::CmpNoCase`: the characters compared lower-cased.
pub fn cmp_no_case(a: &str, b: &str) -> Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

/// `FP_3DMODEL`: a 3D model file placed on the footprint.
#[derive(Debug, Clone, PartialEq)]
pub struct Model3D {
    pub filename: String,
    /// Scale factors, x, y and z.
    pub scale: [f64; 3],
    /// Rotation in degrees.
    pub rotation: [f64; 3],
    /// Offset in millimetres.
    pub offset: [f64; 3],
    pub opacity: f64,
    pub show: bool,
}

impl Default for Model3D {
    fn default() -> Self {
        Model3D {
            filename: String::new(),
            scale: [1.0, 1.0, 1.0],
            rotation: [0.0; 3],
            offset: [0.0; 3],
            opacity: 1.0,
            show: true,
        }
    }
}

/// `EXTRUSION_MATERIAL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExtrusionMaterial {
    #[default]
    Plastic,
    Matte,
    Metal,
    Copper,
}

impl ExtrusionMaterial {
    pub fn token(self) -> &'static str {
        match self {
            ExtrusionMaterial::Plastic => "plastic",
            ExtrusionMaterial::Matte => "matte",
            ExtrusionMaterial::Metal => "metal",
            ExtrusionMaterial::Copper => "copper",
        }
    }
}

/// The layer an extruded body takes its outline from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyLayer {
    /// `UNDEFINED_LAYER`: worked out from the footprint.
    #[default]
    Auto,
    /// `UNSELECTED_LAYER`: the pads' bounding box.
    PadBbox,
    Layer(PcbLayerId),
}

/// `PCB_3D_BODY` holding an `EXTRUDED_3D_BODY`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtrudedBody {
    pub uuid: Option<Kiid>,
    pub height: i32,
    pub standoff: i32,
    pub layer: BodyLayer,
    /// `None` is `COLOR4D::UNSPECIFIED`.
    pub color: Option<Color4>,
    pub material: ExtrusionMaterial,
    pub show: bool,
    pub scale: [f64; 3],
    pub rotation: [f64; 3],
    pub offset: [f64; 3],
}

impl Default for ExtrudedBody {
    fn default() -> Self {
        ExtrudedBody {
            uuid: None,
            height: 0,
            standoff: 0,
            layer: BodyLayer::Auto,
            color: None,
            material: ExtrusionMaterial::Plastic,
            show: true,
            scale: [1.0, 1.0, 1.0],
            rotation: [0.0; 3],
            offset: [0.0; 3],
        }
    }
}

/// `EMBEDDED_FILES::EMBEDDED_FILE::FILE_TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EmbeddedFileType {
    Datasheet,
    Font,
    Model,
    Worksheet,
    #[default]
    Other,
}

impl EmbeddedFileType {
    pub fn token(self) -> &'static str {
        match self {
            EmbeddedFileType::Datasheet => "datasheet",
            EmbeddedFileType::Font => "font",
            EmbeddedFileType::Model => "model",
            EmbeddedFileType::Worksheet => "worksheet",
            EmbeddedFileType::Other => "other",
        }
    }
}

/// `EMBEDDED_FILES::EMBEDDED_FILE`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EmbeddedFile {
    pub name: String,
    pub file_type: EmbeddedFileType,
    /// The compressed, base64-encoded data without the bars the file puts around it; empty when
    /// the file had none.
    pub data: String,
    /// `data_hash`: the MMH3 hash of the decompressed data once the file is read, otherwise as
    /// the file gave it.
    pub checksum: String,
}

/// `EMBEDDED_FILES`: a board's or footprint's own files, by name.
pub type EmbeddedFiles = BTreeMap<String, EmbeddedFile>;

/// `FOOTPRINT`.
#[derive(Debug, Clone, PartialEq)]
pub struct Footprint {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub fpid: LibId,
    pub locked: bool,
    pub placed: bool,
    /// `F_Cu` or `B_Cu`.
    pub layer: PcbLayerId,
    /// Places the library-frame children on the board: position, orientation (in
    /// `(-180, 180]`) and scale.
    pub transform: TransformTrs,
    pub lib_description: String,
    pub keywords: String,
    pub height: i32,
    /// The fields (`PCB_FIELD`), by arena key: Reference, Value, Datasheet and Description,
    /// then the user fields in the order they were added.
    pub fields: Vec<ItemId>,
    /// Texts, text boxes and shapes, by arena key, in file order.
    pub drawings: Vec<ItemId>,
    /// The footprint's pads, by arena key.
    pub pads: Vec<ItemId>,
    /// The footprint's zones (`m_zones`), by arena key, in file order. They are stored in the
    /// library frame.
    pub zones: Vec<ItemId>,
    /// The footprint's points (`m_points`), by arena key, in file order.
    pub points: Vec<ItemId>,
    /// The footprint's groups (`m_groups`), by arena key, in file order.
    pub groups: Vec<ItemId>,
    /// The footprint's geometric constraints (`m_constraints`), by arena key, in file order.
    pub constraints: Vec<ItemId>,
    pub filters: String,
    /// The names of the component classes the footprint is in, as `(component_classes ...)`
    /// lists them.
    pub component_classes: Vec<String>,
    /// `KIID_PATH::AsString` steps, each a UUID as text.
    pub path: Vec<String>,
    pub sheetname: String,
    pub sheetfile: String,
    pub unit_info: Vec<FpUnitInfo>,
    pub local_solder_mask_margin: Option<i32>,
    pub local_solder_paste_margin: Option<i32>,
    pub local_solder_paste_margin_ratio: Option<f64>,
    pub local_clearance: Option<i32>,
    /// `ZONE_CONNECTION` as its number: -1 inherits.
    pub zone_connection: i32,
    /// `FOOTPRINT_ATTR_T` flags.
    pub attributes: u32,
    pub allow_missing_courtyard: bool,
    pub allow_soldermask_bridges: bool,
    pub stackup_mode: FootprintStackup,
    pub stackup_layers: LayerSet,
    pub private_layers: LayerSet,
    pub net_tie_pad_groups: Vec<String>,
    pub duplicate_pad_numbers_are_jumpers: bool,
    /// `JUMPER_GROUP_SET`: each group a sorted set of pad names, never empty.
    pub jumper_pad_groups: Vec<BTreeSet<String>>,
    /// Kept sorted by name without regard to case, as KiCad's `CASE_INSENSITIVE_MAP` is.
    pub variants: Vec<FootprintVariant>,
    pub embedded_fonts: bool,
    /// By name, as `EMBEDDED_FILES` keeps them.
    pub embedded_files: BTreeMap<String, EmbeddedFile>,
    pub body: Option<ExtrudedBody>,
    pub models: Vec<Model3D>,
    pub custom_properties: BTreeMap<String, String>,
    /// Children of families not typed yet, each with its index among the file's children.
    pub raw: Vec<(usize, Node)>,
}

impl Default for Footprint {
    /// `FOOTPRINT( nullptr )` without its fields, which the caller adds as arena items.
    fn default() -> Self {
        Footprint {
            uuid: None,
            fpid: LibId::default(),
            locked: false,
            placed: false,
            layer: PcbLayerId::F_CU,
            transform: TransformTrs::default(),
            lib_description: String::new(),
            keywords: String::new(),
            height: 0,
            fields: Vec::new(),
            drawings: Vec::new(),
            pads: Vec::new(),
            zones: Vec::new(),
            points: Vec::new(),
            groups: Vec::new(),
            constraints: Vec::new(),
            filters: String::new(),
            component_classes: Vec::new(),
            path: Vec::new(),
            sheetname: String::new(),
            sheetfile: String::new(),
            unit_info: Vec::new(),
            local_solder_mask_margin: None,
            local_solder_paste_margin: None,
            local_solder_paste_margin_ratio: None,
            local_clearance: None,
            zone_connection: -1,
            attributes: 0,
            allow_missing_courtyard: false,
            allow_soldermask_bridges: false,
            stackup_mode: FootprintStackup::ExpandInnerLayers,
            stackup_layers: LayerSet::from_layers(&[
                PcbLayerId::F_CU,
                PcbLayerId::IN1_CU,
                PcbLayerId::B_CU,
            ]),
            private_layers: LayerSet::new(),
            net_tie_pad_groups: Vec::new(),
            duplicate_pad_numbers_are_jumpers: false,
            jumper_pad_groups: Vec::new(),
            variants: Vec::new(),
            embedded_fonts: false,
            embedded_files: BTreeMap::new(),
            body: None,
            models: Vec::new(),
            custom_properties: BTreeMap::new(),
            raw: Vec::new(),
        }
    }
}

impl Footprint {
    /// Whether `other` is this footprint with only the children it lists changed: every value
    /// of its own, its placement among them, is the same. An edit that adds or removes children
    /// and nothing else gives such a pair, and what reads only the footprint's own values and
    /// each child can then follow just the children that came or went.
    pub fn same_apart_from_children(&self, other: &Footprint) -> bool {
        // Every field is named, so a new one has to be placed here, on one side or the other.
        let Footprint {
            uuid,
            fpid,
            locked,
            placed,
            layer,
            transform,
            lib_description,
            keywords,
            height,
            fields: _,
            drawings: _,
            pads: _,
            zones: _,
            points: _,
            groups: _,
            constraints: _,
            filters,
            component_classes,
            path,
            sheetname,
            sheetfile,
            unit_info,
            local_solder_mask_margin,
            local_solder_paste_margin,
            local_solder_paste_margin_ratio,
            local_clearance,
            zone_connection,
            attributes,
            allow_missing_courtyard,
            allow_soldermask_bridges,
            stackup_mode,
            stackup_layers,
            private_layers,
            net_tie_pad_groups,
            duplicate_pad_numbers_are_jumpers,
            jumper_pad_groups,
            variants,
            embedded_fonts,
            embedded_files,
            body,
            models,
            custom_properties,
            raw,
        } = self;
        *uuid == other.uuid
            && *fpid == other.fpid
            && *locked == other.locked
            && *placed == other.placed
            && *layer == other.layer
            && *transform == other.transform
            && *lib_description == other.lib_description
            && *keywords == other.keywords
            && *height == other.height
            && *filters == other.filters
            && *component_classes == other.component_classes
            && *path == other.path
            && *sheetname == other.sheetname
            && *sheetfile == other.sheetfile
            && *unit_info == other.unit_info
            && *local_solder_mask_margin == other.local_solder_mask_margin
            && *local_solder_paste_margin == other.local_solder_paste_margin
            && *local_solder_paste_margin_ratio == other.local_solder_paste_margin_ratio
            && *local_clearance == other.local_clearance
            && *zone_connection == other.zone_connection
            && *attributes == other.attributes
            && *allow_missing_courtyard == other.allow_missing_courtyard
            && *allow_soldermask_bridges == other.allow_soldermask_bridges
            && *stackup_mode == other.stackup_mode
            && *stackup_layers == other.stackup_layers
            && *private_layers == other.private_layers
            && *net_tie_pad_groups == other.net_tie_pad_groups
            && *duplicate_pad_numbers_are_jumpers == other.duplicate_pad_numbers_are_jumpers
            && *jumper_pad_groups == other.jumper_pad_groups
            && *variants == other.variants
            && *embedded_fonts == other.embedded_fonts
            && *embedded_files == other.embedded_files
            && *body == other.body
            && *models == other.models
            && *custom_properties == other.custom_properties
            && *raw == other.raw
    }

    /// The children the footprint lists, every kind, in the order of its lists.
    pub fn children(&self) -> impl Iterator<Item = &ItemId> {
        self.fields
            .iter()
            .chain(&self.drawings)
            .chain(&self.pads)
            .chain(&self.zones)
            .chain(&self.points)
            .chain(&self.groups)
            .chain(&self.constraints)
    }

    /// `GetPosition`.
    pub fn position(&self) -> Vector2I {
        self.transform.translate
    }

    /// `GetOrientation`.
    pub fn orientation(&self) -> EdaAngle {
        self.transform.rotate
    }

    /// `IsFlipped`: on the back.
    pub fn is_flipped(&self) -> bool {
        self.layer == PcbLayerId::B_CU
    }

    pub fn is_dnp(&self) -> bool {
        self.attributes & FP_DNP != 0
    }

    pub fn is_excluded_from_bom(&self) -> bool {
        self.attributes & FP_EXCLUDE_FROM_BOM != 0
    }

    pub fn is_excluded_from_sim(&self) -> bool {
        self.attributes & FP_EXCLUDE_FROM_SIM != 0
    }

    pub fn is_excluded_from_pos_files(&self) -> bool {
        self.attributes & FP_EXCLUDE_FROM_POS_FILES != 0
    }

    /// `IsNetTie`.
    pub fn is_net_tie(&self) -> bool {
        self.net_tie_pad_groups.iter().any(|g| !g.is_empty())
    }

    /// `SetStackupMode`: going back to the expanded mode resets the layers.
    pub fn set_stackup_mode(&mut self, mode: FootprintStackup) {
        self.stackup_mode = mode;
        if mode == FootprintStackup::ExpandInnerLayers {
            self.stackup_layers =
                LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::IN1_CU, PcbLayerId::B_CU]);
        }
    }

    /// `AddVariant`: the variant with this name, made from the footprint's own flags when it is
    /// new. `None` for an empty name or the default variant's.
    pub fn add_variant(&mut self, name: &str) -> Option<&mut FootprintVariant> {
        if name.is_empty() || cmp_no_case(name, DEFAULT_VARIANT_NAME) == Ordering::Equal {
            return None;
        }
        let at = match self
            .variants
            .binary_search_by(|v| cmp_no_case(&v.name, name))
        {
            Ok(i) => i,
            Err(i) => {
                let variant = FootprintVariant {
                    name: name.to_string(),
                    dnp: self.is_dnp(),
                    excluded_from_bom: self.is_excluded_from_bom(),
                    excluded_from_sim: self.is_excluded_from_sim(),
                    excluded_from_pos_files: self.is_excluded_from_pos_files(),
                    fields: BTreeMap::new(),
                };
                self.variants.insert(i, variant);
                i
            }
        };
        self.variants.get_mut(at)
    }

    /// `JUMPER_GROUP_SET::Add( names )`: blank names are dropped, and a group left empty isn't
    /// added.
    pub fn add_jumper_pad_group(&mut self, mut names: BTreeSet<String>) {
        names.retain(|n| !n.is_empty());
        if !names.is_empty() {
            self.jumper_pad_groups.push(names);
        }
    }

    /// Raw sub-nodes this item still holds: the children of families not typed yet.
    pub fn raw_node_count(&self) -> usize {
        self.raw.len()
    }

    /// The head of each raw sub-node, in file order.
    pub fn raw_node_heads(&self) -> Vec<String> {
        self.raw.iter().map(|(_, n)| raw_head(n)).collect()
    }
}

/// The head of a raw node, or `(atom)` for one that isn't a list.
pub(crate) fn raw_head(node: &Node) -> String {
    node.head().unwrap_or("(atom)").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_footprint_with_other_children_is_the_same_apart_from_them() {
        let key = |n: u32| Kiid::from_name(&n.to_string());
        let a = Footprint {
            pads: vec![key(1), key(2)],
            ..Footprint::default()
        };
        let mut b = a.clone();
        b.pads.remove(0);
        b.drawings.push(key(3));
        assert!(a.same_apart_from_children(&b));
        assert_eq!(b.children().copied().collect::<Vec<_>>(), [key(3), key(2)]);
        b.transform.translate.x += 1;
        assert!(!a.same_apart_from_children(&b));
        let mut c = a.clone();
        c.jumper_pad_groups.push(["1".to_string()].into());
        assert!(!a.same_apart_from_children(&c));
    }

    #[test]
    fn lib_ids_split_at_the_first_colon_and_fix_the_item_name() {
        let id = LibId::parse("Lib:Name:With/Bad?");
        assert_eq!(id.nickname, "Lib");
        assert_eq!(id.item_name, "Name_With_Bad_");
        assert_eq!(id.format(), "Lib:Name_With_Bad_");
        assert_eq!(LibId::parse("Bare").format(), "Bare");
        // Only a character a LIB_ID forbids makes the name need fixing.
        assert_eq!(LibId::parse("Lib:R_10%/1$*").item_name, "R_10%/1$*");
    }

    #[test]
    fn variants_are_case_insensitive_and_start_from_the_footprint() {
        let mut fp = Footprint {
            attributes: FP_DNP,
            ..Footprint::default()
        };
        assert!(fp.add_variant("< default >").is_none());
        assert!(fp.add_variant("").is_none());
        fp.add_variant("b").unwrap();
        let a = fp.add_variant("A").unwrap();
        assert!(a.dnp);
        a.dnp = false;
        assert!(!fp.add_variant("a").unwrap().dnp);
        let names: Vec<&str> = fp.variants.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["A", "b"]);
    }

    #[test]
    fn empty_jumper_groups_are_dropped() {
        let mut fp = Footprint::default();
        fp.add_jumper_pad_group(BTreeSet::from([String::new()]));
        fp.add_jumper_pad_group(BTreeSet::from(["2".to_string(), "1".to_string()]));
        assert_eq!(fp.jumper_pad_groups.len(), 1);
        assert_eq!(
            fp.jumper_pad_groups[0].iter().collect::<Vec<_>>(),
            ["1", "2"]
        );
    }
}
