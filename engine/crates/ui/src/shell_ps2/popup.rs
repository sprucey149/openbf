//! The shell's boxed dialogs: the centred `Popup_YesNo` dialog
//! ([`Page::AskTraining`] and the campaign menu's quit confirmation), drawn
//! and hit-tested from one [`campaign_saves::popup_layout`], and the
//! briefing box under the campaign planet screen.

use super::{campaign_saves, Page, ShellMenus, Stack, StackRow, ROW_REVEAL};
use crate::hud_draw::Ctx;
use crate::hud_tree::HAlign;
use crate::typography::{tint, BODY};
use manifest::hud::HudFont;

/// An untitled two-button stack (Yes/No order as given) for a
/// `Popup_YesNo` dialog; focus starts on the first button.
pub(super) fn yesno_stack(rows: [StackRow; 2]) -> Stack {
    Stack {
        title: String::new(),
        rows: rows.into(),
        focus: 0,
        left: false,
        y_add: -32.0,
        note: None,
    }
}

impl ShellMenus {
    /// Whether the current page is a centred `Popup_YesNo` dialog (`ifs_sp`
    /// `Popup_Ask_Historical` for [`Page::AskTraining`], or `ifs_campaign_menu`
    /// quit confirmation), laid out by [`campaign_saves::popup_layout`] in
    /// [`BODY`] rather than a regular button stack.
    pub fn yesno_popup(&self) -> Option<(&str, &Stack)> {
        if self.page == Page::AskTraining {
            Some((&self.ask_training_prompt, &self.ask_training))
        } else if self.page == Page::CampaignMenu && self.campaign_quit_confirm {
            Some((&self.campaign_quit_prompt, &self.campaign_quit_popup))
        } else {
            None
        }
    }
}

/// The enabled button of a yes/no dialog (`prompt` over `stack`'s rows),
/// revealed `on_page` seconds into its entrance, beneath a window-space
/// pointer. `font` is the BODY face the buttons are laid out in.
pub(super) fn yesno_row_at(
    font: &HudFont,
    prompt: &str,
    stack: &Stack,
    on_page: f32,
    point: [f32; 2],
    size: [f32; 2],
) -> Option<usize> {
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let box_w = 4.0 / 3.0 * size[1];
    let x = (point[0] - (size[0] - box_w) * 0.5) / (box_w / 512.0);
    let y = point[1] / (size[1] / 448.0);
    let p = campaign_saves::popup_layout(font, &campaign_saves::YESNO, prompt, &stack.rows);
    p.buttons
        .into_iter()
        .zip(&stack.rows)
        .enumerate()
        .find_map(|(i, ([x0, y0, x1, y1], row))| {
            (row.enabled
                && on_page >= ROW_REVEAL * (i + 1) as f32
                && x >= x0
                && x <= x1
                && y >= y0
                && y <= y1)
                .then_some(i)
        })
}

impl Ctx<'_> {
    /// A yes/no dialog `on_page` seconds into its entrance on the centred
    /// screen `s`: the bordered frame, the `prompt` lines and the buttons,
    /// the focused one pulsing at `pulse`. The drawing of [`yesno_row_at`].
    pub(super) fn yesno_popup(
        &mut self,
        s: &crate::hud_draw::Screen,
        prompt: &str,
        stack: &Stack,
        on_page: f32,
        pulse: f32,
    ) {
        let Some(f) = self.face(BODY.face) else {
            return;
        };
        let p = campaign_saves::popup_layout(f, &campaign_saves::YESNO, prompt, &stack.rows);
        self.bordered(s, p.frame);
        let cx = (p.frame[0] + p.frame[2]) * 0.5;
        for (i, line) in p.lines.iter().enumerate() {
            let at = (cx, p.text_top + i as f32 * BODY.line);
            self.text(s, &BODY, line, at, HAlign::Center, tint::BODY);
        }
        let n = stack.rows.len();
        for (k, (row, r)) in stack.rows.iter().zip(&p.buttons).enumerate() {
            let row = Self::flashy_row_from_stack(row, *r, k, n, false, stack.focus, pulse, &BODY);
            self.flashy_row(s, &row, on_page - ROW_REVEAL * (k + 1) as f32);
        }
    }

    /// A briefing box (the planet screen's): the `rect` border, `title` in
    /// the title tint and at most `lines` of `body` under it in `body_tint`.
    pub(crate) fn briefing(
        &mut self,
        s: &crate::hud_draw::Screen,
        rect: [f32; 4],
        title: &str,
        body: &str,
        body_tint: crate::typography::Tint,
        lines: usize,
    ) {
        let [x0, y0, x1, _] = rect;
        self.bordered(s, rect);
        self.text(
            s,
            &crate::typography::BODY,
            title,
            (x0 + 16.0, y0 + 12.0),
            HAlign::Left,
            tint::TITLE,
        );
        for (i, line) in self
            .wrapped(&crate::typography::LIST, body, x1 - x0 - 32.0)
            .iter()
            .take(lines)
            .enumerate()
        {
            self.text(
                s,
                &crate::typography::LIST,
                line,
                (x0 + 16.0, y0 + 36.0 + i as f32 * 16.0),
                HAlign::Left,
                body_tint,
            );
        }
    }
}
