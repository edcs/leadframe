//! The board model (ported from KiCad's pcbnew BOARD and BOARD_ITEM family).
//!
//! A [`Board`] holds its top-level children in file order. Each child is either a typed item,
//! stored in the board's arena and referred to by its [`ItemId`], or a raw S-expression node
//! kept as read until its item family is typed.

pub mod align_distribute;
pub mod arena;
pub mod bitmap_mirror;
pub mod board;
pub mod board_index;
pub mod board_item;
pub mod board_stackup;
pub mod bounding_box;
pub mod css_color;
pub mod design_settings;
pub mod drill_chart_model;
pub mod drill_enumerator;
pub mod drill_markers;
pub mod drill_operation;
pub mod drill_symbol_assigner;
pub mod eda_text;
pub mod effective_shape;
pub mod flashing;
pub mod font;
pub mod footprint;
pub mod footprint_defaults;
pub mod footprint_parity;
pub mod footprint_transform;
pub mod hit_test;
pub mod item_box;
pub mod item_layers;
pub mod item_move;
pub mod item_transform;
pub mod kiid;
pub mod layer;
pub mod line_ending;
pub mod net_bus;
pub mod net_settings;
pub mod netinfo;
pub mod outline_text;
pub mod pad;
pub mod pad_shape;
pub mod padstack;
pub mod page_info;
pub mod pcb_barcode;
pub mod pcb_constraint;
pub mod pcb_dimension;
pub mod pcb_dimension_transform;
pub mod pcb_dimension_update;
pub mod pcb_drill_chart;
pub mod pcb_drill_map;
pub mod pcb_field;
pub mod pcb_generated_table;
pub mod pcb_generator;
pub mod pcb_group;
pub mod pcb_plot_params;
pub mod pcb_point;
pub mod pcb_reference_image;
pub mod pcb_shape;
pub mod pcb_table;
pub mod pcb_target;
pub mod pcb_text;
pub mod pcb_textbox;
pub mod pcb_track;
pub mod project;
pub mod selection;
pub mod shape_line_endings;
pub mod solder_mask;
pub mod stroke_params;
pub mod teardrop;
pub mod text_vars;
pub mod threads;
pub mod title_block;
pub mod typeinfo;
pub mod zone;

pub use arena::Arena;
pub use board::{Board, BoardChild, BoardEmbedded, BoardError, BoardSetup, Header, Variant};
pub use board_index::BoardIndex;
pub use board_item::BoardItem;
pub use board_stackup::{
    BoardStackup, BoardStackupItem, BoardStackupItemType, DielectricModel, DielectricPrms,
    EdgeConnectorConstraints,
};
pub use bounding_box::bounding_box;
pub use design_settings::{
    BoardDesignSettings, DrillGroupKey, DrillMarkMode, DrillMarkPolicy, DrillSymbolAssignment,
    DrillSymbolProfile, DrillTolerance, LAYER_CLASS_COUNT, LayerClass, LegacyDesignSettings,
    NetSettings, ZoneLayerProperties,
};
pub use eda_text::{
    DynOutlineFont, EdaText, FontFile, FontResolver, HorizAlign, OutlineFont, RenderCache,
    TextAttributes, VertAlign,
};
pub use effective_shape::{Flash, effective_shape};
pub use flashing::{Flashing, pad_flashes, via_flashes};
pub use footprint::{
    BodyLayer, EmbeddedFile, EmbeddedFileType, EmbeddedFiles, ExtrudedBody, ExtrusionMaterial,
    Footprint, FootprintStackup, FootprintVariant, FpUnitInfo, LibId, Model3D,
};
pub use item_transform::ItemTransform;
pub use kiid::{ItemId, Kiid};
pub use layer::{LayerDef, LayerSet, LayerTable, LayerType, PcbLayerId};
pub use netinfo::NetInfo;
pub use outline_text::{FontsUsed, RelayoutReport, TextPlacement, text_placement};
pub use pad::{Pad, PadAttrib, PadProp, PadSimElectricalType};
pub use padstack::{
    BackdrillMode, CopperLayerProps, CustomShapeZoneMode, DrillProps, DrillShape, DrillSpan,
    MaskLayerProps, PadPrimitive, PadShape, Padstack, PadstackMode, PostMachiningMode,
    PostMachiningProps, ShapeProps, UnconnectedLayerMode,
};
pub use page_info::{PageInfo, PageSizeType};
pub use pcb_barcode::{Barcode, BarcodeEcc, BarcodeKind};
pub use pcb_constraint::{Constraint, ConstraintAnchor, ConstraintMember, ConstraintType};
pub use pcb_dimension::{ArrowDirection, DimOrientation, DimUnits, Dimension, DimensionKind};
pub use pcb_drill_chart::{
    ColumnDef, DRILL_CHART_COLUMNS, DRILL_CHART_DEFAULT_PRECISION, DRILL_CHART_DEFAULT_UNITS,
    DrillChart, DrillChartContent, DrillChartFilter, GeneratedAlign, GeneratedColumn,
    GeneratedUnits, column_token, find_column, find_column_token, format_generated_table_length,
    validate_columns,
};
pub use pcb_drill_map::{DrillMap, is_documentation_layer};
pub use pcb_field::{Field, FieldId};
pub use pcb_generated_table::{GeneratedContent, GeneratedRow, GeneratedTableRefresh};
pub use pcb_generator::{Generator, GeneratorKind, GeneratorValue};
pub use pcb_group::Group;
pub use pcb_plot_params::{
    DrillMarks, DxfOutlineMode, DxfUnits, PcbPlotParams, PlotFormat, PlotTextMode,
};
pub use pcb_point::{Point, cmp_points};
pub use pcb_reference_image::ReferenceImage;
pub use pcb_shape::{Ellipse, FillMode, Shape, ShapeKind};
pub use pcb_table::{Table, TableCell};
pub use pcb_target::Target;
pub use pcb_text::Text;
pub use pcb_textbox::TextBox;
pub use pcb_track::{Arc, Track, Via, ViaType, ZoneLayerOverride};
pub use project::{NetClass, ProjectSettings};
pub use stroke_params::{Color4, LineEnding, LineEndingStyle, LineStyle, Stroke};
pub use teardrop::TeardropParameters;
pub use title_block::TitleBlock;
pub use typeinfo::KicadT;
pub use zone::{
    CornerSmoothing, IslandRemovalMode, PlacementSource, RepeatLayoutOptions, TeardropType,
    ThievingPattern, ThievingSettings, Zone, ZoneBorderDisplayStyle, ZoneConnection, ZoneFillMode,
    cmp_zones,
};
