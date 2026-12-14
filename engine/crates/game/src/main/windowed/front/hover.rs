//! Mouse hover on the stacked menus (Options, Settings, Controls): moving
//! the pointer over a row selects it, as on every other shell screen. Only
//! fresh pointer motion counts, so a resting pointer never fights the keys.

use super::App;
use ui::{
    menu::MenuModel,
    pause_draw::{hover_row, Animation},
    shell_feel::MenuSound,
};

/// Move `model`'s cursor to the row under a moved (not clicked) pointer.
/// True when the cursor moved.
pub(in super::super) fn hover_menu(
    model: &mut MenuModel,
    anim: &Animation,
    pointer: Option<([f32; 2], bool)>,
    size: Option<[f32; 2]>,
) -> bool {
    let (Some((point, false)), Some(size)) = (pointer, size) else {
        return false;
    };
    match hover_row(model, anim, point, size) {
        Some(row) if row != model.cursor => {
            model.cursor = row;
            true
        }
        _ => false,
    }
}

/// The row a moved pointer is over on `model`, when it is not the cursor's.
pub(in super::super) fn hovered(
    model: Option<&MenuModel>,
    anim: &Animation,
    pointer: Option<([f32; 2], bool)>,
    size: Option<[f32; 2]>,
) -> Option<usize> {
    let mut model = model?.clone();
    hover_menu(&mut model, anim, pointer, size).then_some(model.cursor)
}

impl App {
    /// Hover on the Controls binding list: the row under the pointer takes
    /// the cursor (not while a key is being captured).
    pub(in super::super) fn focus_control_row(&mut self, row: Option<usize>) -> Option<MenuSound> {
        let controls = self.controls.as_mut().filter(|c| c.capture.is_none())?;
        controls.cursor = row?;
        Some(MenuSound::Select)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ui::menu::PausePage;
    use ui::pause_draw::{target, Target};

    const SIZE: [f32; 2] = [1280.0, 720.0];

    /// A point over row `row` of `m`, found the way a click finds it.
    fn over(m: &MenuModel, anim: &Animation, row: usize) -> [f32; 2] {
        (0..320 * 180)
            .map(|i| [(i % 320) as f32 * 4.0, (i / 320) as f32 * 4.0])
            .find(|&p| target(m, anim, p, SIZE) == Some(Target::Row(row)))
            .expect("the row is on screen")
    }

    #[test]
    fn a_moved_pointer_selects_the_row_under_it() {
        let mut m = MenuModel {
            page: Some(PausePage::Options),
            in_shell: Some(String::new()),
            ..Default::default()
        };
        let mut anim = Animation::default();
        anim.advance(5.0);
        let p = over(&m, &anim, 2);
        // A click is the caller's (it activates); hover only selects.
        assert!(!hover_menu(&mut m, &anim, Some((p, true)), Some(SIZE)));
        assert_eq!(m.cursor, 0);
        assert!(hover_menu(&mut m, &anim, Some((p, false)), Some(SIZE)));
        assert_eq!(m.cursor, 2);
        // Still over the same row: nothing new.
        assert!(!hover_menu(&mut m, &anim, Some((p, false)), Some(SIZE)));
        assert_eq!(hovered(Some(&m), &anim, Some((p, false)), Some(SIZE)), None);
        // Off the menu: the cursor stays.
        assert!(!hover_menu(
            &mut m,
            &anim,
            Some(([1.0, 1.0], false)),
            Some(SIZE)
        ));
        assert_eq!(m.cursor, 2);
    }
}
