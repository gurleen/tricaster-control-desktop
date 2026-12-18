//! Timed volume fades on any number of mixer channels at once.
//!
//! Fades move linearly in fader travel, like pulling a physical fader at a
//! steady speed, not in dB. This type only does the arithmetic: the caller
//! supplies the time and sends the levels it returns.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::taper::{clamp_db, db_to_pos, pos_to_db};
use crate::tricaster::Channel;

/// Who started a fade.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Strip(Channel),
    Snapshot(String),
    SoundPlayer,
}

/// One call to [`FadeEngine::start`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RunId(u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    /// Level to start from, when not where the channel is now.
    pub from: f64,
    pub to: f64,
}

#[derive(Clone, Debug)]
pub struct Fade {
    /// Level being sent right now.
    pub db: f64,
    pub target: f64,
    /// 0..=1
    pub progress: f32,
    pub group: Group,
    run: RunId,
    from_pos: f64,
    started: Instant,
    duration: Duration,
    last_sent: Option<f64>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Step {
    pub levels: Vec<(Channel, f64)>,
    /// Runs whose every channel reached its target. A run with a channel that
    /// was stopped or taken over by another fade never appears here.
    pub completed: Vec<RunId>,
}

#[derive(Default)]
pub struct FadeEngine {
    fades: HashMap<Channel, Fade>,
    /// Channels still to finish, per run that can still complete.
    runs: HashMap<RunId, usize>,
    next_run: u64,
}

impl FadeEngine {
    /// Starts fading every channel in `targets`, replacing fades already
    /// running on them. Call [`Self::step`] right after to get the first levels.
    pub fn start(
        &mut self,
        targets: impl IntoIterator<Item = (Channel, Target)>,
        duration: Duration,
        group: Group,
        now: Instant,
    ) -> RunId {
        let run = RunId(self.next_run);
        self.next_run += 1;
        let mut count = 0;
        for (ch, target) in targets {
            self.stop(&ch);
            let from = clamp_db(target.from);
            self.fades.insert(
                ch,
                Fade {
                    db: from,
                    target: clamp_db(target.to),
                    progress: 0.,
                    group: group.clone(),
                    run,
                    from_pos: db_to_pos(from),
                    started: now,
                    duration,
                    last_sent: None,
                },
            );
            count += 1;
        }
        self.runs.insert(run, count);
        run
    }

    pub fn get(&self, ch: &Channel) -> Option<&Fade> {
        self.fades.get(ch)
    }

    pub fn is_active(&self) -> bool {
        !self.fades.is_empty()
    }

    pub fn count(&self) -> usize {
        self.fades.len()
    }

    /// Progress of a group's fades, or `None` when none are running.
    pub fn group_progress(&self, group: &Group) -> Option<f32> {
        self.fades
            .values()
            .filter(|f| f.group == *group)
            .map(|f| f.progress)
            .reduce(f32::max)
    }

    /// Stops a channel where it is.
    pub fn stop(&mut self, ch: &Channel) {
        if let Some(f) = self.fades.remove(ch) {
            self.runs.remove(&f.run);
        }
    }

    pub fn stop_group(&mut self, group: &Group) {
        let runs = &mut self.runs;
        self.fades.retain(|_, f| {
            let keep = f.group != *group;
            if !keep {
                runs.remove(&f.run);
            }
            keep
        });
    }

    pub fn stop_all(&mut self) {
        self.fades.clear();
        self.runs.clear();
    }

    /// Advances every fade to `now`. A channel is only listed when its level
    /// changed, except that the exact target is always sent last.
    pub fn step(&mut self, now: Instant) -> Step {
        let mut step = Step::default();
        let runs = &mut self.runs;
        self.fades.retain(|ch, f| {
            let elapsed = now.saturating_duration_since(f.started).as_secs_f64();
            let total = f.duration.as_secs_f64();
            let progress = if total > 0. { (elapsed / total).min(1.) } else { 1. };
            let done = progress >= 1.;
            f.progress = progress as f32;
            f.db = if done {
                f.target
            } else {
                pos_to_db(f.from_pos + (db_to_pos(f.target) - f.from_pos) * progress)
            };
            if done || f.last_sent != Some(f.db) {
                f.last_sent = Some(f.db);
                step.levels.push((ch.clone(), f.db));
            }
            if done && let Some(left) = runs.get_mut(&f.run) {
                *left -= 1;
            }
            !done
        });
        self.runs.retain(|run, left| {
            if *left == 0 {
                step.completed.push(*run);
            }
            *left > 0
        });
        step.levels.sort_by(|a, b| a.0.cmp(&b.0));
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::taper::FLOOR_DB;

    const SECOND: Duration = Duration::from_secs(1);

    fn ch(name: &str) -> Channel {
        Channel::new(name)
    }

    fn to(from: f64, to: f64) -> Target {
        Target { from, to }
    }

    #[test]
    fn moves_evenly_in_fader_travel_and_lands_exactly() {
        let (mut e, t0) = (FadeEngine::default(), Instant::now());
        let run = e.start([(ch("input1"), to(0., FLOOR_DB))], SECOND, Group::SoundPlayer, t0);
        assert_eq!(e.step(t0).levels, [(ch("input1"), 0.)]);
        let half = e.step(t0 + SECOND / 2);
        assert_eq!(half.levels, [(ch("input1"), pos_to_db(0.375))]);
        assert!(half.completed.is_empty());
        let end = e.step(t0 + SECOND);
        assert_eq!(end.levels, [(ch("input1"), FLOOR_DB)]);
        assert_eq!(end.completed, [run]);
        assert!(!e.is_active());
    }

    #[test]
    fn unchanged_levels_are_not_resent() {
        let (mut e, t0) = (FadeEngine::default(), Instant::now());
        e.start([(ch("input1"), to(0., 1.))], SECOND * 100, Group::SoundPlayer, t0);
        assert_eq!(e.step(t0).levels.len(), 1);
        assert!(e.step(t0 + Duration::from_millis(40)).levels.is_empty());
    }

    #[test]
    fn zero_length_fades_cut() {
        let (mut e, t0) = (FadeEngine::default(), Instant::now());
        let run = e.start(
            [(ch("input1"), to(-20., -6.))],
            Duration::ZERO,
            Group::SoundPlayer,
            t0,
        );
        let step = e.step(t0);
        assert_eq!(step.levels, [(ch("input1"), -6.)]);
        assert_eq!(step.completed, [run]);
    }

    #[test]
    fn a_taken_over_run_never_completes() {
        let (mut e, t0) = (FadeEngine::default(), Instant::now());
        let snapshot = Group::Snapshot("a".into());
        e.start([(ch("sound"), to(0., FLOOR_DB))], SECOND, Group::SoundPlayer, t0);
        let second = e.start(
            [(ch("sound"), to(0., -6.)), (ch("input1"), to(0., -6.))],
            SECOND,
            snapshot.clone(),
            t0,
        );
        assert_eq!(e.group_progress(&Group::SoundPlayer), None);
        assert_eq!(e.step(t0 + SECOND).completed, [second]);

        e.start(
            [(ch("sound"), to(0., -6.)), (ch("input1"), to(0., -6.))],
            SECOND,
            snapshot,
            t0,
        );
        e.stop(&ch("input1"));
        let step = e.step(t0 + SECOND);
        assert_eq!(step.levels, [(ch("sound"), -6.)]);
        assert!(step.completed.is_empty());
    }
}
