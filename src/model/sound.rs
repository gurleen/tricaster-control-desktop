use std::time::Duration;

use gpui_kit::*;

use super::{Device, FadeCompleted, Fades, SettingsStore};
use crate::{
    audio::{
        fade::{Group, RunId, Target},
        taper::{FLOOR_DB, is_silent},
    },
    tricaster::{Channel, Player, PlayerCommand, Shortcut},
};

/// Below this, a fade-out doesn't replace the remembered "up" level.
const REMEMBER_ABOVE_DB: f64 = -60.;

/// Plays the TriCaster's Sound player with its mixer channel: play fades the
/// channel up from silence, stop fades it down and then stops the player.
pub struct SoundTransport {
    device: Entity<Device>,
    fades: Entity<Fades>,
    settings: Entity<SettingsStore>,
    channel: Channel,
    /// What to do once the fade-out with this id reaches the bottom.
    after_fade_out: Option<(RunId, Option<Playback>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Playback {
    Resume,
    Clip(usize),
    File(String),
}

impl SoundTransport {
    pub fn new(
        device: Entity<Device>,
        fades: Entity<Fades>,
        settings: Entity<SettingsStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.subscribe(&fades, |this, _, FadeCompleted(run), cx| {
            if this.after_fade_out.as_ref().is_some_and(|(r, _)| r == run)
                && let Some((_, next)) = this.after_fade_out.take()
            {
                this.stop_then(next, cx);
            }
        })
        .detach();
        Self {
            device,
            fades,
            settings,
            channel: Player::Sound.channel(),
            after_fade_out: None,
        }
    }

    pub fn is_playing(&self, cx: &App) -> bool {
        self.device.read(cx).flag("sound_play")
    }

    pub fn is_fading_out(&self, cx: &App) -> bool {
        let fades = self.fades.read(cx);
        fades.get(&self.channel).is_some_and(|f| is_silent(f.target))
    }

    /// Play or stop. `cut` skips the fade.
    pub fn toggle(&mut self, cut: bool, cx: &mut Context<Self>) {
        let cut = cut || !self.settings.read(cx).get().sound_fade;
        match (self.is_fading_out(cx), self.is_playing(cx)) {
            // Change of mind during a fade-out: bring it back up from here.
            (true, _) if cut => self.stop_fade(cx),
            (true, _) => self.fade_up(false, None, cx),
            (false, true) if cut => {
                self.stop_fade(cx);
                self.command(PlayerCommand::Stop, cx);
            }
            (false, true) => self.fade_out(None, cx),
            (false, false) if cut => self.start(Playback::Resume, cx),
            (false, false) => self.fade_up(true, Some(Playback::Resume), cx),
        }
    }

    /// Starts something, fading out whatever plays now first.
    pub fn play(&mut self, what: Playback, cut: bool, cx: &mut Context<Self>) {
        if cut || !self.settings.read(cx).get().sound_fade {
            self.stop_fade(cx);
            self.start(what, cx);
        } else if self.is_playing(cx) && !self.is_fading_out(cx) {
            self.fade_out(Some(what), cx);
        } else {
            self.fade_up(true, Some(what), cx);
        }
    }

    /// Stops at once and goes back to the start of the clip.
    pub fn stop_now(&mut self, cx: &mut Context<Self>) {
        self.stop_fade(cx);
        self.command(PlayerCommand::Stop, cx);
        self.command(PlayerCommand::Seek(0.), cx);
    }

    fn stop_fade(&mut self, cx: &mut Context<Self>) {
        self.after_fade_out = None;
        self.fades
            .update(cx, |f, cx| f.stop_group(&Group::SoundPlayer, cx));
    }

    fn fade_time(&self, cx: &App) -> Duration {
        let seconds = self.settings.read(cx).get().sound_fade_seconds;
        Duration::from_secs_f64(seconds.clamp(0., 120.))
    }

    fn fade_up(&mut self, from_silence: bool, start: Option<Playback>, cx: &mut Context<Self>) {
        self.after_fade_out = None;
        if self.device.read(cx).flag("sound_mute") {
            let unmute = Shortcut::Mute(self.channel.clone(), false);
            self.device.update(cx, |d, cx| d.send(unmute, cx));
        }
        let to = self.settings.read(cx).get().sound_up_db;
        let from = match self.fades.read(cx).level(&self.channel, cx) {
            Some(level) if !from_silence => level,
            _ => FLOOR_DB,
        };
        let (time, target) = (self.fade_time(cx), (self.channel.clone(), Target { from, to }));
        // The first step goes out before the play command, so nothing is heard
        // at the old level.
        self.fades.update(cx, |f, cx| {
            f.start_from(vec![target], time, Group::SoundPlayer, cx);
        });
        if let Some(what) = start {
            self.start(what, cx);
        }
    }

    fn fade_out(&mut self, next: Option<Playback>, cx: &mut Context<Self>) {
        let fades = self.fades.read(cx);
        let level = fades.level(&self.channel, cx);
        let fading = fades.get(&self.channel).is_some();
        if let Some(db) = level.filter(|db| !fading && *db > REMEMBER_ABOVE_DB) {
            self.settings.update(cx, |s, cx| {
                s.edit(cx, |s| s.sound_up_db = (db * 10.).round() / 10.)
            });
        }
        if level.is_none_or(is_silent) {
            self.stop_fade(cx);
            return self.stop_then(next, cx);
        }
        let (time, target) = (self.fade_time(cx), (self.channel.clone(), FLOOR_DB));
        let run = self
            .fades
            .update(cx, |f, cx| f.start([target], time, Group::SoundPlayer, cx));
        self.after_fade_out = Some((run, next));
    }

    fn stop_then(&mut self, next: Option<Playback>, cx: &mut Context<Self>) {
        self.command(PlayerCommand::Stop, cx);
        if next.is_some() {
            self.fade_up(true, next, cx);
        }
    }

    fn start(&mut self, what: Playback, cx: &mut Context<Self>) {
        match what {
            Playback::Resume => self.command(PlayerCommand::Play, cx),
            Playback::Clip(index) => {
                self.command(PlayerCommand::Cue(index), cx);
                self.command(PlayerCommand::Play, cx);
            }
            Playback::File(path) => self.command(PlayerCommand::PlayFile(path), cx),
        }
    }

    fn command(&mut self, command: PlayerCommand, cx: &mut Context<Self>) {
        self.device.update(cx, |device, cx| {
            device.send(Shortcut::Player(Player::Sound, command), cx);
        });
    }
}
