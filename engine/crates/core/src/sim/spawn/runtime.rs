//! Spawn placement, roster admission, respawning and spawn-screen input.
//!
//! Split into runtime/posts.rs (ground settling, node discovery and post
//! selection), runtime/units.rs (admission, AI class selection, opening entry
//! and respawning), runtime/screen.rs (spawn-screen input, class carousel and
//! spawn costs), runtime/floor.rs and runtime/spread.rs.

mod floor;
mod posts;
mod screen;
pub mod spread;
mod units;

use crate::vehicle::VehicleHandle;
use glam::Vec3;

type RespawnNode = ((Vec3, f32), Option<VehicleHandle>);
