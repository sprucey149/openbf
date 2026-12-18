//! The render crate's integration tests (the GPU referees), linked as ONE test binary (card WEARY, SSD wear): every
//! file directly under `tests/` is its own binary that links the renderer and wgpu, so the files live here as
//! modules instead, with their shared fixtures in `common`. A test's id moves from `<file> <name>` to
//! `suite <file>::<name>`. `scripts/gpu_tests.sh` runs them, one thread at a time; renderers also take turns in code (`gpu_turns`).
//! A new test file goes in this directory with a `mod` line below.

mod common;

mod alpha_blend;
mod anisotropy;
mod bc_upload;
mod bloom_physical;
mod cascades;
mod detail_map;
mod downlevel;
mod frame_filter;
mod fxaa;
mod gpu_smoke;
mod gpu_turns;
mod hdr;
mod light_path;
mod lod_switch;
mod msaa;
mod normal_matrix;
mod pack_look;
mod particle_blend;
mod pass_keys;
mod pc_bump;
mod pc_envmap;
mod pixel_lights;
mod shadow;
mod skinned;
mod sky_shell;
mod soft_particles;
mod specular;
mod ssao;
mod sun_flare;
mod underwater;
mod uv_scroll;
mod views;
mod water_enhanced;
mod water_pass;
mod world_scale;
