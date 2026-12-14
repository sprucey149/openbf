//! Galactic Conquest shell UI (`GALACTIC_CONQUEST.md` §4.5, §4.11, §4.13, P6).
//!
//! Pure, headless-testable state snapshots (`GcUiState` and summaries),
//! `GcUiCommand`s emitted back to `game` via `ShellCommand::Galactic`, pad/keyboard
//! navigation (`ShellMenus::step_galactic` / `step_galactic_with_extra`), and the
//! drawing and hit test of every screen through the shell's shared components
//! (`view`: the shell stack, the value stack, the list window and popups, the HUD
//! primitives). The mouse goes through the same steps: a pointer target becomes a
//! press (`hit::press_for`), hover focusing and a click confirming.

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
            Self::CreditsLimit => "Credit Acquisition",
            Self::BaseConquest => "Base Conquest",
        }
    }

    pub fn step(self, delta: isize) -> Self {
        let idx = Self::ALL.iter().position(|&v| v == self).unwrap_or(0) as isize;
        Self::ALL[(idx + delta).rem_euclid(Self::ALL.len() as isize) as usize]
    }

    /// Whether this victory mode shows a numeric limit row (`ifs_freeform_customsetup`
    /// `listtags_val`: only Turn Limit and Credits Limit).
    pub fn has_limit(self) -> bool {
        matches!(self, Self::TurnLimit | Self::CreditsLimit)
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
    /// This machine may move the seat (a LAN guest moves only its own seats).
    pub editable: bool,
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

/// One side's panel on `GcScreen::BattleResult` (`ifs_freeform_result`
/// main.f1): battle credits, planets held and their credits, the total.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcResultPanel {
    pub name: String,
    pub side: u8,
    pub won: bool,
    pub battle_credits: u32,
    pub planets: u32,
    pub planet_credits: u32,
    pub total: u32,
}

/// Post-battle result for `GcScreen::BattleResult`: player's panel first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcResultSummary {
    pub winner_label: String,
    pub winner_side: u8,
    pub human_won: bool,
    pub panels: [GcResultPanel; 2],
    pub campaign_over: bool,
}

/// End-of-campaign snapshot for `GcScreen::CampaignEnd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcEndSummary {
    pub winner_label: String,
    pub winner_side: u8,
    /// The winner is this machine's side: the banner shows its top half.
    pub human_won: bool,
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
    /// A LAN campaign's save (its sides were commanded over LAN).
    pub lan: bool,
    pub missing_mods: Vec<String>,
    pub read_only: bool,
}

/// Extra pad/keyboard edges beyond `MenuInput` (§4.13).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcExtraInput {
    /// Pad Y / Keyboard P: open Purchase screen.
    pub shop: bool,
    /// Pad L1 / Keyboard Page Up: the left shoulder tab (the galaxy's Bonus).
    pub prev_fleet: bool,
    /// Pad R1 / Keyboard Page Down: the right shoulder tab (the galaxy's Units).
    pub next_fleet: bool,
    /// Pad L2 / Keyboard Minus / wheel down: zoom the map out (Zoom 1 to 0,
    /// the planet back to the map; `ifs_freeform_fleet` main.f11).
    pub zoom_out: bool,
    /// Pad R2 / Keyboard Equal / wheel up: zoom in (Zoom 0 to 1, Zoom 1 to
    /// the planet; main.f12).
    pub zoom_in: bool,
    /// Pad X / Keyboard Delete: delete selected save in `Saves`.
    pub delete: bool,
    /// Pad X / Keyboard Space: end the turn on `GalaxyOverview` (the shell's
    /// Square is its Done, as on the stats pages).
    pub end_turn: bool,
    /// A click on a galaxy marker (`GalaxyOverview`): select that body (its index in
    /// `GcUiState::bodies`), as a direction press selects a neighbour.
    pub select_body: Option<usize>,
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
    /// One seat moved to `side` on the sides screen (LAN: sent to the host).
    SetSeatSide {
        seat: u8,
        side: u8,
    },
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
    /// The GC menu's Options row: the shared Options pages over the GC screens.
    OpenOptions,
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
    /// True for the active move-target lane between the selected fleet and target planet
    /// (`ifs_freeform_main` `DrawLanes` main.f23 pc 33-48: full alpha + scrolling pulse).
    pub is_target_lane: bool,
}

/// Screen-space projected planet/station/star marker on the galaxy overview.
#[derive(Debug, Clone, PartialEq)]
pub struct GcProjectedBody {
    pub id: String,
    pub name: String,
    pub pos: [f32; 2],
    /// Pixels per world unit at this body's camera distance (0 when unprojected).
    pub scale_px: f32,
    pub owner_side: Option<u8>,
    pub held_by: Option<u8>,
    pub has_own_fleet: bool,
    pub has_enemy_fleet: bool,
    pub can_move_here: bool,
    pub is_star: bool,
}

/// Screen-space projected fleet billboard (`ifs_freeform_main` `DrawFleetIcons` main.f28).
#[derive(Debug, Clone, PartialEq)]
pub struct GcProjectedFleet {
    pub body_id: String,
    pub side: u8,
    pub pos: [f32; 2],
    /// Projected billboard size in physical pixels (`16.0` world units).
    pub size_px: f32,
    /// Texture sheet names in `common_bf2/shell/textures/` (e.g. `all_fleet_normal_icon`).
    pub icon: String,
    pub stroke: String,
    /// The moving side's fleet: its stroke pulses.
    pub pulsing: bool,
    /// The fleet picked up to move: it also brightens.
    pub picked: bool,
    /// The stroke alone, where a picked fleet would go or a fleet would be
    /// built (`ifs_freeform_fleet` main.f21 pc 78-106).
    pub ghost: bool,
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

/// Per-frame 2D projections computed by `GalaxyView` for the galaxy overlay, in the
/// window's physical pixels (the HUD pass's own).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GcViewportOverlay {
    pub lanes: Vec<GcProjectedLane>,
    pub bodies: Vec<GcProjectedBody>,
    pub fleets: Vec<GcProjectedFleet>,
    pub beacons: Vec<GcProjectedBeacon>,
    /// Elapsed animation clock in seconds (drives cursor/fleet pulse and lane scroll).
    pub clock: f32,
}

/// One seat's view-only GC menu (section 4.13): a seat that may not act opens it with Start
/// (keyboard: Esc) over the live screens, which the commander keeps driving. Only Resume,
/// and on a LAN guest Leave Game, can be chosen.
#[derive(Debug, Clone, PartialEq)]
pub struct GcViewMenu {
    /// The seat that opened it (the screens' seat id: party seat, or LAN slot).
    pub seat: u8,
    /// The opener's local seat (0-3): which corner the overlay takes.
    pub pane: u8,
    /// The opener's name, shown on the overlay.
    pub name: String,
    /// The highlighted row among the menu's rows ([`gc_menu_rows`]).
    pub cursor: usize,
}

/// The GC menu's rows (also the view-only menu's): PS2 `ifs_freeform_menu`
/// f3 pc 85-158, plus `[ours]` Save As New (openbf keeps several saves per
/// campaign). replace: drop it when Save Game asks for a slot.
pub const GC_MENU_ROWS: [&str; 6] = [
    "Resume Game",
    "Options",
    "Save Game",
    "Save As New",
    "Load Game",
    "Quit",
];

/// The view-only menu's extra row on a LAN guest: leaving the LAN game is its own choice.
pub const GC_MENU_LEAVE: &str = "Leave Game";

/// The view-only menu's rows and whether each can be chosen: the GC menu's rows, only Resume
/// enabled, and on a LAN guest Leave Game.
pub fn gc_view_menu_rows(gc: &GcUiState) -> Vec<(&'static str, bool)> {
    let mut rows: Vec<(&'static str, bool)> = GC_MENU_ROWS.iter().map(|r| (*r, false)).collect();
    rows[0].1 = true;
    if gc.lan_guest {
        rows.push((GC_MENU_LEAVE, true));
    }
    rows
}

/// Why the view-only menu's Save and Quit are off.
pub fn gc_view_menu_reason(gc: &GcUiState) -> String {
    if gc.lan_guest {
        return "The host runs this campaign; your copy is in your save list".into();
    }
    match &gc.focus_name {
        Some(who) => format!("Only {who} can save or quit"),
        None => "Only the commander can save or quit".into(),
    }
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
    /// Faction code (`"rep"`, `"cis"`, `"all"`, `"imp"`) for `seal_<side>` art.
    pub active_side_code: String,
    /// Splitscreen: the seat commanding the active side ("P2" or its profile name), shown
    /// beside the side's name on the overview (section 4.9). `None` alone.
    pub commander: Option<String>,
    pub era_name: String,
    pub side_names: [String; 2],
    pub side_codes: [String; 2],
    /// When true, the galaxy camera zooms out to PS2 Zoom 0 `(0, 200, 480)` instead
    /// of the default Zoom 1 planet-tracking view `(0, 100, 150)`.
    pub galaxy_zoom_out: bool,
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
    /// The save `Saves` asks about before deleting it (pad Square or a click
    /// on the Delete help once): the shared Yes / No popup.
    pub delete_confirm: Option<String>,
    /// The delete popup's focus is on Yes. It opens on No, as the campaign
    /// save list and the PS2 do (`[ours]` for GC: the original has no GC save
    /// list of its own).
    pub delete_focus_yes: bool,
    /// The save list's first shown row ([`super::campaign_saves::list_first`]).
    pub list_first: usize,
    /// The galaxy marker under the pointer this frame (its index in `bodies`): drawn
    /// highlighted only, so the camera does not chase the pointer.
    pub hover_body: Option<usize>,
    pub status_message: Option<String>,
    pub overlay: GcViewportOverlay,
    /// This machine may act now (single player: always). A LAN watcher, or a
    /// commander whose turn it is not, browses: turn actions, purchases and
    /// card picks are shown disabled.
    pub can_act: bool,
    /// Whom this machine waits for while it cannot act ("Waiting for <name>").
    pub waiting_for: Option<String>,
    /// A LAN guest: the setup and sides are the host's to start.
    pub lan_guest: bool,
    /// The seat that may act now, by name (`None`: nobody here), for the view-only menu.
    pub focus_name: Option<String>,
    /// Open view-only GC menus, one per seat that opened one (section 4.13).
    pub view_menus: Vec<GcViewMenu>,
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
            active_side_code: "rep".into(),
            commander: None,
            era_name: "Clone Wars".into(),
            side_names: ["Republic".into(), "CIS".into()],
            side_codes: ["rep".into(), "cis".into()],
            galaxy_zoom_out: false,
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
                editable: true,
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
            delete_confirm: None,
            delete_focus_yes: false,
            list_first: 0,
            hover_body: None,
            status_message: None,
            overlay: GcViewportOverlay::default(),
            can_act: true,
            waiting_for: None,
            lan_guest: false,
            focus_name: None,
            view_menus: Vec::new(),
        }
    }
}

/// The four stock BF2 Galactic Conquest scenarios (§4.5).
pub fn stock_scenarios() -> Vec<GcScenarioOption> {
    vec![
        GcScenarioOption {
            id: "cw_rep".into(),
            label: "Republic - Clone Wars".into(),
            era: "Clone Wars".into(),
            human_side: "Republic".into(),
            description: "Lead the Grand Army of the Republic against the Separatist Alliance."
                .into(),
        },
        GcScenarioOption {
            id: "cw_cis".into(),
            label: "CIS - Clone Wars".into(),
            era: "Clone Wars".into(),
            human_side: "CIS".into(),
            description: "Command the Separatist droid armies to overthrow the Republic.".into(),
        },
        GcScenarioOption {
            id: "gcw_all".into(),
            label: "Rebel Alliance - Galactic Civil War".into(),
            era: "Galactic Civil War".into(),
            human_side: "Rebels".into(),
            description: "Rally the Rebel Alliance to free the galaxy from Imperial rule.".into(),
        },
        GcScenarioOption {
            id: "gcw_imp".into(),
            label: "Galactic Empire - Galactic Civil War".into(),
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
        self.delete_confirm = None;
        self.list_first = 0;
    }

    /// First step of deleting save `id`: ask, delete nothing yet. The question
    /// opens on No.
    pub fn ask_delete(&mut self, id: &str) {
        self.delete_confirm = Some(id.to_owned());
        self.delete_focus_yes = false;
    }

    /// The answer to [`Self::ask_delete`]: yes deletes the save asked about.
    pub fn answer_delete(&mut self, yes: bool) -> Option<GcUiCommand> {
        let save_id = self.delete_confirm.take()?;
        yes.then_some(GcUiCommand::DeleteSave { save_id })
    }

    /// Whether this screen opens the purchase menu on the shop button (pad North, keyboard P;
    /// section 4.13): the galaxy overview and the body view.
    pub fn opens_shop(&self) -> bool {
        matches!(self.screen, GcScreen::GalaxyOverview | GcScreen::BodyView)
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
        if !self.can_act {
            // A watcher browses the body and the shop; it acts on neither.
            actions.push(BodyAction::Shop);
            actions.push(BodyAction::Back);
            return actions;
        }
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

    pub(crate) fn saves_row_count(&self) -> usize {
        self.saves.len() + usize::from(self.saves_mode_save)
    }

    pub(crate) fn has_free_card_slot(&self) -> bool {
        self.held_cards.iter().any(Option::is_none)
    }
}

fn wrap_step(current: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    (current as isize + delta).rem_euclid(len as isize) as usize
}

/// The node a stick or arrow press moves to on the galaxy overview (section 4.13): among
/// `neighbours` (id, screen position), the one whose screen direction from `origin` best
/// matches `aim` (`+x` right, `+y` up), ahead of it only. Ties go to the lower id.
pub fn lane_step<'a>(
    origin: [f32; 2],
    aim: [f32; 2],
    neighbours: impl IntoIterator<Item = (&'a str, [f32; 2])>,
) -> Option<&'a str> {
    let len = aim[0].hypot(aim[1]);
    if len <= 1e-6 {
        return None;
    }
    // Screen y grows downward.
    let aim = glam::Vec2::new(aim[0], -aim[1]) / len;
    let origin = glam::Vec2::from(origin);
    neighbours
        .into_iter()
        .filter_map(|(id, pos)| {
            let delta = glam::Vec2::from(pos) - origin;
            let dist = delta.length();
            if dist <= 1e-4 {
                return None;
            }
            let dot = (delta / dist).dot(aim);
            (dot > 0.0).then_some((dot, id))
        })
        .max_by(|(da, ida), (db, idb)| da.total_cmp(db).then_with(|| idb.cmp(ida)))
        .map(|(_, id)| id)
}

impl GcUiState {
    /// The body a direction press moves the overview cursor to (section 4.13): the selected
    /// body's lane neighbour nearest the direction on screen. With no lane neighbour that way,
    /// the nearest-direction body of all, so a body off this era's lanes is still reachable.
    /// `None` without the 3D overview's positions (the caller steps the list instead).
    fn overview_step(&self, aim: [f32; 2]) -> Option<usize> {
        let current = self.current_body()?;
        let pos_of = |id: &str| {
            self.overlay
                .bodies
                .iter()
                .find(|b| b.id == id)
                .map(|b| b.pos)
        };
        let origin = pos_of(&current.id)?;
        let lane = current
            .neighbors
            .iter()
            .filter_map(|n| Some((n.as_str(), pos_of(n)?)));
        let id = lane_step(origin, aim, lane).or_else(|| {
            let all = self
                .overlay
                .bodies
                .iter()
                .filter(|b| b.id != current.id)
                .map(|b| (b.id.as_str(), b.pos));
            lane_step(origin, aim, all)
        });
        // No body at all that way: stay.
        Some(
            id.and_then(|id| self.bodies.iter().position(|b| b.id == id))
                .unwrap_or(self.selected_body),
        )
    }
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
        GcScreen::Purchase => step_purchase(gc, input, extra),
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
    // PS2 `ifs_freeform_customsetup`: Left and Right change a row, Accept on
    // any row starts. `[ours]` Mod Sites and Start Campaign: see
    // view::custom_setup. replace: Start with a clickable Accept prompt.
    let has_limit = gc.custom.victory_type.has_limit();
    let mod_row = if has_limit { 4 } else { 3 };
    let rows = mod_row + 2;
    if gc.cursor >= rows {
        gc.cursor = rows - 1;
    }
    if input.back {
        gc.set_screen(GcScreen::ScenarioSelect);
        return (None, false, Some(MenuSound::Exit));
    }
    if input.up {
        gc.cursor = wrap_step(gc.cursor, rows, -1);
        return (None, false, Some(MenuSound::Select));
    }
    if input.down {
        gc.cursor = wrap_step(gc.cursor, rows, 1);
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
        if gc.cursor == 0 {
            let len = gc.custom.eras.len().max(1);
            gc.custom.era_index = wrap_step(gc.custom.era_index, len, delta);
        } else if gc.cursor == 1 {
            gc.custom.random_layout = !gc.custom.random_layout;
        } else if gc.cursor == 2 {
            gc.custom.victory_type = gc.custom.victory_type.step(delta);
        } else if has_limit && gc.cursor == 3 {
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
        } else if gc.cursor == mod_row {
            gc.custom.mod_sites = !gc.custom.mod_sites;
        }
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, false, None);
    }
    // No difficulty row: take Scenario Select's tier (the profile's).
    gc.custom.difficulty = gc.scenario_difficulty;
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

/// Move seat row `i` to the other side, if this machine may (LAN: its own seats).
fn toggle_seat(gc: &mut GcUiState, i: usize) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    let Some(seat) = gc.seats.get_mut(i).filter(|s| s.editable) else {
        return (None, false, None);
    };
    seat.side = 1 - (seat.side % 2);
    let cmd = GcUiCommand::SetSeatSide {
        seat: seat.seat,
        side: seat.side,
    };
    (Some(cmd), false, Some(MenuSound::Select))
}

fn step_sides(
    gc: &mut GcUiState,
    input: MenuInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.back {
        // A LAN guest's sides screen is the host's: it stays until the host starts.
        if gc.lan_guest {
            return (None, false, None);
        }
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
        return toggle_seat(gc, gc.cursor);
    }
    if !input.confirm {
        return (None, false, None);
    }
    if gc.cursor < gc.seats.len() {
        return toggle_seat(gc, gc.cursor);
    }
    if gc.lan_guest {
        return (None, false, None);
    }
    let pairs = gc.seats.iter().map(|s| (s.seat, s.side)).collect();
    (
        Some(GcUiCommand::ConfirmSides(pairs)),
        false,
        Some(MenuSound::Accept),
    )
}

/// Splitscreen sides: one seat's own press (section 4.9). Left, Right or A flips that seat's
/// own side; the host seat's Start (or its A on the Confirm row it holds) confirms, and its
/// Back returns to the setup. The other seats' Back and Start do nothing here.
pub fn step_sides_for_seat(
    gc: &mut GcUiState,
    seat: u8,
    host: bool,
    input: MenuInput,
    start: bool,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if host && input.back {
        gc.set_screen(GcScreen::CustomSetup);
        return (None, false, Some(MenuSound::Exit));
    }
    if host && start {
        let pairs = gc.seats.iter().map(|s| (s.seat, s.side)).collect();
        return (
            Some(GcUiCommand::ConfirmSides(pairs)),
            false,
            Some(MenuSound::Accept),
        );
    }
    if input.left || input.right || input.confirm {
        if let Some(row) = gc.seats.iter_mut().find(|s| s.seat == seat) {
            row.side = 1 - (row.side % 2);
            return (None, false, Some(MenuSound::Select));
        }
    }
    (None, false, None)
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
    // L1 / R1: the Bonus and Units tabs (`ifs_freeform_fleet` main.f9 pc
    // 102-131), each only when its screen can open.
    if (extra.prev_fleet || extra.next_fleet) && gc.can_act {
        gc.return_screen = GcScreen::GalaxyOverview;
        gc.purchase_tab = if extra.prev_fleet {
            GcPurchaseTab::Cards
        } else {
            GcPurchaseTab::Units
        };
        gc.cursor = 0;
        gc.set_screen(GcScreen::Purchase);
        return (
            Some(GcUiCommand::OpenPurchase),
            false,
            Some(MenuSound::Accept),
        );
    }
    // L2 / R2: Zoom 1 out to the whole galaxy and back; zooming in past
    // Zoom 1 opens the selected planet (main.f11, f12).
    if extra.zoom_out && !gc.galaxy_zoom_out {
        gc.galaxy_zoom_out = true;
        return (None, false, Some(MenuSound::Select));
    }
    if extra.zoom_in && gc.galaxy_zoom_out {
        gc.galaxy_zoom_out = false;
        return (None, false, Some(MenuSound::Select));
    }
    if extra.zoom_in {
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
    if extra.end_turn && gc.can_act {
        return (Some(GcUiCommand::SkipTurn), false, Some(MenuSound::Accept));
    }
    if let Some(i) = extra.select_body.filter(|&i| i < gc.bodies.len()) {
        if i == gc.selected_body {
            return (None, false, None);
        }
        gc.selected_body = i;
        let id = gc.bodies[i].id.clone();
        return (
            Some(GcUiCommand::SelectBody(id)),
            false,
            Some(MenuSound::Select),
        );
    }
    let n = gc.bodies.len();
    if n > 0 && (input.up || input.left || input.down || input.right) {
        // The lane neighbour nearest the direction (section 4.13); the list order without
        // the overview's screen positions.
        let aim = [
            f32::from(i8::from(input.right) - i8::from(input.left)),
            f32::from(i8::from(input.up) - i8::from(input.down)),
        ];
        let next = gc.overview_step(aim).unwrap_or_else(|| {
            let delta = if input.up || input.left { -1 } else { 1 };
            wrap_step(gc.selected_body, n, delta)
        });
        if next == gc.selected_body {
            return (None, false, None);
        }
        gc.selected_body = next;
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
    // Back, or L2 as on the PS2's planet screen (`ifs_freeform_focus` main.f5).
    if input.back || extra.zoom_out {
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
    extra: GcExtraInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.back {
        let to = gc.return_screen;
        gc.screen = to;
        return (None, false, Some(MenuSound::Exit));
    }
    if input.left || input.right || extra.prev_fleet || extra.next_fleet {
        let delta = if input.left || extra.prev_fleet { -1 } else { 1 };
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
    if !input.confirm || !gc.can_act {
        return (None, false, None);
    }
    match gc.purchase_tab {
        GcPurchaseTab::Units => {
            let Some(item) = gc.shop_units.get(gc.cursor) else {
                return (None, false, None);
            };
            if item.owned {
                return (None, false, None);
            }
            // Unaffordable: asked anyway, so the advisor can say the credits are short.
            if !item.affordable {
                let unit_id = item.id.clone();
                return (Some(GcUiCommand::BuyUnit { unit_id }), false, None);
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
            if !gc.has_free_card_slot() {
                return (None, false, None);
            }
            if !item.affordable {
                let card_id = item.id.clone();
                return (Some(GcUiCommand::BuyCard { card_id }), false, None);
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
            if !gc.can_build_fleet_here {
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
    if input.up || input.left {
        gc.cursor = wrap_step(gc.cursor, count, -1);
        return (None, false, Some(MenuSound::Select));
    }
    if input.down || input.right {
        gc.cursor = wrap_step(gc.cursor, count, 1);
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm || !gc.can_act {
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
    const ROWS: usize = GC_MENU_ROWS.len();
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
        1 => (
            Some(GcUiCommand::OpenOptions),
            false,
            Some(MenuSound::Accept),
        ),
        2 => {
            gc.saves_mode_save = true;
            gc.set_screen(GcScreen::Saves);
            (
                Some(GcUiCommand::OpenSaves { save_mode: true }),
                false,
                Some(MenuSound::Accept),
            )
        }
        3 => (
            Some(GcUiCommand::SaveGame { save_id: None }),
            false,
            Some(MenuSound::Accept),
        ),
        4 => {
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

/// Open `seat`'s view-only menu (none twice), on Resume.
pub fn open_view_menu(gc: &mut GcUiState, seat: u8, pane: u8, name: String) -> Option<MenuSound> {
    if gc.view_menus.iter().any(|m| m.seat == seat) {
        return None;
    }
    gc.view_menus.push(GcViewMenu {
        seat,
        pane,
        name,
        cursor: 0,
    });
    Some(MenuSound::Select)
}

/// One press on `seat`'s open view-only menu. B or Start closes it, Up / Down move among the
/// rows that can be chosen, A on Resume closes it and on Leave Game asks to leave (the
/// guest's Quit, `QuitToShell`).
pub fn step_view_menu(
    gc: &mut GcUiState,
    seat: u8,
    input: MenuInput,
    start: bool,
) -> (Option<GcUiCommand>, Option<MenuSound>) {
    let rows = gc_view_menu_rows(gc);
    let Some(i) = gc.view_menus.iter().position(|m| m.seat == seat) else {
        return (None, None);
    };
    if input.back || (start && !input.confirm) {
        gc.view_menus.remove(i);
        return (None, Some(MenuSound::Exit));
    }
    let live: Vec<usize> = (0..rows.len()).filter(|&r| rows[r].1).collect();
    let at = live.iter().position(|&r| r == gc.view_menus[i].cursor).unwrap_or(0);
    if input.up || input.down {
        let next = wrap_step(at, live.len(), if input.up { -1 } else { 1 });
        gc.view_menus[i].cursor = live[next];
        return (None, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, None);
    }
    pick_view_menu_row(gc, seat, live[at])
}

/// Choose `row` on `seat`'s view-only menu (pad A or a click); disabled rows do nothing.
pub fn pick_view_menu_row(
    gc: &mut GcUiState,
    seat: u8,
    row: usize,
) -> (Option<GcUiCommand>, Option<MenuSound>) {
    let rows = gc_view_menu_rows(gc);
    let Some(i) = gc.view_menus.iter().position(|m| m.seat == seat) else {
        return (None, None);
    };
    match rows.get(row) {
        Some((GC_MENU_LEAVE, true)) => {
            gc.view_menus.clear();
            (Some(GcUiCommand::QuitToShell), Some(MenuSound::Accept))
        }
        Some((_, true)) => {
            gc.view_menus.remove(i);
            (None, Some(MenuSound::Accept))
        }
        _ => (None, None),
    }
}

fn step_saves(
    gc: &mut GcUiState,
    input: MenuInput,
    extra: GcExtraInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    // Asking before a delete, the shared Yes / No popup (focus on No): Up and
    // Down move between its buttons, A answers the focused one, Square is Yes
    // and B is No.
    if gc.delete_confirm.is_some() {
        if input.up || input.down {
            gc.delete_focus_yes = !gc.delete_focus_yes;
            return (None, false, Some(MenuSound::Select));
        }
        let answer = if extra.delete {
            Some(true)
        } else if input.confirm {
            Some(gc.delete_focus_yes)
        } else if input.back {
            Some(false)
        } else {
            None
        };
        let Some(yes) = answer else {
            return (None, false, None);
        };
        let cmd = gc.answer_delete(yes);
        let cue = if yes {
            MenuSound::Accept
        } else {
            MenuSound::Exit
        };
        return (cmd, false, Some(cue));
    }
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
        gc.list_first = super::campaign_saves::list_first(gc.cursor, gc.list_first, count);
        return (None, false, Some(MenuSound::Select));
    }
    let save_idx = if gc.saves_mode_save {
        gc.cursor.checked_sub(1)
    } else {
        Some(gc.cursor)
    };
    if extra.delete {
        if let Some(id) = save_idx.and_then(|i| gc.saves.get(i)).map(|s| s.id.clone()) {
            gc.ask_delete(&id);
            return (None, false, Some(MenuSound::Select));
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
        let before = self.galactic.screen;
        let (cmd, leave, cue) = step_state(&mut self.galactic, input, start, extra);
        // A new screen replays the shell's flashy entrance.
        if self.galactic.screen != before {
            self.on_page = 0.0;
        }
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

impl ShellMenus {
    /// Open `seat`'s view-only GC menu ([`open_view_menu`]).
    pub fn open_galactic_view_menu(&mut self, seat: u8, pane: u8, name: String) {
        if let Some(sound) = open_view_menu(&mut self.galactic, seat, pane, name) {
            self.cues.play(sound);
        }
    }

    /// One press on `seat`'s view-only GC menu ([`step_view_menu`]).
    pub fn step_galactic_view_menu(
        &mut self,
        seat: u8,
        input: MenuInput,
        start: bool,
    ) -> Option<ShellCommand> {
        let (cmd, cue) = step_view_menu(&mut self.galactic, seat, input, start);
        if let Some(sound) = cue {
            self.cues.play(sound);
        }
        cmd.map(ShellCommand::Galactic)
    }

    /// A pointer on row `row` of `seat`'s view-only GC menu: hover moves its
    /// cursor there (a live row only), a click chooses it
    /// ([`pick_view_menu_row`]).
    pub fn point_galactic_view_menu(
        &mut self,
        seat: u8,
        row: usize,
        click: bool,
    ) -> Option<ShellCommand> {
        let live = gc_view_menu_rows(&self.galactic)
            .get(row)
            .is_some_and(|r| r.1);
        let menu = self
            .galactic
            .view_menus
            .iter_mut()
            .find(|m| m.seat == seat)?;
        if !live {
            return None;
        }
        menu.cursor = row;
        if !click {
            return None;
        }
        let (cmd, cue) = pick_view_menu_row(&mut self.galactic, seat, row);
        if let Some(sound) = cue {
            self.cues.play(sound);
        }
        cmd.map(ShellCommand::Galactic)
    }

    /// Splitscreen `GcScreen::Sides`: one seat's own press ([`step_sides_for_seat`]).
    pub fn step_galactic_sides_for_seat(
        &mut self,
        seat: u8,
        host: bool,
        input: MenuInput,
        start: bool,
    ) -> Option<ShellCommand> {
        if self.page != Page::GalacticConquest || self.galactic.screen != GcScreen::Sides {
            return None;
        }
        let (cmd, _, cue) = step_sides_for_seat(&mut self.galactic, seat, host, input, start);
        if let Some(sound) = cue {
            self.cues.play(sound);
        }
        cmd.map(ShellCommand::Galactic)
    }
}

mod chrome;
pub use chrome::GC_FIXED_SHEETS;
mod draw;
mod hit;
mod view;
pub use draw::GcAnimations;
pub use hit::{gc_scroll, gc_target_at, press_for, GcPointerPress, GcTarget};
pub use view::{body_globe_area, body_globe_area_for};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod view_tests;
