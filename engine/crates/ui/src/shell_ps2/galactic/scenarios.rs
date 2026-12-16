//! Scenario Select's rows: each scenario's title from the game's text table,
//! as the original's `ifs_sp_campaign` buttons show them (main pc 23-44: the
//! four stock rows are the keys ifs.meta.Configs.1 to 4). A copy or a mod
//! with no such text shows the side and era instead.

use super::{GcScenarioOption, GcUiState};

/// The four stock scenarios in `ifs_sp_campaign` order: id, title key, side, era.
const STOCK: [(&str, &str, &str, &str); 4] = [
    (
        "gcw_all",
        "ifs.meta.Configs.1",
        "Rebels",
        "Galactic Civil War",
    ),
    ("cw_cis", "ifs.meta.Configs.2", "CIS", "Clone Wars"),
    ("cw_rep", "ifs.meta.Configs.3", "Republic", "Clone Wars"),
    (
        "gcw_imp",
        "ifs.meta.Configs.4",
        "Empire",
        "Galactic Civil War",
    ),
];

/// Each stock scenario's one-line description, openbf text (the original's
/// Scenario Select shows none).
const STOCK_DESCRIPTIONS: [&str; 4] = [
    "Rally the Rebel Alliance to free the galaxy from Imperial rule.",
    "Command the Separatist droid armies to overthrow the Republic.",
    "Lead the Grand Army of the Republic against the Separatist Alliance.",
    "Crush the Rebellion and secure Imperial order across the galaxy.",
];

/// The label when a scenario has no title text: side, then era.
pub(super) fn fallback_label(human_side: &str, era: &str) -> String {
    format!("{human_side} - {era}")
}

/// A scenario's row label: its title text when the table has one that is not
/// blank, else [`fallback_label`].
pub fn scenario_label(title: Option<&str>, human_side: &str, era: &str) -> String {
    match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => t.to_owned(),
        None => fallback_label(human_side, era),
    }
}

/// The stock scenarios, titled by `text(key, fallback)`.
pub(super) fn stock_scenarios_with(text: &dyn Fn(&str, &str) -> String) -> Vec<GcScenarioOption> {
    STOCK
        .iter()
        .zip(STOCK_DESCRIPTIONS)
        .map(|(&(id, key, side, era), description)| {
            let fallback = fallback_label(side, era);
            GcScenarioOption {
                id: id.into(),
                label: scenario_label(Some(&text(key, &fallback)), side, era),
                era: era.into(),
                human_side: side.into(),
                description: description.into(),
            }
        })
        .collect()
}

/// The stock scenarios with no text table: side and era labels.
pub fn stock_scenarios() -> Vec<GcScenarioOption> {
    stock_scenarios_with(&|_, fallback| fallback.to_owned())
}

impl GcUiState {
    /// The default state with the stock scenarios titled by `text(key, fallback)`,
    /// and the turn summary texts and the Help pages looked up the same way.
    pub fn with_texts(text: &dyn Fn(&str, &str) -> String) -> Self {
        Self {
            scenarios: stock_scenarios_with(text),
            help_pages: super::GcHelpPages::load(text),
            summary_texts: super::summary::GcSummaryTexts::new(text),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_labels_come_from_the_title_keys() {
        let text = |key: &str, fallback: &str| match key {
            "ifs.meta.Configs.1" => "Title One ".to_owned(),
            "ifs.meta.Configs.3" => "Title Three".to_owned(),
            _ => fallback.to_owned(),
        };
        let labels: Vec<String> = stock_scenarios_with(&text)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(
            labels,
            [
                "Title One",
                "CIS - Clone Wars",
                "Title Three",
                "Empire - Galactic Civil War"
            ]
        );
    }

    #[test]
    fn no_table_falls_back_to_side_and_era() {
        let ids: Vec<(String, String)> = stock_scenarios()
            .into_iter()
            .map(|s| (s.id, s.label))
            .collect();
        assert_eq!(
            ids,
            [
                ("gcw_all".into(), "Rebels - Galactic Civil War".into()),
                ("cw_cis".into(), "CIS - Clone Wars".into()),
                ("cw_rep".into(), "Republic - Clone Wars".into()),
                ("gcw_imp".into(), "Empire - Galactic Civil War".into()),
            ]
        );
    }

    #[test]
    fn a_blank_title_falls_back() {
        assert_eq!(
            scenario_label(Some("  "), "Sith", "Old Republic"),
            "Sith - Old Republic"
        );
        assert_eq!(
            scenario_label(None, "CIS", "Clone Wars"),
            "CIS - Clone Wars"
        );
        assert_eq!(
            scenario_label(Some("A Story"), "CIS", "Clone Wars"),
            "A Story"
        );
    }
}
