//! The TriCaster's Sound player, docked under the mixer.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{
    library::LibraryButton,
    player::{ClipList, Progress, banks, modes, sends, totals},
    widgets::{Format, Key, ValueChanged, ValueField, caption, color, dot, warning},
};
use crate::{
    audio::{fade::Group, taper::fmt_db},
    model::{Hub, Settings},
    tricaster::{Player, PlayerCommand},
};

const PLAYER: Player = Player::Sound;

pub struct SoundPanel {
    hub: Hub,
    clips: Entity<ClipList>,
    library: Entity<LibraryButton>,
    seconds: Entity<ValueField>,
    up_db: Entity<ValueField>,
}

impl SoundPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        let s = hub.settings.read(cx).get().clone();
        let seconds = cx.new(|cx| {
            ValueField::new(
                "Fade time in seconds",
                s.sound_fade_seconds,
                Format::SECONDS,
                window,
                cx,
            )
        });
        let up_db = cx.new(|cx| {
            ValueField::new(
                "Level to fade up to, in dB",
                s.sound_up_db,
                Format::DB,
                window,
                cx,
            )
        });
        cx.subscribe(&seconds, |this, _, ValueChanged(v), cx| {
            this.edit(cx, |s| s.sound_fade_seconds = *v);
        })
        .detach();
        cx.subscribe(&up_db, |this, _, ValueChanged(v), cx| {
            this.edit(cx, |s| s.sound_up_db = *v)
        })
        .detach();
        cx.observe_in(&hub.settings, window, |this, settings, window, cx| {
            let s = settings.read(cx).get();
            let (seconds, db, on) = (s.sound_fade_seconds, s.sound_up_db, s.sound_fade);
            for (field, value) in [(&this.seconds, seconds), (&this.up_db, db)] {
                field.update(cx, |field, cx| {
                    field.sync(value, window, cx);
                    field.set_disabled(!on, cx);
                });
            }
            cx.notify();
        })
        .detach();
        cx.observe(&hub.media, |_, _, cx| cx.notify()).detach();
        cx.observe(&hub.device, |_, _, cx| cx.notify()).detach();
        cx.observe(&hub.fades, |_, _, cx| cx.notify()).detach();
        Self {
            clips: cx.new(|cx| ClipList::new(PLAYER, cx)),
            library: cx.new(|cx| LibraryButton::new(PLAYER, window, cx)),
            hub,
            seconds,
            up_db,
        }
    }

    fn edit(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        self.hub.settings.update(cx, |s, cx| s.edit(cx, change));
    }

    fn transport(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.hub.settings.read(cx).get();
        let (fades, seconds, up) = (
            settings.sound_fade,
            settings.sound_fade_seconds,
            settings.sound_up_db,
        );
        let sound = self.hub.sound.read(cx);
        let (playing, fading_out) = (sound.is_playing(cx), sound.is_fading_out(cx));
        let fade = self.hub.fades.read(cx).get(&PLAYER.channel());
        let progress = fade.filter(|f| f.group == Group::SoundPlayer).map(|f| f.progress);
        let level = self.hub.fades.read(cx).level(&PLAYER.channel(), cx);
        let muted = self.hub.device.read(cx).flag("sound_mute");
        let pausable = playing && !fading_out;
        let tip = match (fading_out, playing, fades) {
            (true, ..) => "Fading out · click to fade back up".into(),
            (_, true, true) => format!("Fade out over {seconds} s, then stop · Shift-click to stop now"),
            (_, true, false) => "Stop".into(),
            (_, false, true) => format!(
                "Play and fade up to {} dB over {seconds} s · Shift-click to play at the current level",
                fmt_db(up)
            ),
            (_, false, false) => "Play".into(),
        };
        let doing = match (progress.is_some(), fading_out) {
            (_, true) => "fading out",
            (true, false) => "fading up",
            (false, false) => "level",
        };
        let theme = cx.theme();
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(step_key(
                "back",
                "Previous clip",
                IconName::SkipBack,
                PlayerCommand::Back,
            ))
            .child(
                Key::new("play", if pausable { "Stop" } else { "Play" })
                    .icon(if pausable { IconName::Pause } else { IconName::Play }, 16.)
                    .h(px(34.))
                    .w(px(64.))
                    .tooltip(tip)
                    .lit(pausable, color::GREEN, color::WHITE)
                    .fading(progress)
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        let cut = event.modifiers().shift;
                        this.hub.sound.update(cx, |s, cx| s.toggle(cut, cx));
                    })),
            )
            .child(step_key(
                "forward",
                "Next clip",
                IconName::SkipForward,
                PlayerCommand::Forward,
            ))
            .child(
                Key::new("stop", "Stop now and go back to the start of the clip")
                    .icon(IconName::Square, 13.)
                    .size(px(34.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hub.sound.update(cx, |s, cx| s.stop_now(cx));
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .text_right()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(
                        div().flex().justify_end().gap_1().child(doing).child(
                            div()
                                .text_color(theme.foreground)
                                .child(level.map_or("—".into(), fmt_db)),
                        ),
                    )
                    .when(muted, |el| {
                        el.child(div().text_color(theme.danger).child("muted"))
                    }),
            )
    }
}

fn step_key(id: &'static str, name: &'static str, icon: IconName, command: PlayerCommand) -> Key {
    Key::new(id, name)
        .icon(icon, 15.)
        .size(px(34.))
        .on_click(sends(PLAYER, command))
}

impl Render for SoundPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let transport = self.transport(cx).into_any_element();
        let media = self.hub.media.read(cx);
        let playing = media.is_playing(PLAYER, cx);
        let clip = media.clips(PLAYER).get(media.current_clip(PLAYER));
        let name = clip.map_or("—".into(), |c| c.name.clone());
        let error = media.playlist_error.clone();
        let fades = self.hub.settings.read(cx).get().sound_fade;
        let theme = cx.theme();
        div()
            .flex()
            .size_full()
            .gap_3()
            .p_2()
            .bg(theme.group_box)
            .text_xs()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap_2()
                    .w(px(368.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().font_semibold().child("Sound player"))
                            .child(dot(if playing {
                                rgb(color::GREEN_BRIGHT).into()
                            } else {
                                theme.muted
                            }))
                            .child(div().flex_1())
                            .child(modes(PLAYER, cx)),
                    )
                    .child(transport)
                    .child(div().truncate().font_medium().child(name))
                    .child(Progress(PLAYER))
                    .child(
                        div()
                            .flex()
                            .mt_auto()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(11.))
                            .child(
                                Checkbox::new("fade")
                                    .xsmall()
                                    .label("Fade with play/stop")
                                    .checked(fades)
                                    .on_click(cx.listener(|this, on, _, cx| {
                                        this.edit(cx, |s| s.sound_fade = *on);
                                    })),
                            )
                            .child(div().w(px(48.)).child(self.seconds.clone()))
                            .child(caption("s to", cx))
                            .child(div().w(px(52.)).child(self.up_db.clone()))
                            .child(caption("dB", cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .flex_wrap()
                            .items_center()
                            .gap_x_2()
                            .min_h(px(30.))
                            .px_2()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(caption("Bank", cx))
                            .child(banks(PLAYER, cx))
                            .child(caption(totals(PLAYER, cx), cx))
                            .children(error.map(|e| warning("error", e).flex_1()))
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .ml_auto()
                                    .child(
                                        Button::new("reload")
                                            .icon(IconName::RefreshCw)
                                            .xsmall()
                                            .ghost()
                                            .tooltip("Reload this bank")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.hub.media.update(cx, |m, cx| m.refresh(cx));
                                            })),
                                    )
                                    .child(self.library.clone()),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(self.clips.clone())),
            )
    }
}
