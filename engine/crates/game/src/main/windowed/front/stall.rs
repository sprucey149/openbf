//! A shell frame that took long: one log line with the page, the GC screen
//! before and after, the GC commands handled and where the time went, so a
//! freeze seen in play can be found in the session log (issue #216). Time lost
//! between two shell frames has a line of its own.

use std::cell::RefCell;
use std::fmt::Write;
use std::time::Instant;

use core::fmath::FloatExt;
use ui::shell_ps2::galactic::{GcScreen, GcUiCommand};
use ui::shell_ps2::Page;

use super::App;

/// [ours] A frame slower than this is logged. Ten frames at 60 Hz is a
/// hitch a player notices. replace: a value from playtest logs if it is too
/// noisy.
const STALL_MS: f64 = 160.0;

/// The work timed on its own inside a shell frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    SaveWrite,
    SaveRemove,
    SaveList,
    GalaxyLoad,
    Render,
}

const PARTS: [(Part, &str); 5] = [
    (Part::SaveWrite, "save write"),
    (Part::SaveRemove, "save remove"),
    (Part::SaveList, "save list"),
    (Part::GalaxyLoad, "galaxy load"),
    (Part::Render, "render"),
];

/// What this frame did so far.
#[derive(Debug, Default)]
struct Work {
    /// The kinds of GC command handled, never what they hold.
    commands: Vec<String>,
    /// Each part's ms, by its place in `PARTS`; None when it did not run.
    ms: [Option<f64>; PARTS.len()],
    /// How many saves the last list read held.
    saves: usize,
}

thread_local! {
    /// The shell runs on the main thread only.
    static WORK: RefCell<Work> = RefCell::default();
}

/// Run `f` and add its time to this frame's `part`.
pub(super) fn timed<T>(part: Part, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    WORK.with_borrow_mut(|w| *w.ms[part as usize].get_or_insert(0.0) += ms);
    out
}

pub(super) fn note_saves(count: usize) {
    WORK.with_borrow_mut(|w| w.saves = count);
}

pub(super) fn note_command(cmd: &GcUiCommand) {
    let kind = command_kind(cmd);
    WORK.with_borrow_mut(|w| w.commands.push(kind));
}

/// A command's variant name alone: a save name never reaches the log.
fn command_kind(cmd: &GcUiCommand) -> String {
    let text = format!("{cmd:?}");
    let end = text
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(text.len());
    text[..end].to_owned()
}

/// The page and the GC screen a frame started or ended on.
type Place = (Option<Page>, Option<GcScreen>);

/// The slow frame's line, or None for a frame within the limit.
fn frame_line(ms: f64, before: Place, after: Place, work: &Work) -> Option<String> {
    if ms <= STALL_MS {
        return None;
    }
    let mut line = format!("shell: slow frame {ms:.0} ms (page ");
    let _ = write!(line, "{:?}", before.0);
    if after.0 != before.0 {
        let _ = write!(line, " to {:?}", after.0);
    }
    let _ = write!(line, ", gc screen {:?}", before.1);
    if after.1 != before.1 {
        let _ = write!(line, " to {:?}", after.1);
    }
    if !work.commands.is_empty() {
        let _ = write!(line, "; gc commands {}", work.commands.join(" + "));
    }
    let mut other = ms;
    for ((part, name), t) in PARTS.iter().zip(work.ms) {
        let Some(t) = t else { continue };
        other -= t;
        let _ = write!(line, "; {name} {t:.0} ms");
        if *part == Part::SaveList {
            let _ = write!(line, " for {} saves", work.saves);
        }
    }
    let _ = write!(line, "; other {:.0} ms)", other.fmax(0.0));
    Some(line)
}

/// The line for time lost between two shell frames: `gap_ms` from the last
/// frame's start to this one's, less the `last_ms` that frame took. None
/// within the limit, or when `last_ms` is None (no shell frame just before).
fn gap_line(gap_ms: f64, last_ms: Option<f64>, at: Place) -> Option<String> {
    let outside = gap_ms - last_ms?;
    (outside > STALL_MS).then(|| {
        format!(
            "shell: slow gap {outside:.0} ms outside the shell frame (page {:?}, gc screen {:?})",
            at.0, at.1
        )
    })
}

impl App {
    fn shell_place(&self) -> Place {
        self.front.as_ref().map_or((None, None), |f| {
            (Some(f.menus.page), Some(f.menus.galactic.screen))
        })
    }

    /// `redraw_shell`, timed. `gap` is the seconds since the last frame of
    /// any screen started, `last_ms` what that frame took if it was the
    /// shell's and the window kept the focus since.
    pub(in super::super) fn redraw_shell_timed(&mut self, dt: f32, gap: f32, last_ms: Option<f64>) {
        let before = self.shell_place();
        if let Some(line) = gap_line(f64::from(gap) * 1000.0, last_ms, before) {
            eprintln!("{line}");
        }
        WORK.set(Work::default());
        let start = Instant::now();
        self.redraw_shell(dt);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if let Some(line) = frame_line(ms, before, self.shell_place(), &WORK.take()) {
            eprintln!("{line}");
        }
        self.last_shell_ms = self.focused.then_some(ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GC: Option<Page> = Some(Page::GalacticConquest);

    fn work(commands: &[GcUiCommand], parts: &[(Part, f64)]) -> Work {
        let mut w = Work {
            commands: commands.iter().map(command_kind).collect(),
            saves: 4,
            ..Work::default()
        };
        for &(p, ms) in parts {
            w.ms[p as usize] = Some(ms);
        }
        w
    }

    #[test]
    fn a_slow_frame_names_its_work() {
        let saves = (GC, Some(GcScreen::Saves));
        let pause = (GC, Some(GcScreen::GcPause));
        let delete = GcUiCommand::DeleteSave {
            save_id: "My private run".into(),
        };
        let w = work(
            &[delete],
            &[(Part::SaveRemove, 2000.0), (Part::Render, 5.0)],
        );
        assert_eq!(
            frame_line(2010.0, saves, saves, &w).unwrap(),
            "shell: slow frame 2010 ms (page Some(GalacticConquest), gc screen Some(Saves); \
             gc commands DeleteSave; save remove 2000 ms; render 5 ms; other 5 ms)"
        );

        let w = work(&[], &[(Part::GalaxyLoad, 900.0), (Part::Render, 30.0)]);
        assert_eq!(
            frame_line(940.0, saves, pause, &w).unwrap(),
            "shell: slow frame 940 ms (page Some(GalacticConquest), \
             gc screen Some(Saves) to Some(GcPause); galaxy load 900 ms; render 30 ms; \
             other 10 ms)"
        );

        let w = work(&[], &[(Part::SaveList, 300.0)]);
        let line = frame_line(300.0, pause, saves, &w).unwrap();
        assert!(line.contains("save list 300 ms for 4 saves"), "{line}");
    }

    #[test]
    fn a_fast_frame_or_gap_prints_nothing() {
        let at = (GC, Some(GcScreen::Saves));
        assert_eq!(frame_line(STALL_MS, at, at, &Work::default()), None);
        assert_eq!(gap_line(16.0, Some(2.0), at), None);
        // A long frame is not also a long gap.
        assert_eq!(gap_line(2016.0, Some(2000.0), at), None);
    }

    #[test]
    fn a_gap_outside_the_frame_reads_as_one() {
        let at = (GC, Some(GcScreen::Saves));
        assert_eq!(
            gap_line(2005.0, Some(5.0), at).unwrap(),
            "shell: slow gap 2000 ms outside the shell frame (page Some(GalacticConquest), \
             gc screen Some(Saves))"
        );
        // The first frame, and the first after the focus was away.
        assert_eq!(gap_line(60_000.0, None, at), None);
    }

    #[test]
    fn a_part_run_twice_adds_up_and_a_command_keeps_its_name_only() {
        WORK.set(Work::default());
        assert_eq!(timed(Part::SaveList, || 7), 7);
        timed(Part::SaveList, || ());
        note_command(&GcUiCommand::OpenSaves { save_mode: true });
        note_command(&GcUiCommand::SkipTurn);
        let w = WORK.take();
        assert_eq!(w.commands, ["OpenSaves", "SkipTurn"]);
        assert!(w.ms[Part::SaveList as usize].is_some());
        assert_eq!(w.ms[Part::Render as usize], None);
        for (i, (p, _)) in PARTS.iter().enumerate() {
            assert_eq!(*p as usize, i);
        }
    }
}
