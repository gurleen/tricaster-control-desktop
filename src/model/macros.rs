//! Plays macros. Lives as long as the app, so a macro carries on when you
//! switch pages, and anything (the pad, the editor, later a Stream Deck) can
//! start or stop one by id.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::{Device, SettingsStore};
use crate::{
    macros::{Cue, length_ms, schedule},
    tricaster::{Shortcut, shortcut::Wire},
};

/// How often views hear about a running macro, for playheads and progress.
const FRAME: Duration = Duration::from_millis(33);

pub struct MacroRunner {
    engine: Engine,
    device: Entity<Device>,
    settings: Entity<SettingsStore>,
    timer: Option<Task<()>>,
}

impl MacroRunner {
    pub fn new(device: Entity<Device>, settings: Entity<SettingsStore>) -> Self {
        Self {
            engine: Engine::default(),
            device,
            settings,
            timer: None,
        }
    }

    pub fn play(&mut self, id: &str, cx: &mut Context<Self>) {
        self.play_from(id, 0, cx);
    }

    /// Plays from `from_ms` in, skipping what comes before. Restarts the macro
    /// if it is already playing.
    pub fn play_from(&mut self, id: &str, from_ms: u64, cx: &mut Context<Self>) {
        let macros = &self.settings.read(cx).get().macros;
        let (cues, length) = (schedule(macros, id), length_ms(macros, id));
        self.engine.start(id, cues, length, from_ms, Instant::now());
        self.run(cx);
    }

    /// Plays the macro, or stops it if it is playing. What a pad key does.
    pub fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_running(id) {
            self.stop(id, cx);
        } else {
            self.play(id, cx);
        }
    }

    pub fn stop(&mut self, id: &str, cx: &mut Context<Self>) {
        self.engine.stop(id);
        cx.notify();
    }

    pub fn stop_all(&mut self, cx: &mut Context<Self>) {
        self.engine.runs.clear();
        cx.notify();
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.engine.find(id).is_some()
    }

    pub fn count(&self) -> usize {
        self.engine.runs.len()
    }

    /// Time into a running macro.
    pub fn position_ms(&self, id: &str) -> Option<u64> {
        Some(self.engine.find(id)?.elapsed_ms(Instant::now()))
    }

    /// How far through a running macro is, 0 to 1.
    pub fn progress(&self, id: &str) -> Option<f32> {
        let run = self.engine.find(id)?;
        let elapsed = run.elapsed_ms(Instant::now());
        Some(if run.length_ms == 0 {
            1.
        } else {
            (elapsed as f32 / run.length_ms as f32).min(1.)
        })
    }

    /// Sends what is due and keeps a timer going while anything plays.
    fn run(&mut self, cx: &mut Context<Self>) {
        self.send_due(cx);
        if self.timer.is_some() || self.engine.runs.is_empty() {
            return;
        }
        self.timer = Some(cx.spawn(async move |this, cx| {
            let mut wait = Duration::ZERO;
            loop {
                cx.background_executor().timer(wait).await;
                let next = this.update(cx, |this, cx| {
                    this.send_due(cx);
                    this.engine.next_wake(Instant::now())
                });
                match next {
                    Ok(Some(next)) => wait = next.min(FRAME),
                    _ => break,
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.timer = None;
                cx.notify();
            });
        }));
    }

    fn send_due(&mut self, cx: &mut Context<Self>) {
        let due = self.engine.due(Instant::now());
        if !due.is_empty() {
            self.device.update(cx, |device, cx| {
                for wire in due {
                    device.send(Shortcut::Raw(wire), cx);
                }
            });
        }
        cx.notify();
    }
}

/// Macro runs, without timers or sending, so it can be tested.
#[derive(Default)]
struct Engine {
    runs: Vec<Run>,
}

struct Run {
    macro_id: String,
    /// When the macro's time zero was, or would have been.
    zero: Instant,
    cues: Vec<Cue>,
    next: usize,
    length_ms: u64,
}

impl Run {
    fn elapsed_ms(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.zero).as_millis() as u64
    }

    fn is_done(&self, now: Instant) -> bool {
        self.next >= self.cues.len() && self.elapsed_ms(now) >= self.length_ms
    }
}

impl Engine {
    fn start(&mut self, id: &str, cues: Vec<Cue>, length_ms: u64, from_ms: u64, now: Instant) {
        self.stop(id);
        let next = cues.partition_point(|c| c.at_ms < from_ms);
        self.runs.push(Run {
            macro_id: id.into(),
            zero: now.checked_sub(Duration::from_millis(from_ms)).unwrap_or(now),
            cues,
            next,
            length_ms,
        });
    }

    fn stop(&mut self, id: &str) {
        self.runs.retain(|r| r.macro_id != id);
    }

    fn find(&self, id: &str) -> Option<&Run> {
        self.runs.iter().find(|r| r.macro_id == id)
    }

    /// Shortcuts whose time has come, oldest first. Finished runs end here.
    fn due(&mut self, now: Instant) -> Vec<Wire> {
        let mut due: Vec<(Instant, Wire)> = vec![];
        for run in &mut self.runs {
            let elapsed = run.elapsed_ms(now);
            while let Some(cue) = run.cues.get(run.next).filter(|c| c.at_ms <= elapsed) {
                due.push((run.zero + Duration::from_millis(cue.at_ms), cue.wire.clone()));
                run.next += 1;
            }
        }
        self.runs.retain(|r| !r.is_done(now));
        due.sort_by_key(|(at, _)| *at);
        due.into_iter().map(|(_, wire)| wire).collect()
    }

    /// Time until the next cue or the end of a run; `None` once nothing plays.
    fn next_wake(&self, now: Instant) -> Option<Duration> {
        self.runs
            .iter()
            .map(|run| {
                let at = run.cues.get(run.next).map_or(run.length_ms, |c| c.at_ms);
                Duration::from_millis(at.saturating_sub(run.elapsed_ms(now)))
            })
            .min()
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's `test` macro would shadow the standard one.
    use super::{Cue, Duration, Engine, Instant, Wire};

    fn cue(at_ms: u64, name: &str) -> Cue {
        Cue {
            at_ms,
            wire: Wire {
                name: name.into(),
                value: None,
                entries: vec![],
            },
        }
    }

    fn names(wires: Vec<Wire>) -> Vec<String> {
        wires.into_iter().map(|w| w.name).collect()
    }

    #[test]
    fn cues_go_out_on_time_and_runs_end() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut e = Engine::default();
        e.start("m", vec![cue(0, "a"), cue(100, "b"), cue(100, "c")], 250, 0, t0);
        assert_eq!(names(e.due(t0)), ["a"]);
        assert_eq!(e.next_wake(ms(40)), Some(Duration::from_millis(60)));
        assert!(e.due(ms(99)).is_empty());
        assert_eq!(names(e.due(ms(130))), ["b", "c"]);
        // Nothing left to send, but the macro lasts until its end.
        assert_eq!(e.next_wake(ms(130)), Some(Duration::from_millis(120)));
        assert!(e.find("m").is_some());
        e.due(ms(250));
        assert!(e.find("m").is_none());
        assert_eq!(e.next_wake(ms(250)), None);
    }

    #[test]
    fn playing_from_a_point_skips_earlier_cues() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let mut e = Engine::default();
        e.start("m", vec![cue(0, "a"), cue(500, "b"), cue(900, "c")], 900, 500, t0);
        assert_eq!(e.find("m").unwrap().elapsed_ms(t0), 500);
        assert_eq!(names(e.due(t0)), ["b"]);
    }

    #[test]
    fn restarting_replaces_the_run() {
        let t0 = Instant::now();
        let mut e = Engine::default();
        e.start("m", vec![cue(0, "a"), cue(1000, "b")], 1000, 0, t0);
        e.start("other", vec![cue(10, "x")], 10, 0, t0);
        e.due(t0);
        e.start("m", vec![cue(0, "a")], 0, 0, t0 + Duration::from_millis(5));
        assert_eq!(e.runs.len(), 2);
        assert_eq!(names(e.due(t0 + Duration::from_millis(20))), ["a", "x"]);
        assert!(e.runs.is_empty());
    }
}
