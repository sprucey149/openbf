//! The galaxy's body and site snapshots, the planet description lookup and
//! the planet screen's info window (`ifs_freeform_focus` main.f0).

use super::chrome::{gc_team_rgb, GcInfoBox};
use super::view::waiting_line;
use super::GcUiState;
use crate::typography::{tint, Tint};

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
    pub has_own_fleet: bool,
    pub has_enemy_fleet: bool,
    pub can_move_here: bool,
    pub can_build_fleet: bool,
    pub neighbors: Vec<String>,
    pub sites: Vec<GcSiteSummary>,
    /// The planet screen's description (`ifs.freeform.planetdesc.<id>`), or
    /// empty when no table has one (see [`planet_description`]).
    pub description: String,
}

/// The text key of a body's description on the planet screen.
pub fn planet_desc_key(body_id: &str) -> String {
    format!("ifs.freeform.planetdesc.{body_id}")
}

/// A body's description through `text` (the game's tables, mods first), or
/// empty when none has the key. BF1's table has no planet descriptions
/// (checked against the original game), so Bespin and Rhen Var show none;
/// a mod body shows its own table's text under the same key, else none.
pub fn planet_description(body_id: &str, text: &dyn Fn(&str) -> Option<String>) -> String {
    text(&planet_desc_key(body_id))
        .map(|t| t.trim().to_owned())
        .unwrap_or_default()
}

/// A junction: a body with no team entry and no sites, which the planet
/// screen shows with no info window.
fn is_junction(body: &GcBodySummary) -> bool {
    body.kind == "Star" || body.sites.is_empty()
}

/// The planet screen's info window: the caption is the planet's name in its
/// team colour at alpha 0.6, no subcaption, and the info text is its
/// description; a junction gets no window (`ifs_freeform_focus` main.f0).
/// The selected site's owner stays in the site list rows, not here.
///
/// `[ours]` A waiting or status note follows the description (LAN turns and
/// refused actions). trace: focus main.f0 shows the description alone.
pub(crate) fn focus_info_box(gc: &GcUiState) -> Option<GcInfoBox> {
    let body = gc.current_body().filter(|b| !is_junction(b))?;
    let mut lines: Vec<(String, Tint)> = Vec::new();
    if !body.description.is_empty() {
        lines.push((body.description.clone(), tint::UNSELECTED));
    }
    if let Some(line) = waiting_line(gc) {
        lines.push((line, tint::OBJECTIVE));
    } else if let Some(note) = &gc.status_message {
        lines.push((note.clone(), tint::WARNING));
    }
    Some(GcInfoBox {
        caption: body.name.clone(),
        caption_tint: (gc_team_rgb(body.owner_side), 0.6),
        subcaption: String::new(),
        subcaption_tint: tint::UNSELECTED,
        lines,
    })
}
