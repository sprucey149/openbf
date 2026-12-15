//! The three Field of View options of a profile's settings: on foot
//! (`fov_scale`), vehicles and starfighters, each a multiplier on the
//! original game's view held on its Graphics Options row.

use super::Settings;
use ui::menu::{FovKind, FovScales};

impl Settings {
    pub fn fov_scales(&self) -> FovScales {
        FovScales {
            on_foot: self.fov_scale,
            vehicle: self.vehicle_fov_scale,
            starfighter: self.starfighter_fov_scale,
        }
    }

    /// Sets `kind`'s option, held on its row (`walk::clamp_fov`).
    pub fn set_fov(&mut self, kind: FovKind, scale: f32) {
        let scale = crate::walk::clamp_fov(kind, scale);
        match kind {
            FovKind::OnFoot => self.fov_scale = scale,
            FovKind::Vehicle => self.vehicle_fov_scale = scale,
            FovKind::Starfighter => self.starfighter_fov_scale = scale,
        }
    }

    pub fn set_fov_scales(&mut self, scales: FovScales) {
        for kind in FovKind::ALL {
            self.set_fov(kind, scales.get(kind));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Profile;
    use super::*;

    #[test]
    fn fov_options_save_load_and_clamp() {
        let mut s = Settings::default();
        assert_eq!(s.fov_scales(), FovScales::default());
        s.set_fov(FovKind::Vehicle, 1.25);
        s.set_fov(FovKind::Starfighter, 9.0);
        assert_eq!(s.fov_scales().starfighter, ui::menu::VEHICLE_FOV_RANGE.1);
        let back: Settings = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.fov_scales(), s.fov_scales());
        assert_eq!(back.fov_scales().on_foot, 1.0);

        // A saved value off the row is held on it when the profile loads.
        let dir = std::env::temp_dir().join(format!("openbf_fov_{}", std::process::id()));
        let path = dir.join("profile.ron");
        let mut p = Profile::default();
        p.settings.vehicle_fov_scale = 0.1;
        p.settings.starfighter_fov_scale = f32::NAN;
        p.save_to(&path).unwrap();
        let loaded = Profile::load_from(&path);
        let _ = std::fs::remove_dir_all(&dir);
        let f = loaded.settings.fov_scales();
        assert_eq!((f.vehicle, f.starfighter), (0.75, 1.0));

        // Reset to Defaults puts all three back.
        s.reset_graphics();
        assert_eq!(s.fov_scales(), FovScales::default());
    }
}
