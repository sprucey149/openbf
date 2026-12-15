//! The three Field of View rows of Graphics Options: on foot, vehicles
//! (turrets and gunner seats too) and starfighters. Each is a multiplier on
//! the original game's vertical field of view, so 100% shows the original
//! picture's height. The window's width only adds to the sides (Hor+,
//! `render::Camera::fov_y`). Presentation only: the simulation never reads it.

use super::{MenuAction, MenuModel};

/// Which camera a Field of View row scales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FovKind {
    /// The soldier's chase and first-person views, droids and guided rockets.
    OnFoot,
    /// A hover, walker or turret, and every seat but a starfighter's pilot.
    Vehicle,
    /// A flyer's pilot seat (as the Starfighter Controls).
    Starfighter,
}

impl FovKind {
    pub const ALL: [Self; 3] = [Self::OnFoot, Self::Vehicle, Self::Starfighter];

    pub fn label(self) -> &'static str {
        match self {
            Self::OnFoot => "Field of View",
            Self::Vehicle => "Vehicle Field of View",
            Self::Starfighter => "Starfighter Field of View",
        }
    }
}

/// One player's three Field of View multipliers (1.0 = the original's).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FovScales {
    pub on_foot: f32,
    pub vehicle: f32,
    pub starfighter: f32,
}

impl Default for FovScales {
    fn default() -> Self {
        Self {
            on_foot: 1.0,
            vehicle: 1.0,
            starfighter: 1.0,
        }
    }
}

impl FovScales {
    pub fn get(self, kind: FovKind) -> f32 {
        match kind {
            FovKind::OnFoot => self.on_foot,
            FovKind::Vehicle => self.vehicle,
            FovKind::Starfighter => self.starfighter,
        }
    }

    pub fn set(&mut self, kind: FovKind, scale: f32) {
        match kind {
            FovKind::OnFoot => self.on_foot = scale,
            FovKind::Vehicle => self.vehicle = scale,
            FovKind::Starfighter => self.starfighter = scale,
        }
    }
}

/// The on-foot row's range; its top is also held under [`MAX_FOV_DEG`].
pub const FOV_SCALE_RANGE: (f32, f32) = (0.75, 2.0);
pub const MAX_FOV_DEG: f32 = 100.0;
/// [ours] The vehicle and starfighter rows' range, 75% to 150%. Their base
/// angle differs per vehicle (and a starfighter's boost widens it), so the
/// rows show a percentage. measure: the maintainer's playtest of the ends.
pub const VEHICLE_FOV_RANGE: (f32, f32) = (0.75, 1.5);

pub fn clamp_fov_scale(base_degrees: f32, scale: f32) -> f32 {
    let (min, max) = FOV_SCALE_RANGE;
    let max = if base_degrees > 0.0 {
        (MAX_FOV_DEG / base_degrees).clamp(min, max)
    } else {
        max
    };
    if scale.is_finite() {
        scale.clamp(min, max)
    } else {
        1.0_f32.clamp(min, max)
    }
}

/// `scale` held on `kind`'s row: on foot as [`clamp_fov_scale`] at the
/// unzoomed chase angle `base_degrees`, the others in [`VEHICLE_FOV_RANGE`].
pub fn clamp_fov(kind: FovKind, base_degrees: f32, scale: f32) -> f32 {
    if kind == FovKind::OnFoot {
        return clamp_fov_scale(base_degrees, scale);
    }
    let (min, max) = VEHICLE_FOV_RANGE;
    if scale.is_finite() {
        scale.clamp(min, max)
    } else {
        1.0
    }
}

/// A Left / Right step of `delta` 5% ticks on `kind`'s row: along the 5%
/// grid, a partial step at a cap, Denied past either end.
pub(super) fn step(m: &MenuModel, kind: FovKind, right: bool, delta: f32) -> MenuAction {
    let clamp = |s: f32| clamp_fov(kind, m.base_fov_deg, s);
    let current = clamp(m.fov.get(kind));
    let ticks = current * 20.0;
    let next_tick = if right {
        (ticks + 1e-5).floor() + delta
    } else {
        (ticks - 1e-5).ceil() + delta
    };
    let next = clamp(next_tick / 20.0);
    if next == current {
        MenuAction::Denied
    } else {
        MenuAction::SetFov(kind, next)
    }
}

/// The row's value: on foot the unzoomed angle in degrees (the maintainer's
/// choice, playtest 2026-11-12), the others a percentage of the original.
pub(super) fn value_text(m: &MenuModel, kind: FovKind) -> String {
    let scale = clamp_fov(kind, m.base_fov_deg, m.fov.get(kind));
    match kind {
        FovKind::OnFoot => format!("{:.0}°", (m.base_fov_deg * scale).min(MAX_FOV_DEG)),
        _ => format!("{:.0}%", scale * 100.0),
    }
}

pub(super) fn help(kind: FovKind) -> Option<String> {
    let what = match kind {
        FovKind::OnFoot => return None,
        FovKind::Vehicle => "vehicles, turrets and gunner seats",
        FovKind::Starfighter => "a starfighter's pilot seat",
    };
    Some(format!(
        "The view in {what}. 100% is the original game's; a wide screen sees more at the sides."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fov_rows_clamp_each_to_its_range() {
        assert_eq!(clamp_fov(FovKind::Vehicle, 52.06, 9.0), 1.5);
        assert_eq!(clamp_fov(FovKind::Starfighter, 52.06, 0.1), 0.75);
        assert_eq!(clamp_fov(FovKind::Vehicle, 52.06, f32::NAN), 1.0);
        // On foot keeps the 100 degree cap at the chase angle.
        let cap = clamp_fov(FovKind::OnFoot, 52.06, 9.0);
        assert!((52.06 * cap - 100.0).abs() < 1e-3);
    }

    #[test]
    fn fov_vehicle_rows_step_in_percent_and_stop_at_the_ends() {
        let mut m = MenuModel {
            base_fov_deg: 52.06,
            ..Default::default()
        };
        assert_eq!(value_text(&m, FovKind::Vehicle), "100%");
        assert_eq!(
            step(&m, FovKind::Vehicle, true, 1.0),
            MenuAction::SetFov(FovKind::Vehicle, 1.05)
        );
        assert_eq!(
            step(&m, FovKind::Starfighter, false, -10.0),
            MenuAction::SetFov(FovKind::Starfighter, 0.75)
        );
        m.fov.set(FovKind::Starfighter, 1.5);
        assert_eq!(value_text(&m, FovKind::Starfighter), "150%");
        assert_eq!(
            step(&m, FovKind::Starfighter, true, 1.0),
            MenuAction::Denied
        );
        // The other rows keep their own values.
        assert_eq!((m.fov.on_foot, m.fov.vehicle), (1.0, 1.0));
        assert_eq!(value_text(&m, FovKind::OnFoot), "52°");
    }

    #[test]
    fn fov_graphics_page_lists_the_three_rows_after_viewpoint() {
        use super::super::{rows, PausePage, Row, SettingsPage};
        let m = MenuModel {
            page: Some(PausePage::Settings(SettingsPage::Graphics)),
            ..Default::default()
        };
        let r = rows(&m);
        let at = r.iter().position(|r| *r == Row::Viewpoint).unwrap();
        assert_eq!(r[at + 1..at + 4], FovKind::ALL.map(Row::Fov));
        assert_eq!(FovKind::Vehicle.label(), "Vehicle Field of View");
    }
}
