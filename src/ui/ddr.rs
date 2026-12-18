//! DDR page: the TriCaster's four video players side by side.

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
    meter::Meter,
    player::{ClipList, Progress, banks, modes, send, sends, totals},
    widgets::{Key, caption, color, divider, dot, rate_picker, stepper, toolbar, warning},
};
use crate::{
    model::{Hub, MAX_BANKS, Picture, Preview, Settings},
    tricaster::{Player, PlayerCommand, video::Request},
};

pub struct DdrPage {
    hub: Hub,
    columns: Vec<Entity<DdrColumn>>,
}

impl DdrPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe(&hub.settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&hub.media, |_, _, cx| cx.notify()).detach();
        Self {
            hub,
            columns: Player::DDRS
                .map(|player| cx.new(|cx| DdrColumn::new(player, window, cx)))
                .to_vec(),
        }
    }

    /// Stops the pictures while nobody can see them.
    pub fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        for column in &self.columns {
            column.update(cx, |column, cx| {
                column.paused = paused;
                column.sync_preview(cx);
            });
        }
    }

    fn edit(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        self.hub.settings.update(cx, |s, cx| s.edit(cx, change));
    }
}

/// Stops every DDR.
pub fn stop_all(cx: &mut App) {
    for player in Player::DDRS {
        send(player, PlayerCommand::Stop, cx);
    }
}

impl Render for DdrPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.hub.settings.read(cx).get();
        let (count, fps, thumbnails) = (
            settings.bank_count,
            settings.ddr_preview_fps,
            settings.ddr_thumbnails,
        );
        let error = self.hub.media.read(cx).playlist_error.clone();
        let (page, page2) = (cx.weak_entity(), cx.weak_entity());
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                toolbar(cx)
                    .child(caption("Banks shown", cx))
                    .child(stepper(
                        "bank-count",
                        "banks",
                        count.to_string(),
                        (count > 1, count < MAX_BANKS),
                        move |up, _, cx| {
                            let n = if up { count + 1 } else { count - 1 };
                            let _ = page.update(cx, |p, cx| p.edit(cx, |s| s.bank_count = n));
                        },
                    ))
                    .child(divider(cx))
                    .child(caption("Preview", cx))
                    .child(rate_picker("preview-rate", fps, move |fps, _, cx| {
                        let _ = page2.update(cx, |p, cx| p.edit(cx, |s| s.ddr_preview_fps = fps));
                    }))
                    .child(divider(cx))
                    .child(
                        Checkbox::new("thumbnails")
                            .xsmall()
                            .label("Thumbnails")
                            .checked(thumbnails)
                            .on_click(cx.listener(|this, on, _, cx| {
                                this.edit(cx, |s| s.ddr_thumbnails = *on);
                            })),
                    )
                    .children(error.map(|e| warning("playlist-error", e)))
                    .child(div().flex_1())
                    .child(
                        Button::new("stop-all")
                            .icon(IconName::Square)
                            .label("Stop all DDRs")
                            .xsmall()
                            .ghost()
                            .on_click(|_, _, cx| stop_all(cx)),
                    ),
            )
            .child(
                div()
                    .id("columns")
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .p_2()
                    .overflow_x_scroll()
                    .children(
                        self.columns
                            .iter()
                            .map(|column| div().flex_1().min_w(px(236.)).h_full().child(column.clone())),
                    ),
            )
    }
}

struct DdrColumn {
    hub: Hub,
    player: Player,
    preview: Option<Entity<Preview>>,
    paused: bool,
    tall_meter: Entity<Meter>,
    flat_meter: Entity<Meter>,
    clips: Entity<ClipList>,
    library: Entity<LibraryButton>,
}

impl DdrColumn {
    fn new(player: Player, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe(&hub.settings, |this, _, cx| this.sync_preview(cx))
            .detach();
        cx.observe(&hub.device, |this, _, cx| this.sync_preview(cx))
            .detach();
        cx.observe(&hub.media, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            player,
            preview: None,
            paused: false,
            tall_meter: cx.new(|cx| Meter::new(player.channel(), Axis::Vertical, cx)),
            flat_meter: cx.new(|cx| Meter::new(player.channel(), Axis::Horizontal, cx)),
            clips: cx.new(|cx| ClipList::new(player, cx)),
            library: cx.new(|cx| LibraryButton::new(player, window, cx)),
            hub,
        };
        this.sync_preview(cx);
        this
    }

    fn sync_preview(&mut self, cx: &mut Context<Self>) {
        let settings = self.hub.settings.read(cx).get();
        let (fps, thumbnails) = (settings.ddr_preview_fps, settings.ddr_thumbnails);
        let endpoint = self.hub.device.read(cx).endpoint();
        let request = (fps > 0 && !self.paused).then(|| Request {
            source: self.player.id().into(),
            fps,
            size: (320, 180),
        });
        let before = self.preview.as_ref().map(Entity::entity_id);
        Preview::sync(&mut self.preview, endpoint, request, cx);
        if let Some(preview) = self.preview.as_ref().filter(|p| Some(p.entity_id()) != before) {
            cx.observe(preview, |_, _, cx| cx.notify()).detach();
        }
        self.clips
            .update(cx, |clips, cx| clips.set_thumbnails(thumbnails, cx));
        cx.notify();
    }

    fn name(&self, cx: &App) -> String {
        let given = self.hub.device.read(cx).state(&format!("{}_name", self.player));
        given
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .or_else(|| self.hub.media.read(cx).playlist(self.player)?.name.clone())
            .unwrap_or_else(|| self.player.channel().default_label())
    }

    /// The live picture with its meter, or just the meter when previews are off.
    fn picture(&self, playing: bool, cx: &App) -> Div {
        let fps = self.hub.settings.read(cx).get().ddr_preview_fps;
        if fps == 0 {
            return div().h(px(9.)).child(self.flat_meter.clone());
        }
        let preview = self.preview.as_ref().map(|p| p.read(cx));
        let state = preview.map_or(Picture::Connecting, |p| p.picture);
        let badge = if state == Picture::Stills {
            "STILLS".into()
        } else {
            format!("{fps} FPS")
        };
        div()
            .relative()
            .w_full()
            .aspect_ratio(16. / 9.)
            .rounded(px(4.))
            .overflow_hidden()
            .bg(black())
            .child(video(preview, cx))
            .child(
                div()
                    .absolute()
                    .top_1()
                    .left_1()
                    .px_1()
                    .rounded(px(3.))
                    .text_size(px(9.))
                    .font_semibold()
                    .text_color(white())
                    .bg(if playing {
                        rgb(color::GREEN).into()
                    } else {
                        black().opacity(0.6)
                    })
                    .child(badge),
            )
            .child(
                div()
                    .absolute()
                    .top_1()
                    .bottom_1()
                    .right_1()
                    .w(px(13.))
                    .child(self.tall_meter.clone()),
            )
    }

    fn transport(&self, playing: bool) -> impl IntoElement {
        let player = self.player;
        let step = |id: &'static str, name: &'static str, icon, command| {
            Key::new(id, name)
                .icon(icon, 15.)
                .size(px(34.))
                .on_click(sends(player, command))
        };
        div()
            .flex()
            .gap_1()
            .child(step(
                "back",
                "Previous clip",
                IconName::SkipBack,
                PlayerCommand::Back,
            ))
            .child(
                Key::new("play", if playing { "Pause" } else { "Play" })
                    .icon(if playing { IconName::Pause } else { IconName::Play }, 16.)
                    .h(px(34.))
                    .flex_1()
                    .lit(playing, color::GREEN, color::WHITE)
                    .on_click(sends(
                        player,
                        if playing {
                            PlayerCommand::Stop
                        } else {
                            PlayerCommand::Play
                        },
                    )),
            )
            .child(step(
                "forward",
                "Next clip",
                IconName::SkipForward,
                PlayerCommand::Forward,
            ))
            .child(
                Key::new("stop", "Stop and go back to the start of the clip")
                    .icon(IconName::Square, 13.)
                    .size(px(34.))
                    .on_click(move |_, _, cx| {
                        send(player, PlayerCommand::Stop, cx);
                        send(player, PlayerCommand::Seek(0.), cx);
                    }),
            )
    }
}

/// A preview's picture, or words saying why there is none.
pub fn video(preview: Option<&Preview>, cx: &App) -> AnyElement {
    match preview.and_then(|p| p.image.clone()) {
        Some(image) => img(image)
            .size_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        None => div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .text_size(px(11.))
            .text_color(cx.theme().muted_foreground)
            .child(match preview.map(|p| p.picture) {
                Some(Picture::Failed) => "No picture",
                Some(_) => "Connecting…",
                None => "Preview off",
            })
            .into_any_element(),
    }
}

impl Render for DdrColumn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player;
        let name = self.name(cx);
        let media = self.hub.media.read(cx);
        let playing = media.is_playing(player, cx);
        let speed = media.timecode(player).map_or(1., |t| t.speed);
        let clips = media.clips(player);
        let current = media.current_clip(player);
        let clip = clips.get(current);
        let place = clip.map_or("No clip".into(), |_| {
            format!("Clip {} of {}", current + 1, clips.len())
        });
        let clip_name = clip.map_or("—".into(), |c| c.name.clone());
        let bank = media.bank(player);
        let picture = self.picture(playing, cx);
        let theme = cx.theme();
        let section = || {
            div()
                .flex()
                .flex_shrink_0()
                .border_b_1()
                .border_color(theme.border)
                .px_2()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(theme.radius)
            .border_1()
            .border_color(if playing {
                rgb(color::GREEN).opacity(0.7).into()
            } else {
                theme.border
            })
            .bg(theme.group_box)
            .overflow_hidden()
            .child(
                section()
                    .flex_col()
                    .gap_1p5()
                    .py_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().min_w_0().truncate().text_sm().font_semibold().child(name))
                            .child(dot(if playing {
                                rgb(color::GREEN_BRIGHT).into()
                            } else {
                                theme.muted
                            }))
                            .when(speed != 1., |el| {
                                el.child(div().flex_1()).child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(color::AMBER))
                                        .child(format!("{}% speed", (speed * 1000.).round() / 10.)),
                                )
                            }),
                    )
                    .child(banks(player, cx)),
            )
            .child(
                section()
                    .flex_col()
                    .gap_2()
                    .py_2()
                    .child(picture)
                    .child(
                        div()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child(place),
                            )
                            .child(div().truncate().text_xs().font_medium().child(clip_name)),
                    )
                    .child(Progress(player))
                    .child(self.transport(playing))
                    .child(modes(player, cx)),
            )
            .child(
                section()
                    .items_center()
                    .gap_1()
                    .h(px(32.))
                    .text_size(px(11.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_medium()
                            .child(format!("Bank {}", bank + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(totals(player, cx)),
                    )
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
            )
            .child(div().flex_1().min_h_0().child(self.clips.clone()))
    }
}
