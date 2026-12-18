use std::collections::{HashMap, HashSet};

use gpui_kit::*;

use crate::tricaster::{
    Channel, Connection, Endpoint, Event, Link, Shortcut, Status,
    connection::{describe, request},
    mixer::MixerLayout,
};

/// The connected TriCaster: link status, last known states and mixer channels.
#[derive(Default)]
pub struct Device {
    connection: Option<Connection>,
    states: HashMap<String, String>,
    link: Link,
    layout: MixerLayout,
    last_error: Option<String>,
    events: Option<Task<()>>,
    layout_read: Option<Task<()>>,
}

pub enum DeviceEvent {
    /// Now talking to a different address, or to none.
    Switched,
    /// Names of the states that changed.
    States(HashSet<String>),
    /// A dictionary other than the shortcut states changed.
    Dictionary(String),
}

impl EventEmitter<DeviceEvent> for Device {}

impl Device {
    /// Connects, replacing any current connection.
    pub fn connect(&mut self, address: &str, login: Option<(&str, &str)>, cx: &mut Context<Self>) {
        *self = Self::default();
        match Endpoint::new(address, login) {
            Err(err) => self.last_error = (!address.trim().is_empty()).then(|| describe(&err)),
            Ok(endpoint) => {
                let (connection, events) = Connection::open(endpoint);
                self.connection = Some(connection);
                self.events = Some(cx.spawn(async move |this, cx| {
                    while let Ok(event) = events.recv().await {
                        if this.update(cx, |this, cx| this.handle(event, cx)).is_err() {
                            return;
                        }
                    }
                }));
            }
        }
        cx.emit(DeviceEvent::Switched);
        cx.notify();
    }

    fn handle(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Link(link) => {
                let was_usable = self.is_usable();
                self.link = link;
                if link.status() == Status::Connected {
                    self.last_error = None;
                }
                if self.is_usable() && !was_usable {
                    self.read_layout(cx);
                }
            }
            Event::States(states) => {
                let changed: HashSet<String> = states
                    .into_iter()
                    .filter_map(|(name, value)| self.set_state(name, value))
                    .collect();
                if changed.is_empty() {
                    return;
                }
                cx.emit(DeviceEvent::States(changed));
            }
            Event::Changed(dictionary) => {
                if dictionary.contains("audiomixer") {
                    self.read_layout(cx);
                }
                cx.emit(DeviceEvent::Dictionary(dictionary));
            }
            Event::Error(error) => self.last_error = Some(error),
        }
        cx.notify();
    }

    fn read_layout(&mut self, cx: &mut Context<Self>) {
        let Some(endpoint) = self.endpoint() else {
            return;
        };
        self.layout_read = Some(cx.spawn(async move |this, cx| {
            let read = request(async move { MixerLayout::parse(&endpoint.dictionary("audiomixer").await?) });
            // On failure the list we have stays; the next change retries.
            if let Ok(layout) = read.await {
                let _ = this.update(cx, |this, cx| {
                    this.layout = layout;
                    cx.notify();
                });
            }
        }));
    }

    /// Returns the name if the value is new.
    fn set_state(&mut self, name: String, value: String) -> Option<String> {
        if self.states.get(&name) == Some(&value) {
            return None;
        }
        self.states.insert(name.clone(), value);
        Some(name)
    }

    /// Sends a shortcut. A value shows at once, before the TriCaster reports it.
    pub fn send(&mut self, shortcut: Shortcut, cx: &mut Context<Self>) {
        let Some(connection) = &self.connection else {
            return;
        };
        connection.send(&shortcut);
        let wire = shortcut.wire();
        if let Some(value) = wire.value
            && let Some(name) = self.set_state(wire.name, value.to_string())
        {
            cx.emit(DeviceEvent::States([name].into()));
            cx.notify();
        }
    }

    pub fn endpoint(&self) -> Option<Endpoint> {
        Some(self.connection.as_ref()?.endpoint().clone())
    }

    pub fn status(&self) -> Status {
        match self.connection {
            Some(_) => self.link.status(),
            None => Status::Idle,
        }
    }

    pub fn is_usable(&self) -> bool {
        matches!(self.status(), Status::Connected | Status::Degraded)
    }

    /// Whether shortcuts go over the WebSocket rather than HTTP.
    pub fn uses_socket(&self) -> bool {
        self.link.commands_open
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn layout(&self) -> &MixerLayout {
        &self.layout
    }

    /// State as the TriCaster reports it.
    pub fn state(&self, name: &str) -> Option<&str> {
        self.states.get(name).map(String::as_str)
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        let n: f64 = self.state(name)?.trim().parse().ok()?;
        n.is_finite().then_some(n)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.state(name) == Some("true")
    }

    pub fn volume(&self, ch: &Channel) -> Option<f64> {
        self.number(&format!("{ch}_volume"))
    }

    /// Name the operator gave a source, or `None` to use its default.
    pub fn source_name(&self, id: &str) -> Option<&str> {
        ["long_name", "short_name"]
            .iter()
            .filter_map(|kind| self.state(&format!("{id}_{kind}")))
            .map(str::trim)
            .find(|name| !name.is_empty())
    }
}
