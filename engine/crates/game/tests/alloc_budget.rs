//! Steady-state per-tick allocation budget tests for headless battles.
//!
//! Lives as its own test binary beside tests/suite/ because it counts every
//! heap allocation of the process, which concurrent suite tests would perturb.
//!
//! A plain cargo test (and ci.sh) runs these: without --features alloc-count
//! this binary installs its own counting allocator, the same one as
//! game::alloc_count; with the feature it reads game::alloc_count::so_far.
//!
//! The bots' thinks are pinned to one thread. The think pool's per-pass work
//! scales with the thread count, which defaults to the machine's cores (and
//! OPENBF_SIM_THREADS), so unpinned counts differ between machines. The serial
//! pass gives the same count on every run.
//!
//! Real-map BF1 and BF2 tests read baked assets from OPENBF_ASSETS_BAKED,
//! OPENBF_DATA_ROOT/engine/assets_baked, or game::assets::baked_root(), and
//! skip cleanly when game data is not present (unless OPENBF_REQUIRE_ALLOC_DATA
//! is set). The synthetic BF1 and BF2 battle tests always run with no external
//! game files.

#[path = "../examples/support/walker_battle.rs"]
mod walker_battle;

// Counting allocator for builds without the alloc-count feature. Same counts
// as game::alloc_count (one per alloc, alloc_zeroed and realloc).
#[cfg(not(feature = "alloc-count"))]
mod local_count {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static COUNT: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);

    struct Counting;

    // SAFETY: every call forwards to System unchanged.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            COUNT.fetch_add(1, Relaxed);
            BYTES.fetch_add(l.size() as u64, Relaxed);
            unsafe { System.alloc(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            COUNT.fetch_add(1, Relaxed);
            BYTES.fetch_add(l.size() as u64, Relaxed);
            unsafe { System.alloc_zeroed(l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
            COUNT.fetch_add(1, Relaxed);
            BYTES.fetch_add(new as u64, Relaxed);
            unsafe { System.realloc(p, l, new) }
        }
    }

    #[global_allocator]
    static COUNTING: Counting = Counting;

    pub fn so_far() -> (u64, u64) {
        (COUNT.load(Relaxed), BYTES.load(Relaxed))
    }
}

/// Allocations and bytes asked for so far in this process.
fn so_far() -> (u64, u64) {
    #[cfg(feature = "alloc-count")]
    {
        game::alloc_count::so_far().expect("alloc-count feature enabled")
    }
    #[cfg(not(feature = "alloc-count"))]
    {
        local_count::so_far()
    }
}

mod budgeted {
    use super::{so_far, walker_battle};
    use core::cp::CpDef;
    use core::region::{Region, Shape};
    use core::sim::{buttons, PadState};
    use core::soldier::GroundRules;
    use game::walk::WalkSim;
    use glam::Vec3;
    use std::path::PathBuf;
    use std::sync::Mutex;

    // Serialize tests inside this binary so global allocator readings never
    // overlap even when cargo runs without --test-threads=1.
    static ALLOC_LOCK: Mutex<()> = Mutex::new(());

    const WARMUP_TICKS: u32 = 60;
    const MEASURED_TICKS: u32 = 180;

    #[derive(Debug, Clone, Copy)]
    struct AllocStats {
        total_allocs: u64,
        max_tick_allocs: u64,
        total_bytes: u64,
        max_tick_bytes: u64,
    }

    impl AllocStats {
        fn mean_allocs(&self) -> f64 {
            self.total_allocs as f64 / f64::from(MEASURED_TICKS)
        }

        fn mean_bytes(&self) -> f64 {
            self.total_bytes as f64 / f64::from(MEASURED_TICKS)
        }
    }

    #[derive(Debug, Clone, Copy)]
    struct AllocBudget {
        max_total_allocs: u64,
        max_total_bytes: u64,
    }

    /// Deterministic human pad exercising movement, turning, firing, jumping,
    /// and reloading without allocating.
    fn scripted_pad(k: u32) -> PadState {
        let mut b = 0;
        if k % 40 < 12 {
            b |= buttons::FIRE;
        }
        if k.is_multiple_of(90) {
            b |= buttons::JUMP;
        }
        if k % 120 == 60 {
            b |= buttons::RELOAD;
        }
        let turn = if (k / 60).is_multiple_of(2) {
            1800
        } else {
            -1800
        };
        PadState {
            ly: 18000,
            rx: if k.is_multiple_of(3) { turn } else { 0 },
            buttons: b,
            ..Default::default()
        }
    }

    fn measure_steady_state(walk: &mut WalkSim) -> AllocStats {
        // Serial thinks: the same count on every machine (module header).
        walk.sim.think_threads = 1;
        // Warm up caches, pools, and opening spawns before measuring.
        for k in 0..WARMUP_TICKS {
            let pad = [scripted_pad(k)];
            walk.step_tick(&pad);
        }

        let mut total_allocs = 0u64;
        let mut max_tick_allocs = 0u64;
        let mut total_bytes = 0u64;
        let mut max_tick_bytes = 0u64;

        for k in WARMUP_TICKS..(WARMUP_TICKS + MEASURED_TICKS) {
            let pad = [scripted_pad(k)];
            let before = so_far();
            walk.step_tick(&pad);
            let after = so_far();
            let da = after.0 - before.0;
            let db = after.1 - before.1;
            total_allocs += da;
            total_bytes += db;
            if da > max_tick_allocs {
                max_tick_allocs = da;
            }
            if db > max_tick_bytes {
                max_tick_bytes = db;
            }
        }

        AllocStats {
            total_allocs,
            max_tick_allocs,
            total_bytes,
            max_tick_bytes,
        }
    }

    fn assert_budget(label: &str, stats: AllocStats, budget: AllocBudget) {
        println!(
            "ALLOC_BUDGET {label}: total_allocs={}/{} mean_allocs={:.2}/tick max_tick_allocs={} total_bytes={}/{} mean_bytes={:.1}/tick max_tick_bytes={}",
            stats.total_allocs,
            budget.max_total_allocs,
            stats.mean_allocs(),
            stats.max_tick_allocs,
            stats.total_bytes,
            budget.max_total_bytes,
            stats.mean_bytes(),
            stats.max_tick_bytes,
        );
        assert!(
            stats.total_allocs <= budget.max_total_allocs,
            "{label}: steady-state allocations over {MEASURED_TICKS} ticks exceeded budget: {} > {} ({:.2}/tick vs {:.2}/tick budget)",
            stats.total_allocs,
            budget.max_total_allocs,
            stats.mean_allocs(),
            budget.max_total_allocs as f64 / f64::from(MEASURED_TICKS),
        );
        assert!(
            stats.total_bytes <= budget.max_total_bytes,
            "{label}: steady-state allocated bytes over {MEASURED_TICKS} ticks exceeded budget: {} > {} ({:.1} B/tick vs {:.1} B/tick budget)",
            stats.total_bytes,
            budget.max_total_bytes,
            stats.mean_bytes(),
            budget.max_total_bytes as f64 / f64::from(MEASURED_TICKS),
        );
    }

    fn synthetic_battle(rules: GroundRules) -> WalkSim {
        let mut walk = WalkSim::new(42, Vec3::new(-18.0, 0.0, 0.0), None);
        walk.sim.ground_rules = rules;
        let (capture_time, neutralize_time) = CpDef::class_times(true);
        let posts = [
            ("cp1", Vec3::new(-20.0, 0.0, 0.0), Some(0u8)),
            ("cp2", Vec3::new(20.0, 0.0, 0.0), Some(1u8)),
        ];
        for (name, pos, owner) in posts {
            let mut nodes = Vec::new();
            for i in 0..8 {
                let angle = (i as f32) * std::f32::consts::TAU / 8.0;
                let offset = Vec3::new(angle.cos() * 4.0, 0.0, angle.sin() * 4.0);
                nodes.push((pos + offset, 0.0));
            }
            let def = CpDef {
                name: name.to_string(),
                pos,
                capture: Region {
                    shape: Shape::Cylinder,
                    center: pos,
                    basis: glam::Mat3::IDENTITY,
                    size: Vec3::new(8.0, 5.0, 8.0),
                    w: 8.0,
                },
                control: None,
                value_bleed: 10,
                value_atk: [10, 10],
                value_def: [10, 10],
                spawn_nodes: nodes,
                capture_time,
                neutralize_time,
            };
            walk.sim.add_cp_unresolved(def, owner);
        }
        walk.sim.resolve_posts();
        walk.sim.build_positions();
        walk.opening_wave([8, 8], false);
        walk
    }

    fn baked_root_if_present() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("OPENBF_ASSETS_BAKED") {
            let pb = PathBuf::from(p);
            if pb.is_dir() {
                return Some(pb);
            }
        }
        if let Some(p) = std::env::var_os("OPENBF_DATA_ROOT") {
            let pb = PathBuf::from(p).join("engine/assets_baked");
            if pb.is_dir() {
                return Some(pb);
            }
        }
        let default = game::assets::baked_root();
        default.is_dir().then_some(default)
    }

    fn require_baked_map(map: &str, mission: &str) -> Option<PathBuf> {
        let root = baked_root_if_present();
        let ready = root.as_ref().is_some_and(|r| {
            r.join(map).join("manifest.ron").is_file()
                && r.join("classes").is_dir()
                && r.parent()
                    .is_some_and(|p| p.join(format!("missions/{mission}.ron")).is_file())
        });
        if !ready {
            assert!(
                std::env::var_os("OPENBF_REQUIRE_ALLOC_DATA").is_none(),
                "missing baked map {map} or mission {mission}"
            );
            return None;
        }
        root
    }

    // Measured on origin/main (a13cb8610) with serial thinks, 60 warmup +
    // 180 measured ticks, 16 AI + 1 scripted human on 2 command posts (BF1 ground rules):
    //   total_allocs 4961 (27.56/tick, max tick 47), total_bytes 11_483_084
    //   (63.8 KiB/tick). The same on 24 runs, both counters, any OPENBF_SIM_THREADS.
    // Budget: +49 allocs (+1 alloc/tick is +180) and about +2% bytes.
    #[test]
    fn synthetic_bf1_battle_stays_within_alloc_budget() {
        let _guard = ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut walk = synthetic_battle(GroundRules::Bf1);
        let stats = measure_steady_state(&mut walk);
        assert_budget(
            "synthetic_bf1",
            stats,
            AllocBudget {
                max_total_allocs: 5_010,
                max_total_bytes: 11_720_000,
            },
        );
    }

    // Measured on origin/main (a13cb8610) with serial thinks, 60 warmup +
    // 180 measured ticks, 16 AI + 1 scripted human on 2 command posts (BF2 ground rules):
    //   total_allocs 4680 (26.00/tick, max tick 42), total_bytes 10_456_172
    //   (58.1 KiB/tick). The same on 24 runs, both counters, any OPENBF_SIM_THREADS.
    // Budget: +50 allocs (+1 alloc/tick is +180) and about +2% bytes.
    #[test]
    fn synthetic_bf2_battle_stays_within_alloc_budget() {
        let _guard = ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut walk = synthetic_battle(GroundRules::Bf2);
        let stats = measure_steady_state(&mut walk);
        assert_budget(
            "synthetic_bf2",
            stats,
            AllocBudget {
                max_total_allocs: 4_730,
                max_total_bytes: 10_670_000,
            },
        );
    }

    // Measured on origin/main (a13cb8610) with serial thinks, 60 warmup +
    // 180 measured ticks, bf1_kam1 (bf1_kam1_con), 24 AI + 1 scripted human:
    //   total_allocs 4656 (25.87/tick, max tick 64), total_bytes 16_506_626
    //   (91.7 KiB/tick). The same on 24 runs, both counters, any OPENBF_SIM_THREADS.
    // Budget: +49 allocs (+1 alloc/tick is +180) and about +2% bytes.
    #[test]
    fn baked_bf1_kam1_battle_stays_within_alloc_budget() {
        let _guard = ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(root) = require_baked_map("bf1_kam1", "bf1_kam1_con") else {
            return;
        };
        let (mut walk, _scene) =
            walker_battle::battle_on(&root, "bf1_kam1", "bf1_kam1_con").expect("load bf1_kam1");
        walk.opening_wave([12, 12], false);
        let stats = measure_steady_state(&mut walk);
        assert_budget(
            "bf1_kam1",
            stats,
            AllocBudget {
                max_total_allocs: 4_705,
                max_total_bytes: 16_840_000,
            },
        );
    }

    // Measured on origin/main (a13cb8610) with serial thinks, 60 warmup +
    // 180 measured ticks, bf2_nab2 (bf2_nab2_con), 24 AI + 1 scripted human:
    //   total_allocs 7244 (40.24/tick, max tick 409), total_bytes 18_432_248
    //   (102.4 KiB/tick). The same on 24 runs, both counters, any OPENBF_SIM_THREADS.
    // Budget: +56 allocs (+1 alloc/tick is +180) and about +2% bytes.
    #[test]
    fn baked_bf2_nab2_battle_stays_within_alloc_budget() {
        let _guard = ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(root) = require_baked_map("bf2_nab2", "bf2_nab2_con") else {
            return;
        };
        let (mut walk, _scene) =
            walker_battle::battle_on(&root, "bf2_nab2", "bf2_nab2_con").expect("load bf2_nab2");
        walk.opening_wave([12, 12], false);
        let stats = measure_steady_state(&mut walk);
        assert_budget(
            "bf2_nab2",
            stats,
            AllocBudget {
                max_total_allocs: 7_300,
                max_total_bytes: 18_800_000,
            },
        );
    }
}

// The counter in use sees a heap allocation (guards the instrument itself).
#[test]
fn counter_sees_a_box() {
    let before = so_far();
    let b = std::hint::black_box(Box::new([0u8; 64]));
    let after = so_far();
    drop(b);
    assert!(after.0 > before.0 && after.1 >= before.1 + 64);
}
