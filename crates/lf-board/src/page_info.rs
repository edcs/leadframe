// Ported from KiCad: common/page_info.cpp, include/page_info.h @ 2608f6001b
// Deliberate differences: KiCad keeps the size of the next "User" page in a static (`s_user_width`, `s_user_height`); here a new user page always starts from the initial 17000 x 11000 mils, because a reader never changes that static. The paper-id and description fields (wx printing data) aren't kept. Standard sizes are the table in `standardPageSizes`; `Mm2mils` rounds to whole mils for them.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_geom::ki_round;

/// `PAGE_SIZE_TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageSizeType {
    A5,
    A4,
    A3,
    A2,
    A1,
    A0,
    A,
    B,
    C,
    D,
    E,
    Gerber,
    USLetter,
    USLegal,
    USLedger,
    User,
}

impl PageSizeType {
    /// The enumerator's name, as `magic_enum::enum_name` gives it and the file writes it.
    pub fn name(self) -> &'static str {
        match self {
            PageSizeType::A5 => "A5",
            PageSizeType::A4 => "A4",
            PageSizeType::A3 => "A3",
            PageSizeType::A2 => "A2",
            PageSizeType::A1 => "A1",
            PageSizeType::A0 => "A0",
            PageSizeType::A => "A",
            PageSizeType::B => "B",
            PageSizeType::C => "C",
            PageSizeType::D => "D",
            PageSizeType::E => "E",
            PageSizeType::Gerber => "GERBER",
            PageSizeType::USLetter => "USLetter",
            PageSizeType::USLegal => "USLegal",
            PageSizeType::USLedger => "USLedger",
            PageSizeType::User => "User",
        }
    }

    const ALL: [PageSizeType; 16] = [
        PageSizeType::A5,
        PageSizeType::A4,
        PageSizeType::A3,
        PageSizeType::A2,
        PageSizeType::A1,
        PageSizeType::A0,
        PageSizeType::A,
        PageSizeType::B,
        PageSizeType::C,
        PageSizeType::D,
        PageSizeType::E,
        PageSizeType::Gerber,
        PageSizeType::USLetter,
        PageSizeType::USLegal,
        PageSizeType::USLedger,
        PageSizeType::User,
    ];

    /// `magic_enum::enum_cast<PAGE_SIZE_TYPE>( name, case_insensitive )`.
    pub fn from_name(name: &str) -> Option<PageSizeType> {
        Self::ALL
            .into_iter()
            .find(|t| t.name().eq_ignore_ascii_case(name))
    }

    /// The landscape size of a standard page, in mils (`standardPageSizes`).
    fn landscape_mils(self) -> (f64, f64) {
        let mm = |x: f64, y: f64| (mm_to_mils(x), mm_to_mils(y));
        match self {
            PageSizeType::A5 => mm(210.0, 148.0),
            PageSizeType::A4 => mm(297.0, 210.0),
            PageSizeType::A3 => mm(420.0, 297.0),
            PageSizeType::A2 => mm(594.0, 420.0),
            PageSizeType::A1 => mm(841.0, 594.0),
            PageSizeType::A0 => mm(1189.0, 841.0),
            PageSizeType::A | PageSizeType::USLetter => (11000.0, 8500.0),
            PageSizeType::B | PageSizeType::USLedger | PageSizeType::User => (17000.0, 11000.0),
            PageSizeType::C => (22000.0, 17000.0),
            PageSizeType::D => (34000.0, 22000.0),
            PageSizeType::E => (44000.0, 34000.0),
            PageSizeType::Gerber => (32000.0, 32000.0),
            PageSizeType::USLegal => (14000.0, 8500.0),
        }
    }
}

/// `EDA_UNIT_UTILS::Mm2mils`: whole mils.
fn mm_to_mils(mm: f64) -> f64 {
    f64::from(ki_round(mm * 1000.0 / 25.4))
}

/// `MIN_PAGE_SIZE_MM`.
pub const MIN_PAGE_SIZE_MM: f64 = 25.4;
/// `MAX_PAGE_SIZE_PCBNEW_MM`.
pub const MAX_PAGE_SIZE_PCBNEW_MM: f64 = 48000.0 * 0.0254;

/// `PAGE_INFO`: the sheet size and orientation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageInfo {
    page_type: PageSizeType,
    width_mils: f64,
    height_mils: f64,
    portrait: bool,
}

impl Default for PageInfo {
    /// `PAGE_INFO( PAGE_SIZE_TYPE::A4 )`, landscape.
    fn default() -> Self {
        PageInfo::new(PageSizeType::A4, false)
    }
}

impl PageInfo {
    /// `PAGE_INFO::SetType( aType, aIsPortrait )` on a fresh page.
    pub fn new(page_type: PageSizeType, portrait: bool) -> PageInfo {
        let (mut width_mils, mut height_mils) = page_type.landscape_mils();
        if portrait {
            std::mem::swap(&mut width_mils, &mut height_mils);
        }
        PageInfo {
            page_type,
            width_mils,
            height_mils,
            // `updatePortrait`, which both `SetType` branches reach.
            portrait: height_mils > width_mils,
        }
    }

    pub fn page_type(&self) -> PageSizeType {
        self.page_type
    }

    pub fn width_mils(&self) -> f64 {
        self.width_mils
    }

    pub fn height_mils(&self) -> f64 {
        self.height_mils
    }

    /// `PAGE_INFO::IsCustom`.
    pub fn is_custom(&self) -> bool {
        self.page_type == PageSizeType::User
    }

    /// `PAGE_INFO::IsPortrait`.
    pub fn is_portrait(&self) -> bool {
        self.portrait
    }

    /// `PAGE_INFO::SetPortrait`: swaps the sides when the orientation changes.
    pub fn set_portrait(&mut self, portrait: bool) {
        if self.portrait != portrait {
            std::mem::swap(&mut self.width_mils, &mut self.height_mils);
            self.portrait = portrait;
        }
    }

    /// `PAGE_INFO::SetWidthMils`: any width other than the current one makes the page a user
    /// page.
    pub fn set_width_mils(&mut self, width: f64) {
        if self.width_mils != width {
            self.width_mils = width.max(10.0);
            self.page_type = PageSizeType::User;
            self.portrait = self.height_mils > self.width_mils;
        }
    }

    /// `PAGE_INFO::SetHeightMils`.
    pub fn set_height_mils(&mut self, height: f64) {
        if self.height_mils != height {
            self.height_mils = height.max(10.0);
            self.page_type = PageSizeType::User;
            self.portrait = self.height_mils > self.width_mils;
        }
    }

    /// `PAGE_INFO::SetWidthMM`.
    pub fn set_width_mm(&mut self, mm: f64) {
        self.set_width_mils(mm * 1000.0 / 25.4);
    }

    /// `PAGE_INFO::SetHeightMM`.
    pub fn set_height_mm(&mut self, mm: f64) {
        self.set_height_mils(mm * 1000.0 / 25.4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names_cast_case_insensitively() {
        assert_eq!(PageSizeType::from_name("a4"), Some(PageSizeType::A4));
        assert_eq!(
            PageSizeType::from_name("usletter"),
            Some(PageSizeType::USLetter)
        );
        assert_eq!(PageSizeType::from_name("User"), Some(PageSizeType::User));
        assert_eq!(PageSizeType::from_name("A6"), None);
    }

    #[test]
    fn portrait_swaps_the_sides() {
        let mut p = PageInfo::new(PageSizeType::A4, false);
        assert!(!p.is_portrait());
        assert_eq!(p.width_mils(), 11693.0);
        p.set_portrait(true);
        assert_eq!(p.width_mils(), 8268.0);
        assert!(p.is_portrait());
    }

    #[test]
    fn a_new_width_makes_a_user_page() {
        let mut p = PageInfo::new(PageSizeType::User, false);
        p.set_width_mm(100.0);
        p.set_height_mm(80.0);
        assert!(p.is_custom());
        assert!(!p.is_portrait());
    }
}
