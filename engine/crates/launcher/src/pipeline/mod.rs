//! Native Stage 2 setup pipeline.
//!
//! Orchestrates the entire 6-step game build directly in Rust:
//! 1. Verify inputs & tools (`bake`, base `game`/`openbf` binary, `ffmpeg`)
//! 2. Extract PS2 / Xbox ISOs via `bake extract-iso` / `bake extract-xiso`
//! 3. Extract compiled Lua directly in Rust via `extract_lua`
//! 4. Generate `missions/*.ron` with the missiongen crate, in process
//! 5. Bake the asset groups that changed directly via `bake` (zero Git Bash) using
//!    `openbf-launcher --audio-restore-worker` for native Rust audio restoration
//! 6. Pack into always-split `openbf.exe` (~20 MB) + `openbf.pak` via `--write-pack --split-at 0`
//!
//! All intermediate extraction, Lua, mission, and bake staging lives in
//! `openbf_data/.setup_tmp` and is removed automatically when setup finishes,
//! fails, or is cancelled so the game folder stays minimal and clean.

pub mod audio_restore;
pub mod bake_checks;
pub mod bake_reuse;
pub mod bake_units;
pub mod extract_lua;
pub mod missions;
pub mod rebake;
pub mod scan;
pub mod source_id;

use crate::config::LauncherConfig;
use crate::paths::{LauncherPaths, EXE_SUFFIX};
use anyhow::{anyhow, bail, Context, Result};
use missions::MaterializedMissions;
use rebake::{BakeTrees, DonorTrees};
use scan::{ci_path, BuildPlan, GameId, GameSource};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Number of steps [`run_setup`] reports through [`ProgressSink::on_step`].
pub const STEP_COUNT: u8 = 6;

/// An argument list for a child process, each item anything that is
/// `AsRef<OsStr>` (`&str`, `String`, `Path`, `PathBuf`), kept lossless.
macro_rules! args {
    ($($arg:expr),* $(,)?) => {
        [$(::std::ffi::OsString::from(::std::convert::AsRef::<::std::ffi::OsStr>::as_ref(&$arg))),*]
    };
}

/// Environment overrides for a child: `Some` sets the variable, `None` removes it.
pub type EnvOverrides<'a> = [(&'a str, Option<&'a str>)];

/// Callback hooks used by `BuildHandle` (GUI) or headless tests to receive
/// step transitions and streamed output lines.
pub trait ProgressSink: Send + Sync {
    fn on_step(&self, index: u8, total: u8, label: &str);
    fn on_line(&self, line: &str);
}

/// Report step `index` of [`STEP_COUNT`] and echo it as a console header.
fn announce_step(sink: &dyn ProgressSink, index: u8, total: u8, label: &str) {
    sink.on_step(index, total, label);
    sink.on_line(&format!("== [{index}/{total}] {label} =="));
}

/// Keep a console child from flashing a window over the GUI launcher on Windows.
pub(crate) fn hide_console(cmd: &mut Command) -> &mut Command {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// True when `program args` runs and exits successfully, with all output discarded.
fn tool_responds(program: impl AsRef<OsStr>, args: &[&str]) -> bool {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut cmd).status().is_ok_and(|s| s.success())
}

fn find_ffmpeg(paths: &LauncherPaths) -> Result<PathBuf> {
    if let Some(bundled) = paths.ffmpeg_bin() {
        if tool_responds(&bundled, &["-version"]) {
            return Ok(bundled);
        }
        bail!(
            "configured/bundled ffmpeg at {} did not respond to -version",
            bundled.display()
        );
    }
    if let Some(extracted) = paths.ensure_embedded_ffmpeg()? {
        if tool_responds(&extracted, &["-version"]) {
            return Ok(extracted);
        }
        bail!(
            "embedded ffmpeg extracted to {} did not respond to -version",
            extracted.display()
        );
    }
    if tool_responds("ffmpeg", &["-version"]) {
        Ok(PathBuf::from("ffmpeg"))
    } else {
        bail!(
            "ffmpeg not found (place ffmpeg{EXE_SUFFIX} in openbf_data/tools/ or beside the launcher, set OPENBF_FFMPEG, or install it on PATH)"
        )
    }
}

/// Shared registry of all running child processes (sequential or parallel) so
/// cancellation or window close terminates every worker immediately with zero orphans.
pub type ActiveChildren = Arc<Mutex<Vec<(u64, Child)>>>;

/// Kill a child and its entire process tree (process group on Unix, `taskkill /T` on Windows)
/// so grandchildren such as `ffmpeg` or `--audio-restore-worker` are never orphaned (S9).
pub fn kill_child_tree(child: &mut Child) {
    let pid = child.id();
    kill_process_tree_pid(pid);
    let _ = child.kill();
}

fn kill_process_tree_pid(pid: u32) {
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        const SIGKILL: i32 = 9;
        if let Ok(pgid) = i32::try_from(pid) {
            if pgid > 0 {
                // SAFETY: sending SIGKILL to our child's own process group (-pgid)
                // created via `CommandExt::process_group(0)`.
                unsafe {
                    kill(-pgid, SIGKILL);
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        let mut tk = Command::new("taskkill");
        tk.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_console(&mut tk);
        let _ = tk.status();
    }
}

/// Kill every currently registered setup child process and its descendants.
/// Never holds the children mutex while running external tree-kill helpers (N7).
pub fn kill_all_children(children: &ActiveChildren) {
    let pids: Vec<u32> = match children.lock() {
        Ok(mut guard) => {
            let mut out = Vec::with_capacity(guard.len());
            for (_, child) in guard.iter_mut() {
                out.push(child.id());
                #[cfg(unix)]
                {
                    kill_process_tree_pid(child.id());
                    let _ = child.kill();
                }
            }
            out
        }
        Err(_) => return,
    };
    #[cfg(target_os = "windows")]
    {
        for pid in pids {
            kill_process_tree_pid(pid);
        }
        if let Ok(mut guard) = children.lock() {
            for (_, child) in guard.iter_mut() {
                let _ = child.kill();
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pids;
    }
}

/// Shared execution context passed through every stage of the pipeline.
pub struct ExecCtx {
    pub bake_bin: PathBuf,
    pub launcher_exe: PathBuf,
    pub ffmpeg_bin: PathBuf,
    pub cancel: Arc<AtomicBool>,
    pub active_children: ActiveChildren,
    next_child_id: std::sync::atomic::AtomicU64,
    pub sink: Arc<dyn ProgressSink>,
    step_total: u8,
    /// Restore the audio (the default); false keeps the retail encode.
    pub restore_audio: bool,
    /// A local PS2 BF2 CORE.LVL for the menu glyphs, when one is given.
    pub menu_font_core: Option<PathBuf>,
}

impl ExecCtx {
    /// A context for a job that runs only the game program (no bake tools).
    pub(crate) fn for_job(
        cancel: Arc<AtomicBool>,
        active_children: ActiveChildren,
        sink: Arc<dyn ProgressSink>,
        step_total: u8,
    ) -> Self {
        Self {
            bake_bin: PathBuf::new(),
            launcher_exe: PathBuf::new(),
            ffmpeg_bin: PathBuf::new(),
            cancel,
            active_children,
            next_child_id: std::sync::atomic::AtomicU64::new(1),
            sink,
            step_total,
            restore_audio: true,
            menu_font_core: None,
        }
    }

    pub fn check_cancelled(&self) -> Result<()> {
        if self.cancel.load(Ordering::SeqCst) {
            bail!("setup cancelled");
        }
        Ok(())
    }

    pub fn step(&self, index: u8, label: &str) {
        announce_step(self.sink.as_ref(), index, self.step_total, label);
    }

    pub fn log(&self, line: &str) {
        self.sink.on_line(line);
    }

    /// Run `bake <args>`, pointing its audio restoration at this launcher
    /// and forwarding the resolved `ffmpeg` binary.
    pub fn run_bake(&self, args: &[impl AsRef<OsStr>], env: &EnvOverrides<'_>) -> Result<()> {
        self.run_bake_with_abort(args, env, None)
    }

    fn run_bake_with_abort(
        &self,
        args: &[impl AsRef<OsStr>],
        env: &EnvOverrides<'_>,
        abort_batch: Option<&AtomicBool>,
    ) -> Result<()> {
        let mut cmd = Command::new(&self.bake_bin);
        cmd.args(args).env("OPENBF_FFMPEG", &self.ffmpeg_bin);
        if self.restore_audio {
            cmd.env("OPENBF_AUDIO_RESTORE_BIN", &self.launcher_exe);
        } else {
            cmd.env_remove("OPENBF_AUDIO_RESTORE_BIN");
        }
        apply_env(&mut cmd, env);
        let sub = args
            .first()
            .map(|a| a.as_ref().to_string_lossy())
            .unwrap_or_default();
        let target = args
            .get(2)
            .and_then(|a| Path::new(a.as_ref()).file_name())
            .map(|n| n.to_string_lossy());
        let desc = match target {
            Some(t) if !t.is_empty() => format!("bake {sub} ({t})"),
            _ => format!("bake {sub}"),
        };
        self.run_command_with_abort(cmd, &desc, abort_batch)
    }

    /// Run a batch of independent `bake` job sequences concurrently (capped by
    /// `OPENBF_BAKE_JOBS` or `1..=4` workers). Every spawned child registers in
    /// `self.active_children` so cancel, window close, or a sibling failure kills
    /// all workers immediately with zero orphans.
    pub fn run_parallel_bakes(&self, job_batches: &[Vec<Vec<String>>]) -> Result<()> {
        if job_batches.is_empty() {
            return Ok(());
        }
        let env_jobs = std::env::var("OPENBF_BAKE_JOBS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n >= 1);
        let default_jobs = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4);
        let workers = env_jobs
            .unwrap_or(default_jobs)
            .clamp(1, 8)
            .min(job_batches.len());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let first_err: Mutex<Option<anyhow::Error>> = Mutex::new(None);
        let abort_batch = AtomicBool::new(false);

        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    if self.cancel.load(Ordering::SeqCst) || abort_batch.load(Ordering::SeqCst) {
                        break;
                    }
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(steps) = job_batches.get(idx) else {
                        break;
                    };
                    for args in steps {
                        if self.cancel.load(Ordering::SeqCst) || abort_batch.load(Ordering::SeqCst)
                        {
                            return;
                        }
                        if let Err(err) = self.run_bake_with_abort(args, &[], Some(&abort_batch)) {
                            let mut slot = first_err.lock().unwrap();
                            if slot.is_none() {
                                *slot = Some(err);
                            }
                            abort_batch.store(true, Ordering::SeqCst);
                            kill_all_children(&self.active_children);
                            return;
                        }
                    }
                });
            }
        });

        self.check_cancelled()?;
        if let Some(err) = first_err.into_inner().unwrap() {
            return Err(err);
        }
        Ok(())
    }

    /// Run `cmd` to completion, streaming its output to the sink and killing
    /// its entire process tree when setup is cancelled or a parallel batch aborts.
    pub fn run_command(&self, cmd: Command, label: &str) -> Result<()> {
        self.run_command_with_abort(cmd, label, None)
    }

    fn run_command_with_abort(
        &self,
        mut cmd: Command,
        label: &str,
        abort_batch: Option<&AtomicBool>,
    ) -> Result<()> {
        self.check_cancelled()?;
        if abort_batch.is_some_and(|a| a.load(Ordering::SeqCst)) {
            bail!("{label} aborted");
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console(&mut cmd);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to start {label}"))?;
        let streams = [
            child.stdout.take().map(|out| self.stream(out)),
            child.stderr.take().map(|err| self.stream(err)),
        ];
        let id = self.next_child_id.fetch_add(1, Ordering::Relaxed);
        self.active_children.lock().unwrap().push((id, child));

        let status = loop {
            let mut guard = self.active_children.lock().unwrap();
            let Some(pos) = guard.iter().position(|(cid, _)| *cid == id) else {
                break None;
            };
            if self.cancel.load(Ordering::SeqCst)
                || abort_batch.is_some_and(|a| a.load(Ordering::SeqCst))
            {
                kill_child_tree(&mut guard[pos].1);
            }
            match guard[pos].1.try_wait() {
                Ok(None) => {
                    drop(guard);
                    std::thread::sleep(Duration::from_millis(60));
                }
                done => {
                    guard.swap_remove(pos);
                    break done.transpose();
                }
            }
        };

        for thread in streams.into_iter().flatten() {
            let _ = thread.join();
        }

        self.check_cancelled()?;
        if abort_batch.is_some_and(|a| a.load(Ordering::SeqCst)) {
            bail!("{label} aborted");
        }
        match status {
            Some(Ok(st)) if st.success() => Ok(()),
            Some(Ok(st)) => bail!("{label} failed ({st})"),
            Some(Err(e)) => Err(e).with_context(|| format!("waiting for {label}")),
            None => bail!("{label} cancelled"),
        }
    }

    fn stream(&self, reader: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<()> {
        let sink = Arc::clone(&self.sink);
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let line = line.trim();
                if !line.is_empty() {
                    sink.on_line(line);
                }
            }
        })
    }
}

fn apply_env(cmd: &mut Command, env: &EnvOverrides<'_>) {
    for (key, value) in env {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
}

/// RAII guard that always removes the staging temp directory when setup ends.
pub(crate) struct TempWorkspace {
    pub(crate) dir: PathBuf,
}

impl TempWorkspace {
    pub(crate) fn create(data_dir: &Path) -> Result<Self> {
        let dir = data_dir.join(format!(".setup_tmp_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Self { dir })
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Developer choices for one setup run (`cargo xtask pack`). The default is
/// the player's setup.
#[derive(Clone, Debug, Default)]
pub struct SetupOptions {
    /// The bake tool and the game binary to pack, instead of the ones found
    /// beside the launcher.
    pub bake_bin: Option<PathBuf>,
    pub game_bin: Option<PathBuf>,
    /// Keep the baked tree and the missions in these folders (replaced).
    pub keep_baked: Option<PathBuf>,
    pub keep_missions: Option<PathBuf>,
    /// Stop after the bake: no pack, no stamp, no icon.
    pub bake_only: bool,
    /// Bake every group, reusing nothing.
    pub full_bake: bool,
    /// Keep the retail audio encode (no restoration).
    pub retail_audio: bool,
    /// Fail when the finished bake misses music or BF1 shadows. A player's
    /// setup only warns.
    pub strict_checks: bool,
    /// A local PS2 BF2 CORE.LVL for the BF2 menu glyphs.
    pub menu_font_core: Option<PathBuf>,
    /// Look for texture packs here instead of `openbf_data/visual_packs`.
    pub visual_packs: Option<PathBuf>,
    /// Write the helmet icon for each OS here (linux/, windows/, macos/).
    pub branding_out: Option<PathBuf>,
}

/// Execute the full 6-step native setup pipeline and clean up all temporary files.
pub fn run_setup(
    paths: &LauncherPaths,
    config: &LauncherConfig,
    cancel: Arc<AtomicBool>,
    active_children: ActiveChildren,
    sink: Arc<dyn ProgressSink>,
) -> Result<()> {
    run_setup_with(
        paths,
        config,
        &SetupOptions::default(),
        cancel,
        active_children,
        sink,
    )
}

/// [`run_setup`] with developer options.
pub fn run_setup_with(
    paths: &LauncherPaths,
    config: &LauncherConfig,
    opts: &SetupOptions,
    cancel: Arc<AtomicBool>,
    active_children: ActiveChildren,
    sink: Arc<dyn ProgressSink>,
) -> Result<()> {
    let started = Instant::now();
    announce_step(
        sink.as_ref(),
        1,
        STEP_COUNT,
        "verifying tools and game sources",
    );

    let plan = BuildPlan::from_config(config)?;
    let bake_bin = match &opts.bake_bin {
        Some(bin) => bin.clone(),
        None => paths.bake_bin().ok_or_else(|| anyhow!("bake tool not found (expected bake{EXE_SUFFIX} in openbf_data/tools/ or beside the launcher)"))?,
    };
    let base_game_bin = game_to_pack(opts, || paths.base_game_bin())?;
    if let Some(core) = &opts.menu_font_core {
        if !core.is_file() {
            bail!("--menu-font-core needs a local PS2 BF2 CORE.LVL file");
        }
    }
    let launcher_exe = std::env::current_exe().context("locating launcher executable")?;

    let ffmpeg_bin = find_ffmpeg(paths)?;

    let ctx = ExecCtx {
        bake_bin,
        launcher_exe,
        ffmpeg_bin,
        cancel,
        active_children,
        next_child_id: std::sync::atomic::AtomicU64::new(1),
        sink,
        step_total: STEP_COUNT,
        restore_audio: !opts.retail_audio,
        menu_font_core: opts.menu_font_core.clone(),
    };

    let describe = |game: GameId, primary: &GameSource| {
        let donors: Vec<&str> = plan
            .donors(game)
            .iter()
            .map(|d| d.platform().label())
            .collect();
        if donors.is_empty() {
            primary.platform().label().to_owned()
        } else {
            format!(
                "{}, donors {}",
                primary.platform().label(),
                donors.join(" + ")
            )
        }
    };
    match &plan.bf1 {
        Some(bf1) => ctx.log(&format!(
            "Sources: Battlefront I ({}) + Battlefront II ({})",
            describe(GameId::Bf1, bf1),
            describe(GameId::Bf2, &plan.bf2)
        )),
        None => ctx.log(&format!(
            "Sources: Battlefront II only ({}; prone disabled, BF1 maps hidden)",
            describe(GameId::Bf2, &plan.bf2)
        )),
    }
    if let Some(dlc) = &plan.dlc_dir {
        ctx.log(&format!("DLC Heroes folder: {}", dlc.display()));
    }

    std::fs::create_dir_all(&paths.data_dir)
        .with_context(|| format!("creating {}", paths.data_dir.display()))?;
    // Also clean up any stale `.setup_tmp_*` left by a hard kill from a previous run.
    cleanup_stale_temps(&paths.data_dir);
    let temp = TempWorkspace::create(&paths.data_dir)?;

    // Step 2: extract discs (PS2/Xbox ISOs -> temp; PC uses _LVL_PC in place).
    ctx.step(2, "extracting disc data");
    let bf1_tree = match &plan.bf1 {
        Some(src) => Some(prepare_source_tree(&ctx, GameId::Bf1, src, &temp.dir)?),
        None => None,
    };
    let bf2_tree = prepare_source_tree(&ctx, GameId::Bf2, &plan.bf2, &temp.dir)?;
    let mut donors = DonorTrees::default();
    for game in [GameId::Bf1, GameId::Bf2] {
        for donor in plan.donors(game) {
            let tree = prepare_source_tree(&ctx, game, donor, &temp.dir)?;
            donors.set(game, donor.platform(), tree);
        }
    }

    // Step 3: extract Lua bytecode via embedded scripts.
    ctx.step(3, "extracting Lua scripts");
    let embedded = MaterializedMissions::materialize(&temp.dir)?;
    let trees = BakeTrees {
        bf1: bf1_tree,
        bf2: bf2_tree,
        donors,
        bf2_iso: plan.bf2.disc_image().map(Path::to_path_buf),
        lua_root: temp.dir.join("lua"),
        out_dir: temp.dir.join("assets_baked"),
        temp_root: temp.dir.clone(),
    };
    embedded.extract_lua(&ctx, &trees)?;

    // Step 4: generate missions/*.ron with missiongen.
    ctx.step(4, "generating missions");
    let missions_dir = temp.dir.join("missions");
    embedded.generate_missions(&ctx, &plan, &trees, &missions_dir)?;

    // Step 5: bake the asset groups that changed; reuse the rest (bake_reuse).
    // Bake only writes no game: it reuses from the tree it kept last time.
    let reuse_from = match (&opts.keep_baked, opts.bake_only) {
        (Some(tree), true) => bake_reuse::ReuseFrom::KeptTree(tree),
        _ => bake_reuse::ReuseFrom::Game(&paths.game_out),
    };
    let mut baked =
        bake_reuse::bake_assets(&ctx, reuse_from, &plan, &trees, &embedded, opts.full_bake)?;
    // A reused unit that fails the checks would fail them on every setup
    // after, so bake every group once more before giving up.
    let has_bf1 = plan.bf1.is_some();
    let mut checked = bake_checks::check(&trees.out_dir, has_bf1);
    if let (Err(e), true) = (&checked, baked.reused) {
        ctx.log(&format!("{e:#}; baking every group again"));
        baked = bake_reuse::bake_assets(&ctx, reuse_from, &plan, &trees, &embedded, true)?;
        checked = bake_checks::check(&trees.out_dir, has_bf1);
    }
    // The checks are a developer's guard: a player's game is still worth
    // building with a track or a shadow short.
    if let Err(e) = checked {
        if opts.strict_checks {
            return Err(e);
        }
        ctx.log(&format!("Warning: {e:#}"));
    }
    let bake_record = baked.record;
    let Some(base_game_bin) = base_game_bin else {
        keep_outputs(
            &ctx,
            opts,
            &trees.out_dir,
            &missions_dir,
            bake_record.as_ref(),
        )?;
        let elapsed = started.elapsed().as_secs();
        ctx.log(&format!(
            "Bake only: done in {:02}:{:02}; no game written",
            elapsed / 60,
            elapsed % 60
        ));
        return Ok(());
    };

    // Step 6: pack into split openbf.exe (~20 MB) + openbf.pak, with any
    // enabled texture packs. No packs adds nothing to the archive.
    ctx.step(6, "packing game archive");
    let log = |line: &str| ctx.log(line);
    let extras = crate::visual_packs::apply::for_setup(
        paths,
        config,
        opts.visual_packs.as_deref(),
        &trees.out_dir,
        &temp.dir,
        &log,
        &ctx.cancel,
    );
    let mut mounts = vec![
        ("assets_baked".to_owned(), trees.out_dir.clone()),
        ("missions".to_owned(), missions_dir.clone()),
    ];
    mounts.extend(extras.mounts);
    pack_split_game(
        &ctx,
        &base_game_bin,
        &paths.game_out,
        &mounts,
        extras.replacements.as_deref(),
        &temp.dir,
    )?;
    keep_outputs(
        &ctx,
        opts,
        &trees.out_dir,
        &missions_dir,
        bake_record.as_ref(),
    )?;

    // Drop temp workspace explicitly so cleanup errors (if any) happen before "Setup complete".
    drop(temp);

    // Record what built it, so an update can tell the game is stale, and
    // which files each bake unit wrote, so the next setup can reuse them.
    let groups = bake_record.and_then(|r| match r.save(&paths.game_out) {
        Ok(digest) => Some(digest),
        Err(e) => {
            ctx.log(&format!("bake group record not written: {e:#}"));
            None
        }
    });
    let stamp = crate::build_stamp::write_with_groups(
        &paths.game_out,
        &base_game_bin,
        &ctx.bake_bin,
        groups,
    );
    match stamp {
        Ok(_) => {}
        Err(e) if paths.is_bundled_release() => {
            return Err(e).context("writing the build stamp");
        }
        Err(e) => ctx.log(&format!("build stamp not written: {e:#}")),
    }

    // The game's helmet icon and the shortcuts: best effort, never an error.
    crate::app_icons::after_setup(paths, !config.desktop_shortcut_off, &|line| ctx.log(line));
    if let Some(dir) = &opts.branding_out {
        let png = paths
            .data_dir
            .join(crate::app_icons::ICON_DIR)
            .join(crate::app_icons::HELMET_PNG);
        match crate::app_icons::write_branding(&png, dir) {
            Ok(()) => ctx.log(&format!("Game icon for each OS: {}", dir.display())),
            Err(e) => ctx.log(&format!("Game icon for each OS: not written ({e:#})")),
        }
    }

    let elapsed = started.elapsed().as_secs();
    ctx.log(&format!(
        "Setup complete in {:02}:{:02} -> {}",
        elapsed / 60,
        elapsed % 60,
        paths.game_out.display()
    ));
    Ok(())
}

/// The game binary step 6 packs, or None for bake only. Bake only wins over
/// a game binary: no game is written either way.
fn game_to_pack(
    opts: &SetupOptions,
    found: impl FnOnce() -> Option<PathBuf>,
) -> Result<Option<PathBuf>> {
    match (&opts.game_bin, opts.bake_only) {
        (_, true) => Ok(None),
        (Some(bin), false) => Ok(Some(bin.clone())),
        (None, false) => found().map(Some).ok_or_else(|| {
            anyhow!("base game binary not found (expected openbf{EXE_SUFFIX} or game{EXE_SUFFIX})")
        }),
    }
}

/// Move the bake and the missions out of the setup workspace when asked.
/// The kept bake's record goes beside it, so a bake only run reuses it: it is
/// removed before the tree is replaced and written after.
fn keep_outputs(
    ctx: &ExecCtx,
    opts: &SetupOptions,
    baked: &Path,
    missions: &Path,
    record: Option<&bake_units::Record>,
) -> Result<()> {
    if let Some(dst) = &opts.keep_baked {
        let kept = bake_units::kept_record_path(dst);
        match std::fs::remove_file(&kept) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("removing {}", kept.display())),
        }
        move_tree(baked, dst)?;
        ctx.log(&format!("Kept {}", dst.display()));
        if let Some(record) = record {
            if let Err(e) = record.save_at(&kept) {
                ctx.log(&format!("bake group record not written: {e:#}"));
            }
        }
    }
    if let Some(dst) = &opts.keep_missions {
        move_tree(missions, dst)?;
        ctx.log(&format!("Kept {}", dst.display()));
    }
    Ok(())
}

/// Replace `dst` with the tree at `src`: a rename, or a copy across file
/// systems. Never through a link: that folder belongs to someone else.
pub(crate) fn move_tree(src: &Path, dst: &Path) -> Result<()> {
    if dst.is_symlink() {
        bail!("{} is a link; give a folder of your own", dst.display());
    }
    match std::fs::remove_dir_all(dst) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("clearing {}", dst.display())),
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    copy_tree(src, dst)?;
    std::fs::remove_dir_all(src).with_context(|| format!("removing {}", src.display()))
}

fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst).with_context(|| format!("creating {}", dst.display()))?;
    for entry in std::fs::read_dir(src).with_context(|| format!("listing {}", src.display()))? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)
                .with_context(|| format!("copying to {}", to.display()))?;
        }
    }
    Ok(())
}

/// The LVL directory the bake reads for one game: a PC install's `_LVL_PC`
/// in place, or a console disc extracted into the setup temp directory.
fn prepare_source_tree(
    ctx: &ExecCtx,
    game: GameId,
    source: &GameSource,
    temp_root: &Path,
) -> Result<PathBuf> {
    let (iso, subcommand, folder, lvl_dir) = match source {
        GameSource::PcLvlDir(dir) => {
            ctx.log(&format!(
                "{}: using PC data at {}",
                game.title(),
                dir.display()
            ));
            return Ok(dir.clone());
        }
        GameSource::Ps2Iso(iso) => (
            iso,
            "extract-iso",
            game.as_str().to_owned(),
            "DATA/_LVL_PS2",
        ),
        GameSource::XboxIso(iso) => (
            iso,
            "extract-xiso",
            format!("xbox_{}", game.as_str()),
            "Data/_LVL_XBOX",
        ),
    };
    let dest = temp_root.join("extracted").join(folder);
    std::fs::create_dir_all(&dest)?;
    ctx.run_bake(&args![subcommand, iso, dest], &[])?;
    Ok(ci_path(&dest, lvl_dir))
}

/// Write `out_exe` and `openbf.pak` from `mounts` (`<name>=<dir>`), with an
/// optional `--replacements` list, and swap them in.
pub(crate) fn pack_split_game(
    ctx: &ExecCtx,
    base_game_bin: &Path,
    out_exe: &Path,
    mounts: &[(String, PathBuf)],
    replacements: Option<&Path>,
    temp_root: &Path,
) -> Result<()> {
    ctx.check_cancelled()?;
    if let Some(parent) = out_exe.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let packer_copy = temp_root.join(format!("pack-tmp{EXE_SUFFIX}"));
    std::fs::copy(base_game_bin, &packer_copy).with_context(|| {
        format!(
            "copying {} to {}",
            base_game_bin.display(),
            packer_copy.display()
        )
    })?;

    let pak_out = out_exe.with_file_name(pak::PAK_NAME);
    let new_exe = out_exe.with_file_name(format!("openbf.new{EXE_SUFFIX}"));
    let new_pak = out_exe.with_file_name(format!("{}.new", pak::PAK_NAME));
    let remove_staged = || {
        let _ = std::fs::remove_file(&new_exe);
        let _ = std::fs::remove_file(&new_pak);
    };
    remove_staged();

    let mut cmd = Command::new(&packer_copy);
    cmd.args(args![
        "--write-pack",
        new_exe,
        "--pak",
        new_pak,
        "--split-at",
        "0"
    ]);
    if let Some(list) = replacements {
        cmd.arg("--replacements").arg(list);
    }
    cmd.args(mounts.iter().map(|(name, dir)| mount_arg(name, dir)));
    if let Err(e) = ctx.run_command(cmd, "game --write-pack") {
        remove_staged();
        return Err(e);
    }

    if let Err(e) = swap_in_split_game(out_exe, &new_exe, &new_pak, &pak_out) {
        remove_staged();
        return Err(e);
    }
    Ok(())
}

/// Install the staged `new_exe` and `new_pak` over the built game.
fn swap_in_split_game(
    out_exe: &Path,
    new_exe: &Path,
    new_pak: &Path,
    pak_out: &Path,
) -> Result<()> {
    // The old game is about to change: drop its stamp first, so a build that
    // stops between the two swaps reads as needing a rebuild (crate::build_stamp).
    crate::build_stamp::clear(out_exe)?;
    // Swap pak first, then exe, so a split build never pairs a new exe with an old pak.
    if new_pak.exists() {
        replace_file(new_pak, pak_out)?;
    }
    replace_file(new_exe, out_exe)
}

/// `<name>=<dir>` for `--write-pack`.
fn mount_arg(name: &str, dir: &Path) -> OsString {
    let mut arg = OsString::from(name);
    arg.push("=");
    arg.push(dir.as_os_str());
    arg
}

pub(crate) fn replace_file(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    if dst.exists() {
        let backup = dst.with_extension("old");
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(dst, &backup)
            .with_context(|| format!("moving previous {} aside", dst.display()))?;
        if let Err(e) = std::fs::rename(src, dst) {
            let _ = std::fs::rename(&backup, dst);
            return Err(e).with_context(|| format!("installing {}", dst.display()));
        }
        let _ = std::fs::remove_file(&backup);
        return Ok(());
    }
    std::fs::rename(src, dst)
        .with_context(|| format!("installing {} -> {}", src.display(), dst.display()))
}

fn cleanup_stale_temps(data_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(data_dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir()
            && p.file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|n| n.starts_with(".setup_tmp_"))
        {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NullSink;
    impl ProgressSink for NullSink {
        fn on_step(&self, _index: u8, _total: u8, _label: &str) {}
        fn on_line(&self, _line: &str) {}
    }

    fn test_ctx(cancel: Arc<AtomicBool>) -> ExecCtx {
        ExecCtx {
            bake_bin: PathBuf::from("bake"),
            launcher_exe: PathBuf::from("openbf-launcher"),
            ffmpeg_bin: PathBuf::from("ffmpeg"),
            cancel,
            active_children: Arc::new(Mutex::new(Vec::new())),
            next_child_id: std::sync::atomic::AtomicU64::new(1),
            sink: Arc::new(NullSink),
            step_total: STEP_COUNT,
            restore_audio: true,
            menu_font_core: None,
        }
    }

    #[test]
    fn swap_drops_the_stamp_before_touching_the_game() {
        let dir = std::env::temp_dir().join(format!("openbf_swap_stamp_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out_exe = dir.join(format!("openbf{EXE_SUFFIX}"));
        let pak_out = dir.join(pak::PAK_NAME);
        let new_exe = dir.join(format!("openbf.new{EXE_SUFFIX}"));
        let new_pak = dir.join(format!("{}.new", pak::PAK_NAME));
        std::fs::write(&out_exe, b"old exe").unwrap();
        std::fs::write(&pak_out, b"old pak").unwrap();
        crate::build_stamp::BuildStamp {
            schema: crate::build_stamp::SCHEMA,
            launcher_version: "0".into(),
            engine_sha256: "e".into(),
            data_key: "k".into(),
            bake_formats: "{}".into(),
            bake_groups: None,
        }
        .save(&out_exe)
        .unwrap();
        // The pak swaps in; the exe swap then fails (its staged file is missing).
        std::fs::write(&new_pak, b"new pak").unwrap();
        assert!(swap_in_split_game(&out_exe, &new_exe, &new_pak, &pak_out).is_err());
        assert_eq!(std::fs::read(&pak_out).unwrap(), b"new pak");
        assert_eq!(std::fs::read(&out_exe).unwrap(), b"old exe");
        // New pak with the old exe: the stamp must already be gone.
        assert_eq!(crate::build_stamp::BuildStamp::load(&out_exe), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bake_only_packs_no_game_even_with_a_game_binary() {
        let found = || Some(PathBuf::from("/found/openbf"));
        let mut opts = SetupOptions {
            game_bin: Some("/given/game".into()),
            bake_only: true,
            ..SetupOptions::default()
        };
        assert_eq!(game_to_pack(&opts, found).unwrap(), None);
        opts.bake_only = false;
        assert_eq!(
            game_to_pack(&opts, found).unwrap(),
            Some(PathBuf::from("/given/game"))
        );
        opts.game_bin = None;
        assert_eq!(
            game_to_pack(&opts, found).unwrap(),
            Some(PathBuf::from("/found/openbf"))
        );
        assert!(game_to_pack(&opts, || None).is_err());
    }

    #[test]
    fn abort_batch_prevents_running_command() {
        let ctx = test_ctx(Arc::new(AtomicBool::new(false)));
        let abort = AtomicBool::new(true);
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exit 0"]);
        let err = ctx
            .run_command_with_abort(cmd, "aborted-step", Some(&abort))
            .unwrap_err();
        assert!(format!("{err:#}").contains("aborted"));
    }

    #[cfg(unix)]
    #[test]
    fn cancel_kills_grandchild_process_group_without_hanging_stdout() {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = test_ctx(Arc::clone(&cancel));
        let cancel_bg = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            cancel_bg.store(true, Ordering::SeqCst);
        });

        let start = Instant::now();
        let mut cmd = Command::new("sh");
        // Spawn a grandchild `sleep 30` that inherits stdout; without process-group
        // kill, streams.join() would block for 30s!
        cmd.args(["-c", "sleep 30 & wait"]);
        let res = ctx.run_command(cmd, "grandchild-test");
        assert!(res.is_err(), "cancelled command must fail");
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "process-group kill must terminate grandchild promptly, took {:?}",
            start.elapsed()
        );
    }
}
