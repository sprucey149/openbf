//! Galactic Conquest shell UI (`GALACTIC_CONQUEST.md` §4.5, §4.11, §4.13, P6).
//!
//! Pure, headless-testable state snapshots (`GcUiState` and summaries),
//! `GcUiCommand`s emitted back to `game` via `ShellCommand::Galactic`, pad/keyboard
//! navigation (`ShellMenus::step_galactic` / `step_galactic_with_extra`), 2D HUD
//! overlay rendering (`Ctx::galactic_page`), and interactive egui rendering
//! (`draw_galactic_egui`) for mouse, keyboard, and gamepad alike.

use super::{Page, ShellCommand, ShellMenus};
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;

/// Active screen within the Galactic Conquest shell flow (§4.5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GcScreen {
    /// 4 stock scenarios + Custom / Versus + Load.
    #[default]
    ScenarioSelect,
    /// Era, layout fixed/random, victory type + limit, difficulty tier, mod sites on/off.
    CustomSetup,
    /// Seat-to-side assignment for co-op / versus splitscreen & LAN.
    Sides,
    /// Whole-galaxy overview with turn HUD bar, selected body info, and prompt bar.
    GalaxyOverview,
    /// Focused planet/body view with site list beside the globe and site actions.
    BodyView,
    /// Purchase screen: Units, Bonus Cards (3 slots), and Build Fleet.
    Purchase,
    /// Pre-battle attacker then defender bonus card choice, plus "No Card".
    CardPick,
    /// Post-battle result: winner, credits breakdown, fleet/base status, Continue.
    BattleResult,
    /// End-of-campaign winner banner, battle log summary, Return to Menu.
    CampaignEnd,
    /// In-GC pause menu: Resume, Save / Save As, Load, Quit to Shell.
    GcPause,
    /// List of `.gcs` saves with badges (scenario/era/turn/splitscreen/missing mods).
    Saves,
}

/// Victory rule selectable in Custom Setup (§4.3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GcVictoryType {
    #[default]
    TotalConquest,
    TurnLimit,
    CreditsLimit,
    BaseConquest,
}

impl GcVictoryType {
    pub const ALL: [Self; 4] = [
        Self::TotalConquest,
        Self::TurnLimit,
        Self::CreditsLimit,
        Self::BaseConquest,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TotalConquest => "Total Conquest",
            Self::TurnLimit => "Turn Limit",
            Self::CreditsLimit => "Credits Limit",
            Self::BaseConquest => "Base Conquest",
        }
    }

    pub fn step(self, delta: isize) -> Self {
        let idx = Self::ALL.iter().position(|&v| v == self).unwrap_or(0) as isize;
        Self::ALL[(idx + delta).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

/// Purchase screen tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GcPurchaseTab {
    #[default]
    Units,
    Cards,
    Fleet,
}

impl GcPurchaseTab {
    pub const ALL: [Self; 3] = [Self::Units, Self::Cards, Self::Fleet];

    pub fn label(self) -> &'static str {
        match self {
            Self::Units => "Units",
            Self::Cards => "Bonus Cards",
            Self::Fleet => "Build Fleet",
        }
    }

    pub fn step(self, delta: isize) -> Self {
        let idx = Self::ALL.iter().position(|&t| t == self).unwrap_or(0) as isize;
        Self::ALL[(idx + delta).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

/// Difficulty tier label for 1..=4 (Easy / Normal / Hard / Elite).
pub fn difficulty_label(tier: u8) -> &'static str {
    match tier {
        1 => "Easy",
        2 => "Normal",
        3 => "Hard",
        _ => "Elite",
    }
}

/// One stock scenario entry on `GcScreen::ScenarioSelect`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcScenarioOption {
    pub id: String,
    pub label: String,
    pub era: String,
    pub human_side: String,
    pub description: String,
}

/// Custom / Versus setup options on `GcScreen::CustomSetup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcCustomSetup {
    pub eras: Vec<String>,
    pub era_index: usize,
    pub random_layout: bool,
    pub victory_type: GcVictoryType,
    pub victory_limit: u32,
    pub difficulty: u8,
    pub mod_sites: bool,
    pub versus: bool,
}

impl Default for GcCustomSetup {
    fn default() -> Self {
        Self {
            eras: vec!["Clone Wars".into(), "Galactic Civil War".into()],
            era_index: 0,
            random_layout: false,
            victory_type: GcVictoryType::TotalConquest,
            victory_limit: 20,
            difficulty: 2,
            mod_sites: true,
            versus: false,
        }
    }
}

impl GcCustomSetup {
    pub fn era_name(&self) -> &str {
        self.eras
            .get(self.era_index)
            .map(String::as_str)
            .unwrap_or("Clone Wars")
    }
}

/// One player seat's side assignment on `GcScreen::Sides`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcSeatAssignment {
    pub seat: u8,
    pub name: String,
    pub side: u8,
}

/// Display snapshot for one battle site on a body (`GcScreen::BodyView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcSiteSummary {
    pub id: String,
    pub map_key: String,
    pub name: String,
    /// e.g. `"(BF1)"`, `"(BF2)"`, or mod label.
    pub source_label: String,
    /// `"Ground"`, `"Orbital"`, or `"Space"`.
    pub role: String,
    pub owner_label: String,
    pub owner_side: Option<u8>,
    pub dormant: bool,
    pub out_of_play: bool,
    pub is_base: bool,
    pub victory_credits: u32,
    pub defeat_credits: u32,
    pub turn_income: u32,
    pub links: Vec<String>,
    pub can_attack: bool,
    pub can_land: bool,
    /// Source site id if a ground push along site links is legal.
    pub can_push_from: Option<String>,
}

/// Display snapshot for one body/star node on the galaxy map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcBodySummary {
    pub id: String,
    pub name: String,
    /// `"Planet"`, `"Station"`, or `"Star"`.
    pub kind: String,
    pub owner_label: String,
    pub owner_side: Option<u8>,
    pub held_by: Option<u8>,
    pub hold_bonus: u32,
    pub has_own_fleet: bool,
    pub has_enemy_fleet: bool,
    pub can_move_here: bool,
    pub can_build_fleet: bool,
    pub neighbors: Vec<String>,
    pub sites: Vec<GcSiteSummary>,
}

/// One purchasable unit or bonus card in `GcScreen::Purchase`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcShopItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub cost: u32,
    pub owned: bool,
    pub affordable: bool,
}

/// One selectable bonus card on `GcScreen::CardPick`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcCardChoice {
    pub id: String,
    pub name: String,
    pub description: String,
    pub slot: usize,
}

/// Post-battle result snapshot for `GcScreen::BattleResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcResultSummary {
    pub winner_label: String,
    pub winner_side: u8,
    pub human_won: bool,
    pub site_name: String,
    pub is_space_battle: bool,
    pub battle_credits: u32,
    pub site_income: u32,
    pub hold_bonus: u32,
    pub fleet_status: String,
    pub base_status: Option<String>,
    pub campaign_over: bool,
}

/// End-of-campaign snapshot for `GcScreen::CampaignEnd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcEndSummary {
    pub winner_label: String,
    pub winner_side: u8,
    pub victory_reason: String,
    pub turns_played: u32,
    pub battles_fought: u32,
    pub battles_won: u32,
    pub battle_log: Vec<String>,
}

/// One `.gcs` save entry on `GcScreen::Saves`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcSaveSummary {
    pub id: String,
    pub name: String,
    pub scenario: String,
    pub era: String,
    pub turn: u32,
    pub splitscreen: bool,
    pub missing_mods: Vec<String>,
    pub read_only: bool,
}

/// Extra pad/keyboard edges beyond `MenuInput` (§4.13).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcExtraInput {
    /// Pad Y / Keyboard P: open Purchase screen.
    pub shop: bool,
    /// Pad L1 / Keyboard Q: cycle to previous own fleet.
    pub prev_fleet: bool,
    /// Pad R1 / Keyboard E / Tab: cycle to next own fleet.
    pub next_fleet: bool,
    /// Pad X / Keyboard Delete: delete selected save in `Saves`.
    pub delete: bool,
}

/// Commands emitted from the Galactic Conquest UI back to `game`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GcUiCommand {
    StartScenario {
        scenario_id: String,
        difficulty: u8,
    },
    StartCustom(GcCustomSetup),
    ConfirmSides(Vec<(u8, u8)>),
    SelectBody(String),
    OpenBody(String),
    CloseBody,
    CycleFleet {
        delta: i8,
    },
    MoveFleet {
        to_body: String,
        land_site: Option<String>,
    },
    AttackSite {
        body_id: String,
        site_id: String,
    },
    LandSite {
        body_id: String,
        site_id: String,
    },
    PushSite {
        from_site: String,
        to_site: String,
    },
    BuildFleet {
        body_id: String,
    },
    OpenPurchase,
    BuyUnit {
        unit_id: String,
    },
    BuyCard {
        card_id: String,
    },
    SkipTurn,
    PickCard {
        side: u8,
        card_id: Option<String>,
    },
    ContinueAfterResult,
    ReturnToShell,
    OpenSaves {
        save_mode: bool,
    },
    SaveGame {
        save_id: Option<String>,
    },
    LoadGame {
        save_id: String,
    },
    DeleteSave {
        save_id: String,
    },
    QuitToShell,
}

/// Context-sensitive actions available on `GcScreen::BodyView`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyAction {
    Attack,
    Land,
    Push(String),
    MoveFleet,
    BuildFleet,
    Shop,
    Back,
}

impl BodyAction {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Attack => "Attack",
            Self::Land => "Land",
            Self::Push(_) => "Push",
            Self::MoveFleet => "Move Fleet",
            Self::BuildFleet => "Build Fleet",
            Self::Shop => "Shop",
            Self::Back => "Back",
        }
    }
}

/// Screen-space projected hyperlane segment for live galaxy overlay drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct GcProjectedLane {
    pub a_id: String,
    pub b_id: String,
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub highlighted: bool,
}

/// Screen-space projected planet/station/star marker on the galaxy overview.
#[derive(Debug, Clone, PartialEq)]
pub struct GcProjectedBody {
    pub id: String,
    pub name: String,
    pub pos: [f32; 2],
    pub owner_side: Option<u8>,
    pub held_by: Option<u8>,
    pub has_own_fleet: bool,
    pub has_enemy_fleet: bool,
    pub can_move_here: bool,
    pub is_star: bool,
}

/// Screen-space projected site beacon around a focused planet globe.
#[derive(Debug, Clone, PartialEq)]
pub struct GcProjectedBeacon {
    pub site_id: String,
    pub name: String,
    pub pos: [f32; 2],
    pub owner_side: Option<u8>,
    pub dormant: bool,
    pub out_of_play: bool,
}

/// Per-frame 2D projections computed by `GalaxyView` for the egui galaxy overlay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GcViewportOverlay {
    pub lanes: Vec<GcProjectedLane>,
    pub bodies: Vec<GcProjectedBody>,
    pub beacons: Vec<GcProjectedBeacon>,
}

/// Full display and navigation state for Galactic Conquest screens.
#[derive(Debug, Clone, PartialEq)]
pub struct GcUiState {
    pub screen: GcScreen,
    pub return_screen: GcScreen,
    pub from_split: bool,
    pub cursor: usize,
    pub secondary_cursor: usize,
    pub active_side: u8,
    pub active_side_name: String,
    pub era_name: String,
    pub side_names: [String; 2],
    pub credits: u32,
    pub turn: u32,
    pub victory_goal: String,
    pub fleet_count: usize,
    pub selected_fleet_body: Option<String>,
    pub scenarios: Vec<GcScenarioOption>,
    pub scenario_difficulty: u8,
    pub custom: GcCustomSetup,
    pub seats: Vec<GcSeatAssignment>,
    pub bodies: Vec<GcBodySummary>,
    pub selected_body: usize,
    pub selected_site: usize,
    pub purchase_tab: GcPurchaseTab,
    pub shop_units: Vec<GcShopItem>,
    pub shop_cards: Vec<GcShopItem>,
    pub held_cards: [Option<String>; 3],
    pub fleet_cost: u32,
    pub can_build_fleet_here: bool,
    pub card_pick_side: u8,
    pub card_pick_role_label: String,
    pub card_pick_choices: Vec<GcCardChoice>,
    pub battle_result: Option<GcResultSummary>,
    pub campaign_end: Option<GcEndSummary>,
    pub saves: Vec<GcSaveSummary>,
    pub saves_mode_save: bool,
    pub status_message: Option<String>,
    pub overlay: GcViewportOverlay,
}

impl Default for GcUiState {
    fn default() -> Self {
        Self {
            screen: GcScreen::ScenarioSelect,
            return_screen: GcScreen::GalaxyOverview,
            from_split: false,
            cursor: 0,
            secondary_cursor: 0,
            active_side: 0,
            active_side_name: "Republic".into(),
            era_name: "Clone Wars".into(),
            side_names: ["Republic".into(), "CIS".into()],
            credits: 100,
            turn: 1,
            victory_goal: "Total Conquest".into(),
            fleet_count: 1,
            selected_fleet_body: None,
            scenarios: stock_scenarios(),
            scenario_difficulty: 2,
            custom: GcCustomSetup::default(),
            seats: vec![GcSeatAssignment {
                seat: 0,
                name: "P1".into(),
                side: 0,
            }],
            bodies: Vec::new(),
            selected_body: 0,
            selected_site: 0,
            purchase_tab: GcPurchaseTab::Units,
            shop_units: Vec::new(),
            shop_cards: Vec::new(),
            held_cards: [None, None, None],
            fleet_cost: 100,
            can_build_fleet_here: false,
            card_pick_side: 0,
            card_pick_role_label: "Attacker".into(),
            card_pick_choices: Vec::new(),
            battle_result: None,
            campaign_end: None,
            saves: Vec::new(),
            saves_mode_save: false,
            status_message: None,
            overlay: GcViewportOverlay::default(),
        }
    }
}

/// The four stock BF2 Galactic Conquest scenarios (§4.5).
pub fn stock_scenarios() -> Vec<GcScenarioOption> {
    vec![
        GcScenarioOption {
            id: "cw_rep".into(),
            label: "Republic — Clone Wars".into(),
            era: "Clone Wars".into(),
            human_side: "Republic".into(),
            description: "Lead the Grand Army of the Republic against the Separatist Alliance."
                .into(),
        },
        GcScenarioOption {
            id: "cw_cis".into(),
            label: "CIS — Clone Wars".into(),
            era: "Clone Wars".into(),
            human_side: "CIS".into(),
            description: "Command the Separatist droid armies to overthrow the Republic.".into(),
        },
        GcScenarioOption {
            id: "gcw_all".into(),
            label: "Rebel Alliance — Galactic Civil War".into(),
            era: "Galactic Civil War".into(),
            human_side: "Rebels".into(),
            description: "Rally the Rebel Alliance to free the galaxy from Imperial rule.".into(),
        },
        GcScenarioOption {
            id: "gcw_imp".into(),
            label: "Galactic Empire — Galactic Civil War".into(),
            era: "Galactic Civil War".into(),
            human_side: "Empire".into(),
            description: "Crush the Rebellion and secure Imperial order across the galaxy.".into(),
        },
    ]
}

impl GcUiState {
    /// Whether the current screen renders over the 3D galaxy scene (`bf2_gal1`)
    /// rather than the shell background movie.
    pub fn uses_galaxy_scene(&self) -> bool {
        matches!(
            self.screen,
            GcScreen::GalaxyOverview
                | GcScreen::BodyView
                | GcScreen::Purchase
                | GcScreen::CardPick
                | GcScreen::BattleResult
                | GcScreen::CampaignEnd
                | GcScreen::GcPause
        )
    }

    /// Switch to `screen` and reset its primary/secondary cursors.
    pub fn set_screen(&mut self, screen: GcScreen) {
        self.screen = screen;
        self.cursor = 0;
        self.secondary_cursor = 0;
    }

    /// Currently focused body summary, if any.
    pub fn current_body(&self) -> Option<&GcBodySummary> {
        self.bodies.get(self.selected_body)
    }

    /// Currently focused site summary on the focused body, if any.
    pub fn current_site(&self) -> Option<&GcSiteSummary> {
        self.current_body()?.sites.get(self.selected_site)
    }

    /// Context-sensitive action list for `GcScreen::BodyView`.
    pub fn body_actions(&self) -> Vec<BodyAction> {
        let mut actions = Vec::new();
        if let Some(site) = self.current_site() {
            if !site.dormant && !site.out_of_play {
                if site.can_attack {
                    actions.push(BodyAction::Attack);
                }
                if site.can_land {
                    actions.push(BodyAction::Land);
                }
                if let Some(from) = &site.can_push_from {
                    actions.push(BodyAction::Push(from.clone()));
                }
            }
        }
        if let Some(body) = self.current_body() {
            if body.can_move_here {
                actions.push(BodyAction::MoveFleet);
            }
            if body.can_build_fleet {
                actions.push(BodyAction::BuildFleet);
            }
        }
        actions.push(BodyAction::Shop);
        actions.push(BodyAction::Back);
        actions
    }

    fn scenario_row_count(&self) -> usize {
        self.scenarios.len() + 2 // + Custom/Versus + Load
    }

    fn purchase_row_count(&self) -> usize {
        match self.purchase_tab {
            GcPurchaseTab::Units => self.shop_units.len(),
            GcPurchaseTab::Cards => self.shop_cards.len(),
            GcPurchaseTab::Fleet => 1,
        }
    }

    fn card_pick_row_count(&self) -> usize {
        self.card_pick_choices.len() + 1 // + "No Card"
    }

    fn saves_row_count(&self) -> usize {
        self.saves.len() + usize::from(self.saves_mode_save)
    }

    fn has_free_card_slot(&self) -> bool {
        self.held_cards.iter().any(Option::is_none)
    }
}

fn wrap_step(current: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    (current as isize + delta).rem_euclid(len as isize) as usize
}

/// Step Galactic Conquest input directly on `GcUiState`.
/// Returns `(Option<GcUiCommand>, leave_gc_to_shell, sound_cue)`.
pub fn step_state(
    gc: &mut GcUiState,
    input: MenuInput,
    start: bool,
    extra: GcExtraInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    match gc.screen {
        GcScreen::ScenarioSelect => step_scenario_select(gc, input),
        GcScreen::CustomSetup => step_custom_setup(gc, input),
        GcScreen::Sides => step_sides(gc, input),
        GcScreen::GalaxyOverview => step_galaxy_overview(gc, input, start, extra),
        GcScreen::BodyView => step_body_view(gc, input, start, extra),
        GcScreen::Purchase => step_purchase(gc, input),
        GcScreen::CardPick => step_card_pick(gc, input),
        GcScreen::BattleResult => step_battle_result(gc, input, start),
        GcScreen::CampaignEnd => step_campaign_end(input, start),
        GcScreen::GcPause => step_gc_pause(gc, input, start),
        GcScreen::Saves => step_saves(gc, input, extra),
    }
}

fn step_scenario_select(
    gc: &mut GcUiState,
    input: MenuInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.back {
        return (None, true, Some(MenuSound::Exit));
    }
    let count = gc.scenario_row_count();
    if input.up {
        gc.cursor = wrap_step(gc.cursor, count, -1);
        return (None, false, Some(MenuSound::Select));
    }
    if input.down {
        gc.cursor = wrap_step(gc.cursor, count, 1);
        return (None, false, Some(MenuSound::Select));
    }
    if input.left && gc.scenario_difficulty > 1 {
        gc.scenario_difficulty -= 1;
        return (None, false, Some(MenuSound::Select));
    }
    if input.right && gc.scenario_difficulty < 4 {
        gc.scenario_difficulty += 1;
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, false, None);
    }
    let n = gc.scenarios.len();
    if gc.cursor < n {
        let scenario_id = gc.scenarios[gc.cursor].id.clone();
        let difficulty = gc.scenario_difficulty;
        (
            Some(GcUiCommand::StartScenario {
                scenario_id,
                difficulty,
            }),
            false,
            Some(MenuSound::Accept),
        )
    } else if gc.cursor == n {
        gc.set_screen(GcScreen::CustomSetup);
        (None, false, Some(MenuSound::Accept))
    } else {
        gc.return_screen = GcScreen::ScenarioSelect;
        gc.saves_mode_save = false;
        gc.set_screen(GcScreen::Saves);
        (
            Some(GcUiCommand::OpenSaves { save_mode: false }),
            false,
            Some(MenuSound::Accept),
        )
    }
}

fn step_custom_setup(
    gc: &mut GcUiState,
    input: MenuInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    const ROWS: usize = 7;
    if input.back {
        gc.set_screen(GcScreen::ScenarioSelect);
        return (None, false, Some(MenuSound::Exit));
    }
    if input.up {
        gc.cursor = wrap_step(gc.cursor, ROWS, -1);
        return (None, false, Some(MenuSound::Select));
    }
    if input.down {
        gc.cursor = wrap_step(gc.cursor, ROWS, 1);
        return (None, false, Some(MenuSound::Select));
    }
    let delta: isize = if input.left {
        -1
    } else if input.right {
        1
    } else {
        0
    };
    if delta != 0 {
        match gc.cursor {
            0 => {
                let len = gc.custom.eras.len().max(1);
                gc.custom.era_index = wrap_step(gc.custom.era_index, len, delta);
            }
            1 => gc.custom.random_layout = !gc.custom.random_layout,
            2 => gc.custom.victory_type = gc.custom.victory_type.step(delta),
            3 => {
                let step = match gc.custom.victory_type {
                    GcVictoryType::CreditsLimit => 100i32,
                    _ => 5i32,
                };
                let min_v = match gc.custom.victory_type {
                    GcVictoryType::CreditsLimit => 200,
                    _ => 5,
                };
                let next = (gc.custom.victory_limit as i32 + step * delta as i32).max(min_v);
                gc.custom.victory_limit = next as u32;
            }
            4 => {
                let next = (gc.custom.difficulty as isize + delta).clamp(1, 4);
                gc.custom.difficulty = next as u8;
            }
            5 => gc.custom.mod_sites = !gc.custom.mod_sites,
            _ => {}
        }
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, false, None);
    }
    match gc.cursor {
        1 => {
            gc.custom.random_layout = !gc.custom.random_layout;
            (None, false, Some(MenuSound::Select))
        }
        5 => {
            gc.custom.mod_sites = !gc.custom.mod_sites;
            (None, false, Some(MenuSound::Select))
        }
        6 => {
            if gc.from_split || gc.custom.versus {
                gc.set_screen(GcScreen::Sides);
                (None, false, Some(MenuSound::Accept))
            } else {
                (
                    Some(GcUiCommand::StartCustom(gc.custom.clone())),
                    false,
                    Some(MenuSound::Accept),
                )
            }
        }
        _ => (None, false, None),
    }
}

fn step_sides(
    gc: &mut GcUiState,
    input: MenuInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.back {
        gc.set_screen(GcScreen::CustomSetup);
        return (None, false, Some(MenuSound::Exit));
    }
    let count = gc.seats.len() + 1;
    if input.up {
        gc.cursor = wrap_step(gc.cursor, count, -1);
        return (None, false, Some(MenuSound::Select));
    }
    if input.down {
        gc.cursor = wrap_step(gc.cursor, count, 1);
        return (None, false, Some(MenuSound::Select));
    }
    if (input.left || input.right) && gc.cursor < gc.seats.len() {
        gc.seats[gc.cursor].side = 1 - (gc.seats[gc.cursor].side % 2);
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, false, None);
    }
    if gc.cursor < gc.seats.len() {
        gc.seats[gc.cursor].side = 1 - (gc.seats[gc.cursor].side % 2);
        return (None, false, Some(MenuSound::Select));
    }
    let pairs = gc.seats.iter().map(|s| (s.seat, s.side)).collect();
    (
        Some(GcUiCommand::ConfirmSides(pairs)),
        false,
        Some(MenuSound::Accept),
    )
}

fn step_galaxy_overview(
    gc: &mut GcUiState,
    input: MenuInput,
    start: bool,
    extra: GcExtraInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if start || input.back {
        gc.return_screen = GcScreen::GalaxyOverview;
        gc.set_screen(GcScreen::GcPause);
        return (None, false, Some(MenuSound::Select));
    }
    if extra.shop {
        gc.return_screen = GcScreen::GalaxyOverview;
        gc.set_screen(GcScreen::Purchase);
        return (Some(GcUiCommand::OpenPurchase), false, Some(MenuSound::Accept));
    }
    if extra.prev_fleet {
        return (
            Some(GcUiCommand::CycleFleet { delta: -1 }),
            false,
            Some(MenuSound::Select),
        );
    }
    if extra.next_fleet {
        return (
            Some(GcUiCommand::CycleFleet { delta: 1 }),
            false,
            Some(MenuSound::Select),
        );
    }
    let n = gc.bodies.len();
    if n > 0 && (input.up || input.left || input.down || input.right) {
        let delta = if input.up || input.left { -1 } else { 1 };
        gc.selected_body = wrap_step(gc.selected_body, n, delta);
        let id = gc.bodies[gc.selected_body].id.clone();
        return (
            Some(GcUiCommand::SelectBody(id)),
            false,
            Some(MenuSound::Select),
        );
    }
    if input.confirm {
        if let Some(body) = gc.current_body() {
            let id = body.id.clone();
            gc.selected_site = 0;
            gc.secondary_cursor = 0;
            gc.screen = GcScreen::BodyView;
            return (
                Some(GcUiCommand::OpenBody(id)),
                false,
                Some(MenuSound::Accept),
            );
        }
    }
    (None, false, None)
}

fn step_body_view(
    gc: &mut GcUiState,
    input: MenuInput,
    start: bool,
    extra: GcExtraInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if start {
        gc.return_screen = GcScreen::BodyView;
        gc.set_screen(GcScreen::GcPause);
        return (None, false, Some(MenuSound::Select));
    }
    if input.back {
        gc.screen = GcScreen::GalaxyOverview;
        return (Some(GcUiCommand::CloseBody), false, Some(MenuSound::Exit));
    }
    if extra.shop {
        gc.return_screen = GcScreen::BodyView;
        gc.set_screen(GcScreen::Purchase);
        return (Some(GcUiCommand::OpenPurchase), false, Some(MenuSound::Accept));
    }
    let site_count = gc.current_body().map_or(0, |b| b.sites.len());
    if site_count > 0 && (input.up || input.down) {
        let delta = if input.up { -1 } else { 1 };
        gc.selected_site = wrap_step(gc.selected_site, site_count, delta);
        gc.secondary_cursor = 0;
        return (None, false, Some(MenuSound::Select));
    }
    let actions = gc.body_actions();
    if input.left || input.right {
        let delta = if input.left { -1 } else { 1 };
        gc.secondary_cursor = wrap_step(gc.secondary_cursor, actions.len(), delta);
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, false, None);
    }
    let action = actions
        .get(gc.secondary_cursor)
        .cloned()
        .unwrap_or(BodyAction::Back);
    execute_body_action(gc, action)
}

fn execute_body_action(
    gc: &mut GcUiState,
    action: BodyAction,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    let body_id = gc
        .current_body()
        .map(|b| b.id.clone())
        .unwrap_or_default();
    let site_id = gc
        .current_site()
        .map(|s| s.id.clone())
        .unwrap_or_default();
    match action {
        BodyAction::Attack => (
            Some(GcUiCommand::AttackSite { body_id, site_id }),
            false,
            Some(MenuSound::Accept),
        ),
        BodyAction::Land => (
            Some(GcUiCommand::LandSite { body_id, site_id }),
            false,
            Some(MenuSound::Accept),
        ),
        BodyAction::Push(from_site) => (
            Some(GcUiCommand::PushSite {
                from_site,
                to_site: site_id,
            }),
            false,
            Some(MenuSound::Accept),
        ),
        BodyAction::MoveFleet => (
            Some(GcUiCommand::MoveFleet {
                to_body: body_id,
                land_site: (!site_id.is_empty()).then_some(site_id),
            }),
            false,
            Some(MenuSound::Accept),
        ),
        BodyAction::BuildFleet => (
            Some(GcUiCommand::BuildFleet { body_id }),
            false,
            Some(MenuSound::Accept),
        ),
        BodyAction::Shop => {
            gc.return_screen = GcScreen::BodyView;
            gc.set_screen(GcScreen::Purchase);
            (Some(GcUiCommand::OpenPurchase), false, Some(MenuSound::Accept))
        }
        BodyAction::Back => {
            gc.screen = GcScreen::GalaxyOverview;
            (Some(GcUiCommand::CloseBody), false, Some(MenuSound::Exit))
        }
    }
}

fn step_purchase(
    gc: &mut GcUiState,
    input: MenuInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.back {
        let to = gc.return_screen;
        gc.screen = to;
        return (None, false, Some(MenuSound::Exit));
    }
    if input.left || input.right {
        let delta = if input.left { -1 } else { 1 };
        gc.purchase_tab = gc.purchase_tab.step(delta);
        gc.cursor = 0;
        return (None, false, Some(MenuSound::Select));
    }
    let count = gc.purchase_row_count();
    if count > 0 && (input.up || input.down) {
        let delta = if input.up { -1 } else { 1 };
        gc.cursor = wrap_step(gc.cursor, count, delta);
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, false, None);
    }
    match gc.purchase_tab {
        GcPurchaseTab::Units => {
            let Some(item) = gc.shop_units.get(gc.cursor) else {
                return (None, false, None);
            };
            if item.owned || !item.affordable {
                return (None, false, None);
            }
            (
                Some(GcUiCommand::BuyUnit {
                    unit_id: item.id.clone(),
                }),
                false,
                Some(MenuSound::Accept),
            )
        }
        GcPurchaseTab::Cards => {
            let Some(item) = gc.shop_cards.get(gc.cursor) else {
                return (None, false, None);
            };
            if !item.affordable || !gc.has_free_card_slot() {
                return (None, false, None);
            }
            (
                Some(GcUiCommand::BuyCard {
                    card_id: item.id.clone(),
                }),
                false,
                Some(MenuSound::Accept),
            )
        }
        GcPurchaseTab::Fleet => {
            if !gc.can_build_fleet_here || gc.credits < gc.fleet_cost {
                return (None, false, None);
            }
            let body_id = gc
                .current_body()
                .map(|b| b.id.clone())
                .unwrap_or_default();
            (
                Some(GcUiCommand::BuildFleet { body_id }),
                false,
                Some(MenuSound::Accept),
            )
        }
    }
}

fn step_card_pick(
    gc: &mut GcUiState,
    input: MenuInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    let count = gc.card_pick_row_count();
    if input.up {
        gc.cursor = wrap_step(gc.cursor, count, -1);
        return (None, false, Some(MenuSound::Select));
    }
    if input.down {
        gc.cursor = wrap_step(gc.cursor, count, 1);
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, false, None);
    }
    let card_id = gc.card_pick_choices.get(gc.cursor).map(|c| c.id.clone());
    (
        Some(GcUiCommand::PickCard {
            side: gc.card_pick_side,
            card_id,
        }),
        false,
        Some(MenuSound::Accept),
    )
}

fn step_battle_result(
    _gc: &mut GcUiState,
    input: MenuInput,
    start: bool,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.confirm || start {
        return (
            Some(GcUiCommand::ContinueAfterResult),
            false,
            Some(MenuSound::Accept),
        );
    }
    (None, false, None)
}

fn step_campaign_end(
    input: MenuInput,
    start: bool,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.confirm || input.back || start {
        return (
            Some(GcUiCommand::ReturnToShell),
            false,
            Some(MenuSound::Accept),
        );
    }
    (None, false, None)
}

fn step_gc_pause(
    gc: &mut GcUiState,
    input: MenuInput,
    start: bool,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    const ROWS: usize = 5;
    if input.back || (start && !input.confirm) {
        let to = gc.return_screen;
        gc.screen = to;
        return (None, false, Some(MenuSound::Exit));
    }
    if input.up {
        gc.cursor = wrap_step(gc.cursor, ROWS, -1);
        return (None, false, Some(MenuSound::Select));
    }
    if input.down {
        gc.cursor = wrap_step(gc.cursor, ROWS, 1);
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, false, None);
    }
    match gc.cursor {
        0 => {
            let to = gc.return_screen;
            gc.screen = to;
            (None, false, Some(MenuSound::Accept))
        }
        1 => {
            gc.saves_mode_save = true;
            gc.set_screen(GcScreen::Saves);
            (
                Some(GcUiCommand::OpenSaves { save_mode: true }),
                false,
                Some(MenuSound::Accept),
            )
        }
        2 => (
            Some(GcUiCommand::SaveGame { save_id: None }),
            false,
            Some(MenuSound::Accept),
        ),
        3 => {
            gc.saves_mode_save = false;
            gc.set_screen(GcScreen::Saves);
            (
                Some(GcUiCommand::OpenSaves { save_mode: false }),
                false,
                Some(MenuSound::Accept),
            )
        }
        _ => (Some(GcUiCommand::QuitToShell), false, Some(MenuSound::Accept)),
    }
}

fn step_saves(
    gc: &mut GcUiState,
    input: MenuInput,
    extra: GcExtraInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.back {
        let to = if gc.return_screen == GcScreen::ScenarioSelect {
            GcScreen::ScenarioSelect
        } else {
            GcScreen::GcPause
        };
        gc.set_screen(to);
        return (None, false, Some(MenuSound::Exit));
    }
    let count = gc.saves_row_count();
    if count > 0 && (input.up || input.down) {
        let delta = if input.up { -1 } else { 1 };
        gc.cursor = wrap_step(gc.cursor, count, delta);
        return (None, false, Some(MenuSound::Select));
    }
    let save_idx = if gc.saves_mode_save {
        gc.cursor.checked_sub(1)
    } else {
        Some(gc.cursor)
    };
    if extra.delete {
        if let Some(save) = save_idx.and_then(|i| gc.saves.get(i)) {
            return (
                Some(GcUiCommand::DeleteSave {
                    save_id: save.id.clone(),
                }),
                false,
                Some(MenuSound::Accept),
            );
        }
    }
    if !input.confirm {
        return (None, false, None);
    }
    if gc.saves_mode_save {
        if gc.cursor == 0 {
            return (
                Some(GcUiCommand::SaveGame { save_id: None }),
                false,
                Some(MenuSound::Accept),
            );
        }
        if let Some(save) = save_idx.and_then(|i| gc.saves.get(i)) {
            return (
                Some(GcUiCommand::SaveGame {
                    save_id: Some(save.id.clone()),
                }),
                false,
                Some(MenuSound::Accept),
            );
        }
    } else if let Some(save) = save_idx.and_then(|i| gc.saves.get(i)) {
        return (
            Some(GcUiCommand::LoadGame {
                save_id: save.id.clone(),
            }),
            false,
            Some(MenuSound::Accept),
        );
    }
    (None, false, None)
}

impl ShellMenus {
    /// Step `Page::GalacticConquest` using standard `MenuInput` + `start`.
    pub(super) fn step_galactic(&mut self, input: MenuInput, start: bool) -> Option<ShellCommand> {
        self.step_galactic_with_extra(input, start, GcExtraInput::default())
    }

    /// Step `Page::GalacticConquest` with extra GC shortcuts (`Y`/Shop, `L1`/`R1` fleets, `Delete`).
    pub fn step_galactic_with_extra(
        &mut self,
        input: MenuInput,
        start: bool,
        extra: GcExtraInput,
    ) -> Option<ShellCommand> {
        if self.page != Page::GalacticConquest {
            return None;
        }
        let (cmd, leave, cue) = step_state(&mut self.galactic, input, start, extra);
        if let Some(sound) = cue {
            self.cues.play(sound);
        }
        if leave {
            let back_page = if self.galactic.from_split {
                Page::SplitModes
            } else {
                Page::Singleplayer
            };
            self.go(back_page);
            return None;
        }
        cmd.map(ShellCommand::Galactic)
    }
}

mod draw;
pub use draw::draw_galactic_egui;

#[cfg(test)]
mod tests;
