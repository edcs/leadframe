// Ported from KiCad: libs/kimath/include/geometry/eda_angle.h, libs/kimath/src/geometry/eda_angle.cpp @ 2608f6001b
// Deliberate differences: Only the angle API used by rotation and board I/O is ported; angles are always degrees.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `EDA_ANGLE`: an angle stored as `f64` degrees.

use crate::maths;

/// Degrees to radians, `EDA_ANGLE::DEGREES_TO_RADIANS`.
const DEGREES_TO_RADIANS: f64 = std::f64::consts::PI / 180.0;

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct EdaAngle(pub f64);

impl EdaAngle {
    pub const ANGLE_0: EdaAngle = EdaAngle(0.0);
    pub const ANGLE_45: EdaAngle = EdaAngle(45.0);
    pub const ANGLE_90: EdaAngle = EdaAngle(90.0);
    pub const ANGLE_135: EdaAngle = EdaAngle(135.0);
    pub const ANGLE_180: EdaAngle = EdaAngle(180.0);
    pub const ANGLE_270: EdaAngle = EdaAngle(270.0);
    pub const ANGLE_360: EdaAngle = EdaAngle(360.0);

    pub fn from_degrees(deg: f64) -> Self {
        EdaAngle(deg)
    }

    pub fn from_radians(rad: f64) -> Self {
        EdaAngle(rad / DEGREES_TO_RADIANS)
    }

    pub fn as_degrees(&self) -> f64 {
        self.0
    }

    pub fn as_radians(&self) -> f64 {
        self.0 * DEGREES_TO_RADIANS
    }

    /// `foldToTwoPeriods`: bring huge values into range without losing exactness.
    fn fold_to_two_periods(value: f64, period: f64) -> f64 {
        if !value.is_finite() {
            return 0.0;
        }
        if value.abs() < 2.0 * period {
            return value;
        }
        (value % period) + period.copysign(value)
    }

    /// `EDA_ANGLE::IsCardinal`: a whole multiple of 90 degrees.
    pub fn is_cardinal(&self) -> bool {
        if !self.0.is_finite() {
            return false;
        }
        let mut test = Self::fold_to_two_periods(self.0, 90.0);
        while test < 0.0 {
            test += 90.0;
        }
        while test >= 90.0 {
            test -= 90.0;
        }
        test == 0.0
    }

    /// Into `[0, 360)`; returns the new value like the C++ does.
    pub fn normalize(&mut self) -> EdaAngle {
        self.0 = Self::fold_to_two_periods(self.0, 360.0);
        while self.0 < -0.0 {
            self.0 += 360.0;
        }
        while self.0 >= 360.0 {
            self.0 -= 360.0;
        }
        *self
    }

    pub fn normalized(&self) -> EdaAngle {
        let mut a = *self;
        a.normalize()
    }

    /// Into `(-360, 0]`.
    pub fn normalize_negative(&mut self) -> EdaAngle {
        self.0 = Self::fold_to_two_periods(self.0, 360.0);
        while self.0 <= -360.0 {
            self.0 += 360.0;
        }
        while self.0 > 0.0 {
            self.0 -= 360.0;
        }
        *self
    }

    /// Into `[-90, 90]`.
    pub fn normalize90(&mut self) -> EdaAngle {
        self.0 = Self::fold_to_two_periods(self.0, 180.0);
        while self.0 < -90.0 {
            self.0 += 180.0;
        }
        while self.0 > 90.0 {
            self.0 -= 180.0;
        }
        *self
    }

    /// Into `(-180, 180]`.
    pub fn normalize180(&mut self) -> EdaAngle {
        self.0 = Self::fold_to_two_periods(self.0, 360.0);
        while self.0 <= -180.0 {
            self.0 += 360.0;
        }
        while self.0 > 180.0 {
            self.0 -= 360.0;
        }
        *self
    }

    /// Into `[-360, 360)`.
    pub fn normalize720(&mut self) -> EdaAngle {
        self.0 = Self::fold_to_two_periods(self.0, 360.0);
        while self.0 < -360.0 {
            self.0 += 360.0;
        }
        while self.0 >= 360.0 {
            self.0 -= 360.0;
        }
        *self
    }

    /// Sine with exact values at the multiples of 45 degrees, as `EDA_ANGLE::Sin`.
    pub fn sin(&self) -> f64 {
        let v = self.normalized().0;
        if v == 0.0 || v == 180.0 {
            0.0
        } else if v == 45.0 || v == 135.0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else if v == 225.0 || v == 315.0 {
            -std::f64::consts::FRAC_1_SQRT_2
        } else if v == 90.0 {
            1.0
        } else if v == 270.0 {
            -1.0
        } else {
            maths::sin(self.as_radians())
        }
    }

    /// Cosine with exact values at the multiples of 45 degrees, as `EDA_ANGLE::Cos`.
    pub fn cos(&self) -> f64 {
        let v = self.normalized().0;
        if v == 0.0 {
            1.0
        } else if v == 180.0 {
            -1.0
        } else if v == 90.0 || v == 270.0 {
            0.0
        } else if v == 45.0 || v == 315.0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else if v == 135.0 || v == 225.0 {
            -std::f64::consts::FRAC_1_SQRT_2
        } else {
            maths::cos(self.as_radians())
        }
    }
}

impl std::ops::Neg for EdaAngle {
    type Output = EdaAngle;
    fn neg(self) -> EdaAngle {
        EdaAngle(-self.0)
    }
}

impl std::ops::Add for EdaAngle {
    type Output = EdaAngle;
    fn add(self, rhs: EdaAngle) -> EdaAngle {
        EdaAngle(self.0 + rhs.0)
    }
}

impl std::ops::Sub for EdaAngle {
    type Output = EdaAngle;
    fn sub(self, rhs: EdaAngle) -> EdaAngle {
        EdaAngle(self.0 - rhs.0)
    }
}
