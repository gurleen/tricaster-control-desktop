//! The main window: title bar with page tabs, the page, and a status bar.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Sizable as _, StyledExt as _, TitleBar,
        button::{Button, ButtonVariants as _},
        status_bar::StatusBar,
        tab::{Tab, TabBar},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{
    CloseWindow, OpenSettings,
    audio::AudioPage,
    ddr::DdrPage,
    macros::MacrosPage,
    multiview::Multiview,
    widgets::{color, dot, warning},
};
use crate::{
    model::{Hub, Page, WindowPlace},
    tricaster::Status,
};

const PAGES: [(Page, &str); 4] = [
    (Page::Audio, "Audio"),
    (Page::Ddr, "DDR"),
    (Page::Multiview, "Multiview"),
    (Page::Macros, "Macros"),
];

pub struct MainWindow {
    hub: Hub,
    content: Content,
    visible: bool,
    focus: FocusHandle,
    macros_shown: Option<usize>,
}

/// The page on screen. Leaving a page drops it, which closes its feeds.
enum Content {
    Audio(Entity<AudioPage>),
    Ddr(Entity<DdrPage>),
    Multiview(Entity<Multiview>),
    Macros(Entity<MacrosPage>),
}

impl Content {
    fn new(page: Page, window: &mut Window, cx: &mut App) -> Self {
        match page {
            Page::Audio => Self::Audio(cx.new(|cx| AudioPage::new(window, cx))),
            Page::Ddr => Self::Ddr(cx.new(|cx| DdrPage::new(window, cx))),
            Page::Multiview => Self::Multiview(cx.new(|cx| Multiview::new(false, cx))),
            Page::Macros => Self::Macros(cx.new(|cx| MacrosPage::new(window, cx))),
        }
    }

    fn page(&self) -> Page {
        match self {
            Self::Audio(_) => Page::Audio,
            Self::Ddr(_) => Page::Ddr,
            Self::Multiview(_) => Page::Multiview,
            Self::Macros(_) => Page::Macros,
        }
    }
}

/// The driver's windows count as hidden, yet still need their feeds.
pub fn counts_as_visible(window: &Window) -> bool {
    cfg!(feature = "driver") || window.is_visible()
}

impl MainWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        cx.observe_in(&hub.settings, window, |this, _, window, cx| this.sync(window, cx))
            .detach();
        cx.observe(&hub.device, |_, _, cx| cx.notify()).detach();
        cx.observe(&hub.fades, |_, _, cx| cx.notify()).detach();
        cx.observe(&hub.macros, |this, runner, cx| {
            // Only a change in how many play shows in the status bar.
            let count = runner.read(cx).count();
            if this.macros_shown.replace(count) != Some(count) {
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_bounds(window, |this, window, cx| {
            this.remember_place(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe_window_visibility(window, |this, _, window, cx| {
            this.visible = counts_as_visible(window);
            this.sync(window, cx);
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let page = hub.settings.read(cx).get().page;
        let mut this = Self {
            hub,
            content: Content::new(page, window, cx),
            visible: counts_as_visible(window),
            focus,
            macros_shown: None,
        };
        this.sync(window, cx);
        this
    }

    /// Shows the chosen page and follows only what is on screen.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.hub.settings.read(cx).get();
        let (page, sound) = (settings.page, settings.show_sound);
        if self.content.page() != page {
            self.content = Content::new(page, window, cx);
            window.focus(&self.focus, cx);
        }
        let visible = self.visible;
        let meters = visible && matches!(page, Page::Audio | Page::Ddr);
        // Unlike the meters, media is followed while hidden, so that the
        // playlists are current when the window comes back.
        let media = page == Page::Ddr || (page == Page::Audio && sound);
        self.hub.meters.update(cx, |m, cx| m.set_wanted(meters, cx));
        self.hub.media.update(cx, |m, cx| m.set_wanted(media, cx));
        match &self.content {
            Content::Audio(_) | Content::Macros(_) => {}
            Content::Ddr(page) => page.update(cx, |p, cx| p.set_paused(!visible, cx)),
            Content::Multiview(page) => page.update(cx, |p, cx| p.set_paused(!visible, cx)),
        }
        cx.notify();
    }

    fn remember_place(&self, window: &Window, cx: &mut Context<Self>) {
        // Full-screen sizes aren't worth coming back to.
        let WindowBounds::Windowed(bounds) = window.window_bounds() else {
            return;
        };
        let place = WindowPlace {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
        };
        self.hub
            .settings
            .update(cx, |s, cx| s.edit(cx, |s| s.window = Some(place)));
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.content.page();
        let status = self.hub.device.read(cx).status();
        let theme = cx.theme();
        TitleBar::new()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap_4()
                    .child(div().text_sm().font_semibold().child("TriCaster"))
                    .child(
                        TabBar::new("pages")
                            .segmented()
                            .xsmall()
                            .selected_index(PAGES.iter().position(|(p, _)| *p == page).unwrap_or(0))
                            .children(PAGES.map(|(_, label)| Tab::new().label(label).px_2()))
                            .on_click(cx.listener(|this, index: &usize, _, cx| {
                                let page = PAGES[*index].0;
                                this.hub
                                    .settings
                                    .update(cx, |s, cx| s.edit(cx, |s| s.page = page));
                            })),
                    ),
            )
            .child(
                div().pr_2().child(
                    Button::new("connection")
                        .xsmall()
                        .ghost()
                        .tooltip("Connection settings")
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(dot(status_color(status, cx)))
                                .text_color(theme.foreground)
                                .child(status.label()),
                        )
                        .on_click(|_, _, cx| cx.dispatch_action(&OpenSettings)),
                ),
            )
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let device = self.hub.device.read(cx);
        let via = if device.uses_socket() { "WebSocket" } else { "HTTP" };
        let place = match (device.endpoint(), device.is_usable()) {
            (Some(endpoint), true) => format!("{} via {via}", endpoint.host()),
            (Some(endpoint), false) => endpoint.host(),
            (None, _) => "No TriCaster address set".into(),
        };
        let problem = self
            .hub
            .settings
            .read(cx)
            .problem
            .clone()
            .or_else(|| device.last_error().map(str::to_string));
        let fades = self.hub.fades.read(cx).count();
        let macros = self.hub.macros.read(cx).count();
        StatusBar::new()
            .h(px(26.))
            .flex_shrink_0()
            .left(div().id("place").flex_shrink_0().child(place).when(
                device.is_usable() && !device.uses_socket(),
                |el| {
                    el.tooltip(|window, cx| {
                        let text = "The TriCaster's WebSocket is unavailable, so commands go over HTTP";
                        Tooltip::new(text).build(window, cx)
                    })
                },
            ))
            .children(problem.map(|problem| warning("problem", problem)))
            .right(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .when(macros > 0, |el| {
                        el.child(dot(rgb(color::GREEN_BRIGHT)))
                            .child(format!(
                                "{macros} {}",
                                if macros == 1 {
                                    "macro playing"
                                } else {
                                    "macros playing"
                                }
                            ))
                            .child(
                                Button::new("stop-macros")
                                    .icon(IconName::Square)
                                    .label("Stop")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.hub.macros.update(cx, |m, cx| m.stop_all(cx));
                                    })),
                            )
                    })
                    .when(fades > 0, |el| {
                        el.child(dot(rgb(color::VIOLET)))
                            .child(format!(
                                "{fades} {}",
                                if fades == 1 {
                                    "fade running"
                                } else {
                                    "fades running"
                                }
                            ))
                            .child(
                                Button::new("stop-fades")
                                    .icon(IconName::Square)
                                    .label("Stop")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.hub.fades.update(cx, |f, cx| f.stop_all(cx));
                                    })),
                            )
                    }),
            )
    }
}

pub fn status_color(status: Status, cx: &App) -> Hsla {
    match status {
        Status::Idle => cx.theme().muted_foreground,
        Status::Connecting | Status::Degraded => rgb(color::AMBER).into(),
        Status::Connected => rgb(color::GREEN_BRIGHT).into(),
        Status::Offline => rgb(color::RED).into(),
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Full screen on the multiview page is just the pictures.
        let bare = window.is_fullscreen() && self.content.page() == Page::Multiview;
        let page: AnyElement = match &self.content {
            Content::Audio(page) => page.clone().into_any_element(),
            Content::Ddr(page) => page.clone().into_any_element(),
            Content::Macros(page) => page.clone().into_any_element(),
            Content::Multiview(page) => {
                page.update(cx, |page, cx| page.set_bare(bare, cx));
                page.clone().into_any_element()
            }
        };
        div()
            .id("main")
            .track_focus(&self.focus)
            .on_action(|_: &CloseWindow, _, cx| cx.quit())
            .when(bare, |el| {
                el.on_key_down(|event, window, _| {
                    if event.keystroke.key == "escape" {
                        window.toggle_fullscreen();
                    }
                })
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .when(!bare, |el| el.child(self.title_bar(cx)))
            .child(div().flex_1().min_h_0().child(page))
            .when(!bare, |el| el.child(self.status_bar(cx)))
    }
}
