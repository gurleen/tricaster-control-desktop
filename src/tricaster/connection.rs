//! Connection to a TriCaster.
//!
//! Sending: shortcuts go over the `/v1/shortcut_notifications` WebSocket. If
//! that socket isn't open, or the shortcut carries dictionary entries, they go
//! over HTTP (`/v1/shortcut`).
//!
//! State: `/v1/change_notifications` says which dictionary changed, then
//! `shortcut_states` is re-read. Without that socket it is polled.
//!
//! Network work runs on one tokio runtime. The UI thread gets [`Event`]s.

use std::{
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::Context as _;
use futures_util::{SinkExt as _, StreamExt as _};
use reqwest::header::{AUTHORIZATION, HeaderValue};
use tokio::{
    net::TcpStream,
    runtime::Runtime,
    sync::{Notify, mpsc},
    task::{AbortHandle, JoinSet},
    time::{Instant, interval, sleep, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest as _},
};
use url::Url;

use super::{Shortcut, shortcut::Wire, xml};

pub const SHORTCUTS_PATH: &str = "/v1/shortcut_notifications";
pub const CHANGES_PATH: &str = "/v1/change_notifications";

const POLL: Duration = Duration::from_secs(1);
const KEEP_ALIVE: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const SEND_TIMEOUT: Duration = Duration::from_secs(3);
const RETRY_MIN: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(10);

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("tricaster-io")
        .enable_all()
        .build()
        .expect("cannot start the network runtime")
});

/// Aborts its task when dropped.
pub struct TaskGuard(AbortHandle);

impl Drop for TaskGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub fn spawn(task: impl Future<Output = ()> + Send + 'static) -> TaskGuard {
    TaskGuard(RUNTIME.spawn(task).abort_handle())
}

/// Runs a request on the network runtime and waits for it from any executor.
/// Dropping the returned future cancels the request.
pub async fn request<T: Send + 'static>(
    task: impl Future<Output = anyhow::Result<T>> + Send + 'static,
) -> anyhow::Result<T> {
    let handle = RUNTIME.spawn(task);
    let _guard = TaskGuard(handle.abort_handle());
    handle.await?
}

/// Delay before the next connection attempt; doubles up to ten seconds.
pub struct Backoff(Duration);

impl Default for Backoff {
    fn default() -> Self {
        Self(RETRY_MIN)
    }
}

impl Backoff {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub async fn wait(&mut self) {
        sleep(self.0).await;
        self.0 = (self.0 * 2).min(RETRY_MAX);
    }
}

// ---- endpoint ---------------------------------------------------------------

/// Address and login of a TriCaster's API.
#[derive(Clone, Debug)]
pub struct Endpoint {
    base: Url,
    auth: Option<HeaderValue>,
    http: reqwest::Client,
}

impl Endpoint {
    /// `address` can leave out `http://`, as in "192.168.1.50".
    pub fn new(address: &str, login: Option<(&str, &str)>) -> anyhow::Result<Self> {
        let address = address.trim();
        anyhow::ensure!(!address.is_empty(), "No TriCaster address set");
        let full = if address.contains("://") {
            address.to_string()
        } else {
            format!("http://{address}")
        };
        let base = Url::parse(&full).context("That isn't a valid address")?;
        anyhow::ensure!(
            matches!(base.scheme(), "http" | "https") && base.has_host(),
            "The address must start with http:// or https://"
        );
        let mut http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(HTTP_TIMEOUT)
            // The TriCaster is on the show network, never behind a system proxy.
            .no_proxy();
        let auth = login
            .map(|(user, password)| basic_auth(user, password))
            .transpose()?;
        if let Some(auth) = &auth {
            http = http.default_headers([(AUTHORIZATION, auth.clone())].into_iter().collect());
        }
        Ok(Self {
            base,
            auth,
            http: http.build()?,
        })
    }

    /// Host and port, for display.
    pub fn host(&self) -> String {
        let host = self.base.host_str().unwrap_or_default();
        match self.base.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        }
    }

    fn url(&self, path: &str, query: &str) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!("{}{path}", self.base.path().trim_end_matches('/')));
        url.set_query((!query.is_empty()).then_some(query));
        url
    }

    async fn get(&self, path: &str, query: &str) -> anyhow::Result<reqwest::Response> {
        let res = self.http.get(self.url(path, query)).send().await?;
        Ok(res.error_for_status()?)
    }

    pub async fn bytes(&self, path: &str, params: &[(&str, &str)]) -> anyhow::Result<Vec<u8>> {
        let query = encode(params);
        Ok(self.get(path, &query).await?.bytes().await?.to_vec())
    }

    /// Reads `/v1/dictionary?key=…` as XML text.
    pub async fn dictionary(&self, key: &str) -> anyhow::Result<String> {
        let res = self.get("/v1/dictionary", &encode(&[("key", key)])).await?;
        res.text().await.with_context(|| format!("Reading {key}"))
    }

    pub async fn socket(&self, path: &str, params: &[(&str, &str)]) -> anyhow::Result<Socket> {
        let mut url = self.url(path, &encode(params));
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme)
            .map_err(|()| anyhow::anyhow!("bad WebSocket address"))?;
        let mut request = url.as_str().into_client_request()?;
        if let Some(auth) = &self.auth {
            request.headers_mut().insert(AUTHORIZATION, auth.clone());
        }
        let connect = tokio_tungstenite::connect_async(request);
        let (socket, _) = timeout(CONNECT_TIMEOUT, connect).await.context("Timed out")??;
        Ok(socket)
    }

    async fn send(&self, wire: &Wire) -> anyhow::Result<()> {
        let request = if wire.entries.is_empty() {
            self.http.get(self.url("/v1/shortcut", &wire.query()))
        } else {
            self.http.post(self.url("/v1/shortcut", "")).body(wire.xml())
        };
        request.timeout(SEND_TIMEOUT).send().await?.error_for_status()?;
        Ok(())
    }
}

fn encode(params: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params)
        .finish()
}

fn basic_auth(user: &str, password: &str) -> anyhow::Result<HeaderValue> {
    // reqwest has the encoder; build a throwaway request to use it.
    let request = reqwest::Client::new()
        .get("http://localhost")
        .basic_auth(user, Some(password))
        .build()?;
    Ok(request.headers()[AUTHORIZATION].clone())
}

/// The innermost cause, which is the part that says what went wrong.
pub fn describe(err: &anyhow::Error) -> String {
    err.root_cause().to_string()
}

// ---- link state -------------------------------------------------------------

/// What is working right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub commands_open: bool,
    pub changes_open: bool,
    /// Result of the last state read; `None` before the first one finishes.
    pub reading: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Connecting,
    Connected,
    /// Usable, but with at least one socket down.
    Degraded,
    Offline,
}

impl Link {
    pub fn status(self) -> Status {
        match (self.commands_open, self.changes_open, self.reading) {
            (true, true, _) => Status::Connected,
            (true, _, _) | (_, true, _) | (.., Some(true)) => Status::Degraded,
            (.., Some(false)) => Status::Offline,
            (.., None) => Status::Connecting,
        }
    }
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Not set up",
            Self::Connecting => "Connecting",
            Self::Connected => "Connected",
            Self::Degraded => "Degraded",
            Self::Offline => "Offline",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Link(Link),
    States(Vec<(String, String)>),
    /// A dictionary other than the shortcut states changed.
    Changed(String),
    Error(String),
}

// ---- connection -------------------------------------------------------------

/// A running connection. Dropping it closes everything.
pub struct Connection {
    shared: Arc<Shared>,
    socket: mpsc::UnboundedSender<String>,
    http: mpsc::UnboundedSender<Wire>,
    _task: TaskGuard,
}

struct Shared {
    endpoint: Endpoint,
    events: async_channel::Sender<Event>,
    link: std::sync::Mutex<Link>,
    commands_open: AtomicBool,
    /// Plain shortcuts waiting to go over HTTP. While there are any, new ones
    /// queue behind them so an old fader level can't land after a newer one.
    http_waiting: AtomicUsize,
    read_states: Notify,
}

impl Connection {
    pub fn open(endpoint: Endpoint) -> (Self, async_channel::Receiver<Event>) {
        let (events, rx) = async_channel::unbounded();
        let (socket, socket_rx) = mpsc::unbounded_channel();
        let (http, http_rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            endpoint,
            events,
            link: Default::default(),
            commands_open: AtomicBool::new(false),
            http_waiting: AtomicUsize::new(0),
            read_states: Notify::new(),
        });
        let s = shared.clone();
        let task = spawn(async move {
            // Dropping the set aborts the tasks in it.
            let mut tasks = JoinSet::new();
            tasks.spawn(commands(s.clone(), socket_rx));
            tasks.spawn(changes(s.clone()));
            tasks.spawn(states(s.clone()));
            tasks.spawn(http_sender(s, http_rx));
            tasks.join_all().await;
        });
        let connection = Self {
            shared,
            socket,
            http,
            _task: task,
        };
        (connection, rx)
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.shared.endpoint
    }

    pub fn send(&self, shortcut: &Shortcut) {
        let wire = shortcut.wire();
        let plain = wire.entries.is_empty();
        let s = &self.shared;
        if plain && s.commands_open.load(Ordering::Acquire) && s.http_waiting.load(Ordering::Acquire) == 0 {
            let _ = self.socket.send(wire.query());
            return;
        }
        if plain {
            s.http_waiting.fetch_add(1, Ordering::AcqRel);
        }
        let _ = self.http.send(wire);
    }
}

impl Shared {
    fn emit(&self, event: Event) {
        let _ = self.events.try_send(event);
    }

    fn error(&self, what: &str, err: &anyhow::Error) {
        self.emit(Event::Error(format!("{what}: {}", describe(err))));
    }

    fn update_link(&self, change: impl FnOnce(&mut Link)) {
        let mut link = self.link.lock().unwrap();
        let before = *link;
        change(&mut link);
        if *link != before {
            self.commands_open.store(link.commands_open, Ordering::Release);
            self.emit(Event::Link(*link));
        }
    }

    fn changes_open(&self) -> bool {
        self.link.lock().unwrap().changes_open
    }

    fn handle_message(&self, message: Message) {
        let Message::Text(text) = message else {
            return;
        };
        let text = text.trim();
        if text.contains("<shortcut_state") {
            match parse_states(text) {
                Ok(states) => self.emit(Event::States(states)),
                Err(_) => self.read_states.notify_one(),
            }
        } else if text.starts_with("shortcut_state") {
            self.read_states.notify_one();
        } else if !text.is_empty() {
            self.emit(Event::Changed(text.to_string()));
        }
    }
}

fn parse_states(text: &str) -> anyhow::Result<Vec<(String, String)>> {
    let doc = xml::parse(text)?;
    Ok(xml::all(doc.root(), "shortcut_state")
        .filter_map(|n| {
            let value = n.attribute("value").unwrap_or_default();
            Some((n.attribute("name")?.to_string(), value.to_string()))
        })
        .collect())
}

async fn commands(s: Arc<Shared>, mut outgoing: mpsc::UnboundedReceiver<String>) {
    let mut backoff = Backoff::default();
    loop {
        match s.endpoint.socket(SHORTCUTS_PATH, &[]).await {
            Err(err) => s.error("Command socket", &err),
            Ok(mut ws) => {
                backoff.reset();
                // Whatever was queued for the old socket is out of date.
                while outgoing.try_recv().is_ok() {}
                s.update_link(|l| l.commands_open = true);
                s.read_states.notify_one();
                loop {
                    tokio::select! {
                        text = outgoing.recv() => {
                            let Some(text) = text else { return };
                            if ws.send(Message::text(text)).await.is_err() { break }
                        }
                        message = ws.next() => match message {
                            Some(Ok(m)) => s.handle_message(m),
                            _ => break,
                        }
                    }
                }
                s.update_link(|l| l.commands_open = false);
            }
        }
        backoff.wait().await;
    }
}

async fn changes(s: Arc<Shared>) {
    let mut backoff = Backoff::default();
    loop {
        match s.endpoint.socket(CHANGES_PATH, &[]).await {
            Err(err) => s.error("Change socket", &err),
            Ok(mut ws) => {
                backoff.reset();
                s.update_link(|l| l.changes_open = true);
                s.read_states.notify_one();
                let mut keep_alive = interval(KEEP_ALIVE);
                loop {
                    tokio::select! {
                        _ = keep_alive.tick() => {
                            if ws.send(Message::text("keep alive")).await.is_err() { break }
                        }
                        message = ws.next() => match message {
                            Some(Ok(m)) => s.handle_message(m),
                            _ => break,
                        }
                    }
                }
                s.update_link(|l| l.changes_open = false);
                // Wakes the state reader so it starts polling.
                s.read_states.notify_one();
            }
        }
        backoff.wait().await;
    }
}

/// Reads all shortcut states when told to, and every second while the change
/// socket is down. Requests that arrive during a read become one more read.
async fn states(s: Arc<Shared>) {
    loop {
        let read = async {
            let text = s.endpoint.dictionary("shortcut_states").await?;
            parse_states(&text)
        };
        match read.await {
            Ok(states) => {
                s.emit(Event::States(states));
                s.update_link(|l| l.reading = Some(true));
            }
            Err(err) => {
                s.error("State read", &err);
                s.update_link(|l| l.reading = Some(false));
            }
        }
        if s.changes_open() {
            s.read_states.notified().await;
        } else {
            let _ = timeout(POLL, s.read_states.notified()).await;
        }
    }
}

/// Sends queued shortcuts in order. Only the newest level per channel is kept,
/// and a failure drops the queue: stale commands must not fire when the
/// TriCaster comes back.
async fn http_sender(s: Arc<Shared>, mut queue: mpsc::UnboundedReceiver<Wire>) {
    let mut batch: Vec<Wire> = vec![];
    loop {
        if batch.is_empty() {
            let Some(wire) = queue.recv().await else { return };
            batch.push(wire);
        }
        let done = |n: usize| s.http_waiting.fetch_sub(n, Ordering::AcqRel);
        while let Ok(wire) = queue.try_recv() {
            if wire.name.ends_with("_volume") {
                let before = batch.len();
                batch.retain(|w| w.name != wire.name);
                done(before - batch.len());
            }
            batch.push(wire);
        }
        let wire = batch.remove(0);
        let result = s.endpoint.send(&wire).await;
        done(wire.entries.is_empty() as usize);
        if let Err(err) = result {
            s.error(&format!("Could not send {}", wire.name), &err);
            while let Ok(wire) = queue.try_recv() {
                batch.push(wire);
            }
            done(batch.iter().filter(|w| w.entries.is_empty()).count());
            batch.clear();
        }
    }
}

/// When the last frame was shown, to cap how often the UI is updated.
pub struct Throttle {
    every: Duration,
    last: Option<Instant>,
}

impl Throttle {
    pub fn new(every: Duration) -> Self {
        Self { every, last: None }
    }

    /// Time at which the next update may go out.
    pub fn ready_at(&self) -> Instant {
        self.last.map_or_else(Instant::now, |t| t + self.every)
    }

    pub fn mark(&mut self) {
        self.last = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let url = |a: &str, p: &str| Endpoint::new(a, None).unwrap().url(p, "").to_string();
        assert_eq!(url("192.168.1.50", "/v1/image"), "http://192.168.1.50/v1/image");
        assert_eq!(url(" tc.local:8080/ ", "/v1/x"), "http://tc.local:8080/v1/x");
        assert_eq!(url("https://a.com/tc/", "/v1/x"), "https://a.com/tc/v1/x");
        for bad in ["", "ftp://x", "http://"] {
            assert!(Endpoint::new(bad, None).is_err(), "{bad:?}");
        }
        assert_eq!(Endpoint::new("tc:81", None).unwrap().host(), "tc:81");
    }

    #[test]
    fn status_from_link() {
        let status = |c, h, r| {
            Link {
                commands_open: c,
                changes_open: h,
                reading: r,
            }
            .status()
        };
        assert_eq!(status(false, false, None), Status::Connecting);
        assert_eq!(status(true, true, Some(false)), Status::Connected);
        assert_eq!(status(false, false, Some(true)), Status::Degraded);
        assert_eq!(status(true, false, Some(false)), Status::Degraded);
        assert_eq!(status(false, false, Some(false)), Status::Offline);
    }
}
