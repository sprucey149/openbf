//! The game crate's integration tests, linked as ONE test binary (card WEARY, SSD wear): every file directly under
//! `tests/` is its own binary that links the whole engine (~130 MB each), so the plain test files live here as
//! modules instead. A test's id moves from `<file> <name>` to `suite <file>::<name>`; the counts are unchanged.
//! Still their own binaries, beside this directory: the golden tests and `walkabout_stats` (gates.py and goldens.sh
//! find them by name), and `texture_tier` / `capture_display_ps2`, which set the process-wide texture tier
//! (`game::assets::set_texture_tier`) that `cargo test` would share across every test here.
//! A new test file goes in this directory with a `mod` line below.
#![allow(clippy::disallowed_methods)] // f32::max/min: a harness, not the LAN sim (LAN_MULTIPLAYER.md §7)

#[path = "../../examples/support/walker_battle.rs"]
#[allow(dead_code)]
mod walker_battle;

mod ads_prone;
mod all_maps_load;
mod ambience_ps2;
mod announcer_ps2;
mod atmosphere;
mod atte_rear_arc;
mod auto_turret_damage;
mod auto_turrets;
mod boundary_census;
mod award_weapons;
mod battle_replay;
mod bf1_heroes;
mod career_class_kills;
mod charged_sticky;
mod cheat_ammo;
mod class_change_maps;
mod class_dbs;
mod cloaking;
mod collision;
mod collision_immunity;
mod command_walker_map;
mod coruscant_stairs_bolts;
mod coruscant_turret_contact;
mod destroyable_posts;
mod donor_materials;
mod droideka_preview;
mod embed_oracle;
mod event_messages;
mod fambaa_bake;
mod flag_hud;
mod flyer_controls;
mod flyer_decks;
mod glb_material;
mod global_sound;
mod guided_rockets;
mod gun_smooth;
mod gunner_mouse_camera;
mod gunner_snipe;
mod hailfire_feedback;
mod hero_ai;
mod hero_assault;
mod hero_audio;
mod hero_combo;
mod hero_vs_turret;
mod heroes;
mod hoth_object_hud;
mod hud_layout;
mod hunt_play;
mod jawas;
mod jet_bots;
mod jet_round;
mod leak_fixes;
mod load_scene;
mod locate_ps2;
mod long_snipe;
mod music_ps2;
mod native_teams;
mod nav_walls;
mod normalization;
mod officer_abilities;
mod pack_dispenser;
mod pad_build_input;
mod pad_respawn;
mod pickup_seek;
mod resupply_feedback;
mod rocket_expiry;
mod rocket_visible;
mod rocket_weakspot;
mod roster;
mod route_patch;
mod sbd;
mod seat_camera;
mod self_turrets;
mod shell_layout;
mod skinned_glb;
mod skirt_climb;
mod sound_sublevels;
mod space_ctf_visuals;
mod spider_feedback;
mod squad_orders_ps2;
mod squad_voice;
mod squad_vehicle_maps;
mod station_destruction;
mod station_draw;
mod theed_stairs;
mod turret_damage;
mod turret_enter;
mod turret_fall;
mod turret_gunner;
mod turret_pose;
mod turret_rider_hitbox;
mod turret_track;
mod turret_views;
mod unit_calls;
mod unit_vo;
mod unit_voice;
mod unlocks_bf1;
mod vo_events;
mod vo_speakers;
mod vehicle_class;
mod vehicle_normalization;
mod vehicle_pads;
mod vehicle_rider;
mod walker_enter;
mod walker_gun_aim;
mod walker_shots;
mod water_anim;
mod water_floor;
mod water_fx;
mod water_look;
mod weapon_classdb;
mod weapon_gauge;
mod weather_ps2;

mod aim_hits;
mod bug_checks;
mod camera_clip;
mod camera_doors;
mod knock_camera;
mod placed_explosives;
mod remote_droids;
mod sniper_assist;
mod sniper_scope;
mod space_assault;
mod spawn_lineup_clear;
