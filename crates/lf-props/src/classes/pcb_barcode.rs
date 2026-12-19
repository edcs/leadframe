// Ported from KiCad: pcbnew/pcb_barcode.cpp (PCB_BARCODE_DESC, SetTextSize, GetTextSize, SetBarcodeWidth, SetBarcodeHeight, SetBarcodeKind, SetKind, SetErrorCorrection, SetBarcodeErrorCorrection), pcbnew/pcb_barcode.h (SetBarcodeText, SetShowText, GetOrientation, SetOrientation, SetMarginX, SetMarginY, SetIsKnockout, KeepSquare) @ 2608f6001b
// Deliberate differences: the barcode's symbol is drawn from these settings when it is shown, so no setter assembles it (`AssembleBarcode`). `Text Size`, `Width`, `Height` and the margins are `PT_COORD` values with no origin transform, so they read as lengths, not as points in the frame. `Error Correction` offers `H (High)` for a micro QR code too, which `SetErrorCorrection` turns into `Q (Quartile)`, as KiCad's choice list leaves it out.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_BARCODE`'s properties, and the barcode table.

use lf_board::{Barcode, BarcodeEcc, BarcodeKind, Board, BoardItem, ItemId};
use lf_geom::IU_PER_MM;

use crate::classes::board_item::{self, owner_transform};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{
    PropValue, as_bool, as_number, as_text, choice, choice_name, length, length_iu,
};

const CLASS: &str = "PCB_BARCODE";
const GROUP: &str = "Barcode Properties";

/// `ENUM_MAP<BARCODE_T>`.
pub const KINDS: &[&str] = &[
    "CODE_39",
    "CODE_128",
    "DATA_MATRIX",
    "QR_CODE",
    "MICRO_QR_CODE",
];
const KIND_VALUES: &[BarcodeKind] = &[
    BarcodeKind::Code39,
    BarcodeKind::Code128,
    BarcodeKind::DataMatrix,
    BarcodeKind::QrCode,
    BarcodeKind::MicroQrCode,
];
/// `ENUM_MAP<BARCODE_ECC_T>`.
pub const ECCS: &[&str] = &["L (Low)", "M (Medium)", "Q (Quartile)", "H (High)"];
const ECC_VALUES: &[BarcodeEcc] = &[BarcodeEcc::L, BarcodeEcc::M, BarcodeEcc::Q, BarcodeEcc::H];

fn read(item: &BoardItem, f: impl FnOnce(&Barcode) -> PropValue) -> PropValue {
    match item {
        BoardItem::Barcode(b) => f(b),
        _ => PropValue::Unset,
    }
}

/// `KeepSquare`.
fn keep_square(b: &Barcode) -> bool {
    matches!(
        b.kind,
        BarcodeKind::QrCode | BarcodeKind::MicroQrCode | BarcodeKind::DataMatrix
    )
}

/// `SetErrorCorrection`: a micro QR code has no `H`.
fn set_ecc(b: &mut Barcode, ecc: BarcodeEcc) {
    b.ecc = if b.kind == BarcodeKind::MicroQrCode && ecc == BarcodeEcc::H {
        BarcodeEcc::Q
    } else {
        ecc
    };
}

macro_rules! setter {
    ($name:ident, |$b:ident, $v:ident, $board:ident, $id:ident| $body:block) => {
        #[allow(unused_variables)]
        fn $name(
            $board: &Board,
            $id: &ItemId,
            item: &mut BoardItem,
            $v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let $b = match item {
                BoardItem::Barcode(b) => b,
                _ => return Err(board_item::unported(item)),
            };
            $body
            Ok(())
        }
    };
}

fn get_text(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| PropValue::Text(b.text.clone()))
}
setter!(set_text, |b, v, _b, _i| {
    b.text = as_text(&TEXT, &v)?.to_string();
});

fn get_show_text(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| PropValue::Bool(b.show_text))
}
setter!(set_show_text, |b, v, _b, _i| {
    b.show_text = as_bool(&SHOW_TEXT, &v)?;
});

fn get_text_size(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| length(b.text_height))
}
setter!(set_text_size, |b, v, _b, _i| {
    b.set_text_size(length_iu(&TEXT_SIZE, &v)?);
});

fn get_width(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| length(b.width))
}
// `SetBarcodeWidth`: a square code keeps its height equal.
setter!(set_width, |b, v, _b, _i| {
    b.width = length_iu(&WIDTH, &v)?;
    if keep_square(b) {
        b.height = b.width;
    }
});

fn get_height(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| length(b.height))
}
setter!(set_height, |b, v, _b, _i| {
    b.height = length_iu(&HEIGHT, &v)?;
    if keep_square(b) {
        b.width = b.height;
    }
});

/// `GetOrientation`: the board angle in degrees.
fn get_orientation(board: &Board, id: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    let t = owner_transform(board, id);
    read(item, |b| {
        PropValue::Number(b.angle(t.as_ref()).as_degrees())
    })
}
setter!(set_orientation, |b, v, board, id| {
    let degrees = as_number(&ORIENTATION, &v)?;
    if !degrees.is_finite() {
        return Err(PropError::BadValue(
            "Orientation takes a finite number".into(),
        ));
    }
    b.set_orientation(owner_transform(board, id).as_ref(), degrees);
});

fn get_kind(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| choice_name(KINDS, KIND_VALUES, &b.kind))
}
// `SetBarcodeKind`: a micro QR code drops `H` to `Q`.
setter!(set_kind, |b, v, _b, _i| {
    b.kind = choice(&KIND, KIND_VALUES, &v)?;
    let ecc = b.ecc;
    set_ecc(b, ecc);
});

fn get_ecc(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| choice_name(ECCS, ECC_VALUES, &b.ecc))
}
setter!(set_ecc_prop, |b, v, _b, _i| {
    let ecc = choice(&ERROR_CORRECTION, ECC_VALUES, &v)?;
    set_ecc(b, ecc);
});

fn get_knockout(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| PropValue::Bool(b.knockout))
}
setter!(set_knockout, |b, v, _b, _i| {
    b.knockout = as_bool(&KNOCKOUT, &v)?;
});

/// `SetMarginX` and `SetMarginY` keep a margin of at least 1 mm.
fn min_margin(iu: i32) -> i32 {
    iu.max(IU_PER_MM as i32)
}

fn get_margin_x(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| length(b.margin.x))
}
setter!(set_margin_x, |b, v, _b, _i| {
    b.margin.x = min_margin(length_iu(&MARGIN_X, &v)?);
});

fn get_margin_y(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |b| length(b.margin.y))
}
setter!(set_margin_y, |b, v, _b, _i| {
    b.margin.y = min_margin(length_iu(&MARGIN_Y, &v)?);
});

fn is_qr(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    matches!(item, BoardItem::Barcode(b)
        if matches!(b.kind, BarcodeKind::QrCode | BarcodeKind::MicroQrCode))
}

fn has_knockout(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    matches!(item, BoardItem::Barcode(b) if b.knockout)
}

pub static TEXT: PropertyDesc =
    PropertyDesc::new("Text", GROUP, CLASS, PropType::Text, get_text).with_set(set_text);
pub static SHOW_TEXT: PropertyDesc =
    PropertyDesc::new("Show Text", GROUP, CLASS, PropType::Bool, get_show_text)
        .with_set(set_show_text);
pub static TEXT_SIZE: PropertyDesc =
    PropertyDesc::new("Text Size", GROUP, CLASS, PropType::Coord, get_text_size)
        .with_set(set_text_size);
pub static WIDTH: PropertyDesc =
    PropertyDesc::new("Width", GROUP, CLASS, PropType::Coord, get_width).with_set(set_width);
pub static HEIGHT: PropertyDesc =
    PropertyDesc::new("Height", GROUP, CLASS, PropType::Coord, get_height).with_set(set_height);
pub static ORIENTATION: PropertyDesc = PropertyDesc::new(
    "Orientation",
    GROUP,
    CLASS,
    PropType::Float,
    get_orientation,
)
.with_set(set_orientation);
pub static KIND: PropertyDesc =
    PropertyDesc::new("Barcode Type", GROUP, CLASS, PropType::Choice, get_kind)
        .with_set(set_kind)
        .with_choices(KINDS);
pub static ERROR_CORRECTION: PropertyDesc =
    PropertyDesc::new("Error Correction", GROUP, CLASS, PropType::Choice, get_ecc)
        .with_set(set_ecc_prop)
        .with_choices(ECCS)
        .with_available(is_qr, "the barcode is a QR or micro QR code");
pub static KNOCKOUT: PropertyDesc =
    PropertyDesc::new("Knockout", GROUP, CLASS, PropType::Bool, get_knockout)
        .with_set(set_knockout);
pub static MARGIN_X: PropertyDesc =
    PropertyDesc::new("Margin X", GROUP, CLASS, PropType::Coord, get_margin_x)
        .with_set(set_margin_x)
        .with_available(has_knockout, "knockout is on");
pub static MARGIN_Y: PropertyDesc =
    PropertyDesc::new("Margin Y", GROUP, CLASS, PropType::Coord, get_margin_y)
        .with_set(set_margin_y)
        .with_available(has_knockout, "knockout is on");

/// The properties `PCB_BARCODE_DESC` registers, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &TEXT,
    &SHOW_TEXT,
    &TEXT_SIZE,
    &WIDTH,
    &HEIGHT,
    &ORIENTATION,
    &KIND,
    &ERROR_CORRECTION,
    &KNOCKOUT,
    &MARGIN_X,
    &MARGIN_Y,
];

/// A barcode's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LAYER,
    &board_item::LOCKED,
    &TEXT,
    &SHOW_TEXT,
    &TEXT_SIZE,
    &WIDTH,
    &HEIGHT,
    &ORIENTATION,
    &KIND,
    &ERROR_CORRECTION,
    &KNOCKOUT,
    &MARGIN_X,
    &MARGIN_Y,
];
