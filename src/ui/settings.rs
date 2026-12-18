//! Settings window: which TriCaster to control and how to log in.

use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, TitleBar,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder as _,
    *,
};

use super::{CloseWindow, Windows, focus_existing, main_window::status_color, widgets::dot};
use crate::model::Hub;

/// Where the password for an address is kept in the system keychain.
fn keychain_entry(address: &str) -> String {
    format!("tricaster-control://{}", address.trim())
}

/// Connects with the saved address and, if there is a username, its password.
pub fn connect_saved(cx: &mut App) {
    let hub = Hub::get(cx);
    let settings = hub.settings.read(cx).get();
    let (address, username) = (settings.address.clone(), settings.username.clone());
    if username.is_empty() {
        return hub.device.update(cx, |d, cx| d.connect(&address, None, cx));
    }
    let saved = cx.read_credentials(&keychain_entry(&address));
    cx.spawn(async move |cx| {
        let password = password(saved.await);
        cx.update(|cx| {
            hub.device
                .update(cx, |d, cx| d.connect(&address, Some((&username, &password)), cx));
        });
    })
    .detach();
}

fn password(read: Result<Option<(String, Vec<u8>)>>) -> String {
    let saved = read.ok().flatten();
    saved
        .and_then(|(_, bytes)| String::from_utf8(bytes).ok())
        .unwrap_or_default()
}

pub fn open(cx: &mut App) {
    if focus_existing(cx.global::<Windows>().settings, cx) {
        return;
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(460.), px(400.)), cx)),
        is_resizable: false,
        is_minimizable: false,
        ..TitleBar::window_options()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        window.set_window_title("Settings");
        cx.new(|cx| SettingsWindow::new(window, cx))
    });
    cx.spawn(async move |cx| {
        if let Ok((handle, _)) = opened.await {
            cx.update(|cx| cx.global_mut::<Windows>().settings = Some(handle));
        }
    })
    .detach();
}

struct SettingsWindow {
    hub: Hub,
    address: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    /// Why the password couldn't be saved.
    keychain_problem: Option<String>,
}

impl SettingsWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = Hub::get(cx);
        let settings = hub.settings.read(cx).get().clone();
        let mut field = |value: String, hint: &'static str, masked: bool| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(hint)
                    .masked(masked)
            });
            cx.subscribe_in(&input, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.connect(cx);
                }
            })
            .detach();
            input
        };
        let address = field(settings.address.clone(), "192.168.1.50", false);
        let username = field(settings.username.clone(), "Only if LivePanel asks for one", false);
        let secret = field(String::new(), "", true);
        address.update(cx, |input, cx| input.focus(window, cx));
        cx.observe(&hub.device, |_, _, cx| cx.notify()).detach();

        if !settings.username.is_empty() {
            let saved = cx.read_credentials(&keychain_entry(&settings.address));
            cx.spawn_in(window, async move |this, cx| {
                let saved = password(saved.await);
                let _ = this.update_in(cx, |this, window, cx| {
                    this.password
                        .update(cx, |input, cx| input.set_value(saved, window, cx));
                });
            })
            .detach();
        }
        Self {
            hub,
            address,
            username,
            password: secret,
            keychain_problem: None,
        }
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let (address, username) = (text(&self.address), text(&self.username));
        let password = self.password.read(cx).value().to_string();
        let login = (!username.is_empty()).then_some((username.as_str(), password.as_str()));
        self.hub.device.update(cx, |d, cx| d.connect(&address, login, cx));

        let entry = keychain_entry(&address);
        self.keychain_problem = None;
        if login.is_some() {
            let save = cx.write_credentials(&entry, &username, password.as_bytes());
            cx.spawn(async move |this, cx| {
                if let Err(err) = save.await {
                    let _ = this.update(cx, |this, cx| {
                        this.keychain_problem = Some(format!("The password was not saved: {err}"));
                        cx.notify();
                    });
                }
            })
            .detach();
        } else if !self.hub.settings.read(cx).get().username.is_empty() {
            cx.delete_credentials(&entry).detach();
        }
        self.hub.settings.update(cx, |s, cx| {
            s.edit(cx, |s| (s.address, s.username) = (address, username));
        });
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let device = self.hub.device.read(cx);
        let status = device.status();
        let via = if device.uses_socket() {
            "WebSocket"
        } else {
            "HTTP (WebSocket unavailable)"
        };
        let usable = device.is_usable();
        let error = self
            .keychain_problem
            .clone()
            .or(device.last_error().map(str::to_string));
        let theme = cx.theme();
        let row = |label: &'static str, content: AnyElement| {
            div()
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(84.))
                        .pt(px(3.))
                        .text_right()
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(content))
        };
        let field = |input: &Entity<InputState>, name: &'static str| {
            Input::new(input).small().aria_label(name).into_any_element()
        };
        let value = |content: Div| content.pt(px(3.)).into_any_element();
        div()
            .id("settings")
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_sm()
            .child(
                TitleBar::new().child(
                    div()
                        .flex_1()
                        .pr(px(80.))
                        .text_center()
                        .font_semibold()
                        .child("Settings"),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .child(row("Address", field(&self.address, "Address")))
                    .child(row("Username", field(&self.username, "Username")))
                    .child(row("Password", field(&self.password, "Password")))
                    .child(row(
                        "",
                        Button::new("connect")
                            .label("Connect")
                            .small()
                            .primary()
                            .disabled(self.address.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.connect(cx)))
                            .into_any_element(),
                    ))
                    .child(div().h(px(1.)).my_1().bg(theme.border))
                    .child(row(
                        "Status",
                        value(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(dot(status_color(status, cx)))
                                .child(status.label()),
                        ),
                    ))
                    .when(usable, |el| el.child(row("Sending via", value(div().child(via)))))
                    .children(
                        error.map(|error| {
                            row("Last error", value(div().text_color(theme.danger).child(error)))
                        }),
                    ),
            )
    }
}
