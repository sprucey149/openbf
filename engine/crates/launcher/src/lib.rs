//! Standalone native launcher and setup utility for OpenBF.
//!
//! Kept completely separate from `game` and `core`: players can still run
//! `openbf` directly without ever opening the launcher, and the game runtime
//! never links build or disc-reading code. Configuration is stored beside the
//! binaries in `openbf_data/launcher.ron`, matching the game's portable data
//! directory convention.

pub mod app_icons;
pub mod build_stamp;
pub mod cache;
pub mod config;
pub mod detect;
pub mod headless;
pub mod icon_art;
pub mod logo_raster;
pub mod mod_archive;
pub mod mods_worker;
pub mod paths;
pub mod pipeline;
pub mod runner;
pub mod sources;
#[cfg(feature = "gui")]
pub mod ui;
#[cfg(feature = "gui")]
pub mod ui_mods;
pub mod updater;
pub mod visual_packs;
