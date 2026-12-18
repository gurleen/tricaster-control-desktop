use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Device;
use crate::{
    audio::fade::{Fade, FadeEngine, Group, RunId, Target},
    tricaster::{Channel, Shortcut},
};

const TICK: Duration = Duration::from_millis(40);

/// Runs fades and sends their levels. Lives as long as the app, so a fade
/// carries on when you switch pages.
pub struct Fades {
    engine: FadeEngine,
    device: Entity<Device>,
    timer: Option<Task<()>>,
}

pub struct FadeCompleted(pub RunId);

impl EventEmitter<FadeCompleted> for Fades {}

impl Fades {
    pub fn new(device: Entity<Device>) -> Self {
        Self {
            engine: FadeEngine::default(),
            device,
            timer: None,
        }
    }

    /// Level a channel is at now: mid-fade value, else what the TriCaster says.
    pub fn level(&self, ch: &Channel, cx: &App) -> Option<f64> {
        match self.engine.get(ch) {
            Some(fade) => Some(fade.db),
            None => self.device.read(cx).volume(ch),
        }
    }

    /// Fades channels from where they are to `targets`. Channels whose level
    /// isn't known yet are skipped. The first levels go out before this returns.
    pub fn start(
        &mut self,
        targets: impl IntoIterator<Item = (Channel, f64)>,
        duration: Duration,
        group: Group,
        cx: &mut Context<Self>,
    ) -> RunId {
        let targets: Vec<_> = targets
            .into_iter()
            .filter_map(|(ch, to)| {
                let from = self.level(&ch, cx)?;
                Some((ch, Target { from, to }))
            })
            .collect();
        self.start_from(targets, duration, group, cx)
    }

    pub fn start_from(
        &mut self,
        targets: Vec<(Channel, Target)>,
        duration: Duration,
        group: Group,
        cx: &mut Context<Self>,
    ) -> RunId {
        let run = self.engine.start(targets, duration, group, Instant::now());
        self.step(cx);
        if self.engine.is_active() && self.timer.is_none() {
            self.timer = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let active = this.update(cx, |this, cx| {
                        this.step(cx);
                        this.engine.is_active()
                    });
                    if !active.unwrap_or(false) {
                        break;
                    }
                }
                let _ = this.update(cx, |this, _| this.timer = None);
            }));
        }
        run
    }

    fn step(&mut self, cx: &mut Context<Self>) {
        let step = self.engine.step(Instant::now());
        self.device.update(cx, |device, cx| {
            for (ch, db) in step.levels {
                device.send(Shortcut::Volume(ch, db), cx);
            }
        });
        for run in step.completed {
            cx.emit(FadeCompleted(run));
        }
        cx.notify();
    }

    pub fn get(&self, ch: &Channel) -> Option<&Fade> {
        self.engine.get(ch)
    }

    pub fn group_progress(&self, group: &Group) -> Option<f32> {
        self.engine.group_progress(group)
    }

    pub fn count(&self) -> usize {
        self.engine.count()
    }

    /// Stops a channel where it is; the TriCaster keeps the last level sent.
    pub fn stop(&mut self, ch: &Channel, cx: &mut Context<Self>) {
        if self.engine.get(ch).is_some() {
            self.engine.stop(ch);
            cx.notify();
        }
    }

    pub fn stop_group(&mut self, group: &Group, cx: &mut Context<Self>) {
        self.engine.stop_group(group);
        cx.notify();
    }

    pub fn stop_all(&mut self, cx: &mut Context<Self>) {
        self.engine.stop_all();
        cx.notify();
    }
}
