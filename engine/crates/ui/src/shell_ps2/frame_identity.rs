//! Menu identity: every vertex and hit test the Game Menu value stack, the
//! shell stacks and the campaign save list make, hashed at a few window sizes
//! and pinned to what the code made before the shared views (`StackView`,
//! `Ctx::stack_page`, `ListView`) went in. Uses the old entry points only, so
//! the same file ran on the code before the change to make the pins.

use super::campaign_saves::{SaveMode, SaveReturn, SaveStep};
use super::{Page, ShellMenus};
use crate::hud_draw::frame_identity::{art, frame_digest};
use crate::hud_draw::HudArt;
use crate::hud_tree::Hud;
use crate::menu::{ClassPickerModel, MenuModel, PausePage, Popup, SettingsPage};
use crate::pause_draw::{self, Animation};
use crate::typography::{BODY, ITEM};
use manifest::hud::HudLayout;

/// FNV-1a over 32-bit words and strings, stable across toolchains.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn word(&mut self, w: u32) {
        for b in w.to_le_bytes() {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn s(&mut self, t: &str) {
        for b in t.bytes() {
            self.word(u32::from(b));
        }
        self.word(0xffff_ffff);
    }
}

const SIZES: [[f32; 2]; 4] = [
    [640.0, 480.0],
    [1280.0, 720.0],
    [3840.0, 1080.0],
    [1280.0, 1024.0],
];

fn empty_hud() -> Hud {
    let empty = HudLayout {
        name: "t".into(),
        nodes: Vec::new(),
    };
    Hud::new(&empty, &empty)
}

/// A grid of window points over `size`.
fn grid(size: [f32; 2]) -> impl Iterator<Item = [f32; 2]> {
    (0..48).flat_map(move |i| {
        (0..36).map(move |j| {
            [
                size[0] * (i as f32 + 0.5) / 48.0,
                size[1] * (j as f32 + 0.5) / 36.0,
            ]
        })
    })
}

pub(crate) fn pause_models() -> Vec<MenuModel> {
    let mut out = Vec::new();
    let main = MenuModel {
        page: Some(PausePage::Main),
        restart_available: true,
        respawn_label: Some("Respawn".into()),
        ..Default::default()
    };
    out.push(main.clone());
    out.push(MenuModel {
        outcome_line: Some("Republic wins".into()),
        paused_by: Some("Paused by Leia".into()),
        ..main.clone()
    });
    out.push(MenuModel {
        paused_by: Some("Paused by Leia".into()),
        ..main.clone()
    });
    out.push(MenuModel {
        popup: Some(Popup::Quit),
        cursor: 1,
        ..main.clone()
    });
    out.push(MenuModel {
        page: Some(PausePage::Options),
        cursor: 2,
        ..main.clone()
    });
    for (page, cursor) in [
        (SettingsPage::Game, 1),
        (SettingsPage::Audio, 2),
        (SettingsPage::Graphics, 3),
        (SettingsPage::Graphics, 40),
        (SettingsPage::Controls, 0),
    ] {
        out.push(MenuModel {
            page: Some(PausePage::Settings(page)),
            cursor,
            auto_quality: true,
            ..main.clone()
        });
    }
    out.push(MenuModel {
        class_choices: Some(ClassPickerModel {
            tabs: vec!["Rep".into(), "CIS".into(), "Heroes".into(), "More".into()],
            tab: 1,
            choices: vec![
                (0, "Clone Trooper".into()),
                (1, "Clone Sharpshooter".into()),
            ],
        }),
        cursor: 1,
        ..main.clone()
    });
    out.push(MenuModel {
        class_choices: Some(ClassPickerModel {
            tabs: vec!["Rep".into(), "CIS".into()],
            tab: 0,
            choices: Vec::new(),
        }),
        ..main.clone()
    });
    out.push(MenuModel {
        page: None,
        in_shell: Some("Game Options".into()),
        cursor: 3,
        ..main
    });
    out
}

/// The Game Menu: each model's frame early in its entrance and settled, and
/// its pointer targets over a grid.
pub(crate) fn pause_digest(size: [f32; 2]) -> u64 {
    let hud = empty_hud();
    let art = art();
    let mut h = Fnv::new();
    for m in pause_models() {
        for dt in [0.12, 2.0] {
            let mut anim = Animation::default();
            anim.advance(dt);
            h.word(frame_digest(&pause_draw::draw(&hud, &art, &m, &anim, size)) as u32);
            for p in grid(size) {
                h.s(&format!("{:?}", pause_draw::target(&m, &anim, p, size)));
            }
        }
    }
    h.0
}

fn shell_frame(art: &HudArt, m: &ShellMenus, size: [f32; 2]) -> u64 {
    let mut hud = empty_hud();
    hud.shell = Some((m.clone(), false));
    frame_digest(&crate::hud_draw::draw(&hud, art, size))
}

pub(crate) fn shell_models() -> Vec<ShellMenus> {
    let mut out = Vec::new();
    let base = ShellMenus::new(&|_, e| e.to_owned());
    for page in [
        Page::Main,
        Page::Singleplayer,
        Page::AskTraining,
        Page::Options,
        Page::Multiplayer,
        Page::CampaignMenu,
    ] {
        for on_page in [0.15, 5.0] {
            let mut m = base.clone();
            m.open_page(page);
            m.on_page = on_page;
            out.push(m);
        }
    }
    let mut m = base.clone();
    m.open_page(Page::CampaignMenu);
    m.campaign_quit_confirm = true;
    m.on_page = 5.0;
    out.push(m);
    out
}

pub(crate) fn shell_digest(size: [f32; 2]) -> u64 {
    let art = art();
    let item = art.menu_font(ITEM.face.role()).unwrap();
    let body = art.menu_font(BODY.face.role()).unwrap();
    let mut h = Fnv::new();
    for m in shell_models() {
        let font = if m.yesno_popup().is_some() {
            body
        } else {
            item
        };
        h.word(shell_frame(&art, &m, size) as u32);
        for p in grid(size) {
            h.s(&format!("{:?}", super::row_at(font, &m, p, size)));
        }
    }
    h.0
}

pub(crate) fn saves_models() -> Vec<ShellMenus> {
    let mut out = Vec::new();
    let names: Vec<String> = (0..12).map(|i| format!("Save {i}")).collect();
    let dates: Vec<String> = (0..12)
        .map(|i| format!("2026-11-{i:02} 12:00.00"))
        .collect();
    let mut base = ShellMenus::new(&|_, e| e.to_owned());
    base.set_campaign_saves(names, dates);
    base.campaign_saves.current = Some("Save 5".into());
    for mode in [SaveMode::Save, SaveMode::Load] {
        let mut m = base.clone();
        m.open_campaign_saves(mode, SaveReturn::Menu, false);
        m.on_page = 5.0;
        out.push(m.clone());
        m.campaign_saves.selected = 11;
        m.campaign_saves.rebuild();
        m.campaign_saves.message = Some("The save could not be written.".into());
        m.campaign_saves.rebuild();
        out.push(m);
    }
    let mut m = ShellMenus::new(&|_, e| e.to_owned());
    m.open_campaign_saves(SaveMode::Load, SaveReturn::Menu, false);
    m.on_page = 5.0;
    out.push(m);
    for step in [
        SaveStep::Prompt,
        SaveStep::ConfirmLoad,
        SaveStep::Overwrite,
        SaveStep::ListFull,
        SaveStep::Delete,
    ] {
        for on_page in [0.15, 5.0] {
            let mut m = base.clone();
            m.open_campaign_saves(SaveMode::Save, SaveReturn::Battle, false);
            m.campaign_saves.step = step;
            m.campaign_saves.rebuild();
            m.on_page = on_page;
            out.push(m);
        }
    }
    out
}

pub(crate) fn saves_digest(size: [f32; 2]) -> u64 {
    let art = art();
    let font = art.menu_font(BODY.face.role()).unwrap();
    let mut h = Fnv::new();
    for m in saves_models() {
        h.word(shell_frame(&art, &m, size) as u32);
        for p in grid(size) {
            h.s(&format!(
                "{:?}",
                super::campaign_saves::row_at(font, &m, p, size)
            ));
        }
    }
    h.0
}

/// The digests before the shared views, per [`SIZES`] entry: Game Menu,
/// shell stacks, save list. The graphics tier rows (#198) changed the Game
/// Menu column. Three front-end changes then updated the shell stacks and
/// save list columns (Game Menu column unchanged):
/// - `AskTraining` and `CampaignMenu`'s quit confirmation moved onto PS2
///   `Popup_YesNo` (`campaign_saves::popup_layout`), and their hit grid is
///   now taken with the BODY font, the popup buttons' own font, not ITEM;
/// - PS2 `ShowHideVerticalButtons` caps: an untitled multi-row stack's first
///   row draws the flipped bottom pieces (rounded top);
/// - a single untitled button (`Popup_Ok_Large`) now draws square middle
///   pieces instead of a rounded bottom;
/// - value rows: the right arrow sits half a row in from the bar's end
///   (`pause_draw::ARROW_INSET`), clear of the rounded cap.
///
/// The save list column changed again for the save Options: the help line
/// reads Options and shows in Load mode too.
/// The pause column moved when Graphics Options gained the vehicle and starfighter
/// Field of View rows (2026-12-14), and again when Viewpoint, Terrain LOD, Scene Softness and Invert
/// Mouse Y gained their arrows (2026-12-21); the shell and save columns did not.
const PINS: [[u64; 3]; 4] = [
    [
        0xd048_958f_6067_8d1a,
        0x7e7e_53d0_8345_6fa1,
        0x3cdc_1aef_3734_4edc,
    ],
    [
        0xbc79_383c_56f4_dcdc,
        0xe9dd_5da2_80c4_76cf,
        0x86cc_fa10_a7d9_bdf6,
    ],
    [
        0x2d7e_0dfc_cae0_283a,
        0xf9e5_c810_ebf5_86fc,
        0x097d_874f_c7b4_e5d8,
    ],
    [
        0x6d79_bf93_c554_ed9f,
        0x8d81_c92c_ef76_a6d5,
        0x2684_d99b_fc27_88bf,
    ],
];

#[test]
fn the_menu_frames_are_unchanged() {
    let mut bad = Vec::new();
    for (size, pin) in SIZES.into_iter().zip(PINS) {
        let got = [pause_digest(size), shell_digest(size), saves_digest(size)];
        if got != pin {
            bad.push(format!(
                "{size:?}: [{:#018x}, {:#018x}, {:#018x}]",
                got[0], got[1], got[2]
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The fixtures draw real geometry, so the pins hold something.
#[test]
fn the_menu_fixtures_draw() {
    let art = art();
    let hud = empty_hud();
    for m in pause_models() {
        let mut anim = Animation::default();
        anim.advance(2.0);
        assert!(!pause_draw::draw(&hud, &art, &m, &anim, [1280.0, 720.0])
            .verts
            .is_empty());
    }
    for m in shell_models().iter().chain(&saves_models()) {
        let mut hud = empty_hud();
        hud.shell = Some((m.clone(), false));
        let f = crate::hud_draw::draw(&hud, &art, [1280.0, 720.0]);
        assert!(f.verts.len() > 8, "{:?}", m.page);
    }
    // The grids hit rows, value arrows and popup buttons.
    let size = [1280.0, 720.0];
    let mut anim = Animation::default();
    anim.advance(2.0);
    let hits: Vec<_> = pause_models()
        .iter()
        .flat_map(|m| {
            grid(size)
                .filter_map(|p| pause_draw::target(m, &anim, p, size))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(hits
        .iter()
        .any(|t| matches!(t, pause_draw::Target::Step { .. })));
    assert!(hits
        .iter()
        .any(|t| matches!(t, pause_draw::Target::ClassTab(_))));
    let item = art.menu_font(ITEM.face.role()).unwrap();
    assert!(shell_models()
        .iter()
        .any(|m| grid(size).any(|p| super::row_at(item, m, p, size).is_some())));
    let body = art.menu_font(BODY.face.role()).unwrap();
    let saves = saves_models();
    assert!(grid(size).any(|p| super::campaign_saves::row_at(body, &saves[0], p, size).is_some()));
    assert!(grid(size).any(|p| super::campaign_saves::row_at(body, &saves[6], p, size).is_some()));
}
