//! Scenario Select's list: the galaxy's scenarios in the original's order,
//! each titled by its name key from the game's text table (the bake gives
//! the stock four ifs.meta.Configs.1 to 4, in `ifs_sp_campaign`'s Configs
//! order), or by side and era when a copy or mod has no such text.

use std::collections::BTreeMap;
use std::path::Path;

use manifest::galactic::GalaxyDef;
use ui::shell_ps2::galactic::{scenario_label, stock_scenarios, GcScenarioOption};

use super::{era_display_name, side_display_name};

/// Scenario ids in `ifs_sp_campaign` Configs order (main pc 23-48): Rebels
/// GCW, CIS CW, Republic CW, Empire GCW, by baked and by stock id.
const PS2_SCENARIO_ORDER: &[&str] = &[
    "all", "gcw_all", "cis", "cw_cis", "rep", "cw_rep", "imp", "gcw_imp",
];

/// Each scenario's title text by id, looked up once when the galaxy loads.
pub(super) fn titles(
    def: &GalaxyDef,
    text: &dyn Fn(&str) -> Option<String>,
) -> BTreeMap<String, String> {
    def.scenarios
        .iter()
        .filter_map(|(id, s)| Some((id.clone(), text(&s.name_key)?)))
        .collect()
}

/// [`titles`] from the BF2 text table baked under `assets_dir` (with any
/// mounted mod's tables over it).
pub(super) fn titles_from_assets(def: &GalaxyDef, assets_dir: &Path) -> BTreeMap<String, String> {
    let texts = game::event_feed::Texts::load(assets_dir, "bf2");
    titles(def, &|key| texts.bf2_text(key).map(str::to_owned))
}

/// The scenario rows: the stock order first, then any extra (mod) scenarios
/// in key order. `era_names` holds a mod era's own name.
pub(super) fn scenario_options(
    def: &GalaxyDef,
    titles: &BTreeMap<String, String>,
    era_names: &BTreeMap<String, String>,
) -> Vec<GcScenarioOption> {
    let stock = stock_scenarios();
    let mut out: Vec<GcScenarioOption> = Vec::new();
    let ids = PS2_SCENARIO_ORDER
        .iter()
        .copied()
        .chain(def.scenarios.keys().map(String::as_str));
    for id in ids {
        let Some(scen) = def.scenarios.get(id) else {
            continue;
        };
        if out.iter().any(|s| s.id == id) {
            continue;
        }
        let title = titles.get(id).map(String::as_str);
        if let Some(s) = stock.iter().find(|s| s.id == id) {
            let label = scenario_label(title, &s.human_side, &s.era);
            out.push(GcScenarioOption { label, ..s.clone() });
            continue;
        }
        let era = era_names
            .get(&scen.era)
            .cloned()
            .unwrap_or_else(|| era_display_name(&scen.era));
        let side = side_display_name(&scen.human_side);
        out.push(GcScenarioOption {
            id: id.to_owned(),
            label: scenario_label(title, &side, &era),
            description: format!("Command {side} in {era}."),
            era,
            human_side: side,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_galaxy_def;
    use super::*;
    use manifest::galactic::Scenario;

    fn def_with(keys: &[(&str, &str, &str, &str)]) -> GalaxyDef {
        let mut def = test_galaxy_def();
        def.scenarios.clear();
        for &(id, era, side, key) in keys {
            def.scenarios.insert(
                id.into(),
                Scenario {
                    era: era.into(),
                    name_key: key.into(),
                    human_side: side.into(),
                    holds: Vec::new(),
                },
            );
        }
        def
    }

    #[test]
    fn labels_come_from_the_name_keys_with_a_side_era_fallback() {
        let def = def_with(&[
            ("all", "gcw", "all", "ifs.meta.Configs.1"),
            ("cis", "cw", "cis", "ifs.meta.Configs.2"),
            ("imp", "gcw", "imp", "ifs.meta.Configs.4"),
            ("rep", "cw", "rep", "ifs.meta.Configs.3"),
            ("mod.x.k", "k", "sit", "mod.x.title"),
        ]);
        // A table with titles for two stock keys and the mod's key only.
        let text = |key: &str| match key {
            "ifs.meta.Configs.1" => Some("Story One".to_owned()),
            "ifs.meta.Configs.4" => Some("Story Four\n".to_owned()),
            "mod.x.title" => Some("Mod Story".to_owned()),
            _ => None,
        };
        let t = titles(&def, &text);
        let labels: Vec<String> = scenario_options(&def, &t, &BTreeMap::new())
            .into_iter()
            .map(|s| format!("{}={}", s.id, s.label))
            .collect();
        assert_eq!(
            labels,
            [
                "all=Story One",
                "cis=CIS - Clone Wars",
                "rep=Republic - Clone Wars",
                "imp=Story Four",
                "mod.x.k=Mod Story",
            ]
        );
    }

    #[test]
    fn no_table_keeps_side_era_labels_and_mod_era_names() {
        let def = def_with(&[("cw_rep", "cw", "rep", "k3"), ("m", "kot", "sit", "km")]);
        let eras = BTreeMap::from([("kot".to_owned(), "Old Republic".to_owned())]);
        let rows = scenario_options(&def, &titles(&def, &|_| None), &eras);
        let labels: Vec<&str> = rows.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["Republic - Clone Wars", "SIT - Old Republic"]);
        assert_eq!(rows[1].description, "Command SIT in Old Republic.");
    }
}
