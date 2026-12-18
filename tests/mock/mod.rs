//! A pretend TriCaster that speaks the parts of the LivePanel API the app uses.
//! Shared by the integration tests and `cargo run --example mock_tricaster`.
#![allow(dead_code, reason = "each user needs a different part")]

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{TcpListener, TcpStream},
    sync::broadcast,
};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

const PLAYERS: [&str; 5] = ["ddr1", "ddr2", "ddr3", "ddr4", "sound"];
const NAMES: [&str; 12] = [
    "PxP",
    "Color",
    "Sideline",
    "Crowd L",
    "Crowd R",
    "Court L",
    "Court R",
    "Apps",
    "PA",
    "Band",
    "Wireless 1",
    "Wireless 2",
];

#[derive(Clone)]
struct Clip {
    path: String,
    length: f64,
}

struct Player {
    banks: Vec<Vec<Clip>>,
    bank: usize,
    clip: usize,
    selected: usize,
    position: f64,
}

struct State {
    values: BTreeMap<String, String>,
    players: HashMap<&'static str, Player>,
    /// Every shortcut received: transport, name, value.
    log: Vec<(&'static str, String, Option<String>)>,
    started: Instant,
    ticked: Instant,
}

#[derive(Clone)]
pub struct Mock {
    state: Arc<Mutex<State>>,
    changes: broadcast::Sender<String>,
    /// Refuse WebSockets, to exercise the HTTP fallbacks.
    sockets: bool,
    /// Expected `Authorization` header.
    auth: Option<String>,
    verbose: bool,
}

impl Mock {
    pub fn new(sockets: bool, auth: Option<&str>, verbose: bool) -> Self {
        let clip = |folder: &str, name: &str, length: f64| Clip {
            path: format!("D:\\Media\\{folder}\\{name}"),
            length,
        };
        let players = PLAYERS.map(|p| {
            let (folder, ext) = if p == "sound" {
                ("Music", "wav")
            } else {
                ("Clips", "mov")
            };
            let names = [
                "Open",
                "Starting Lineup",
                "Bumper A",
                "Bumper B",
                "Halftime Feature",
                "Sponsor - Coffee & Co",
                "Highlights Q1",
                "Close",
            ];
            let bank = |n: usize| {
                names
                    .iter()
                    .take(n)
                    .enumerate()
                    .map(|(i, name)| clip(folder, &format!("{name}.{ext}"), 8. + 11.5 * i as f64))
                    .collect::<Vec<_>>()
            };
            let mut banks = vec![bank(8), bank(3), bank(5)];
            banks.resize(8, vec![]);
            (
                p,
                Player {
                    banks,
                    bank: 0,
                    clip: 0,
                    selected: 0,
                    position: 0.,
                },
            )
        });

        let mut values = BTreeMap::new();
        let mut set = |k: String, v: &str| values.insert(k, v.to_string());
        for (i, ch) in channels().into_iter().enumerate() {
            let level = [0., -6.2, -12., -3.5, -100., -20.][i % 6];
            set(format!("{ch}_volume"), &level.to_string());
            set(format!("{ch}_mute"), if i % 9 == 4 { "true" } else { "false" });
            set(format!("{ch}_solo"), "false");
            set(format!("{ch}_follow"), if i % 5 == 1 { "true" } else { "false" });
        }
        for p in PLAYERS {
            for (k, v) in [
                ("play", "false"),
                ("loop_mode_toggle", "false"),
                ("autoplay_mode_toggle", "true"),
                ("single_mode_toggle", "false"),
            ] {
                set(format!("{p}_{k}"), v);
            }
        }
        set("input1_long_name".into(), "WIDE 1");
        set("input2_long_name".into(), "TIGHT 2");
        set("input3_short_name".into(), "BENCH");
        set("ddr1_name".into(), "REPLAY");
        set("program_tally".into(), "INPUT1|DDR1");
        set("preview_tally".into(), "INPUT2");
        Self {
            state: Arc::new(Mutex::new(State {
                values,
                players: players.into_iter().collect(),
                log: vec![],
                started: Instant::now(),
                ticked: Instant::now(),
            })),
            changes: broadcast::channel(64).0,
            sockets,
            auth: auth.map(str::to_string),
            verbose,
        }
    }

    pub async fn serve(self, listener: TcpListener) {
        while let Ok((stream, _)) = listener.accept().await {
            let mock = self.clone();
            tokio::spawn(async move {
                let _ = mock.handle(stream).await;
            });
        }
    }

    pub fn log(&self) -> Vec<(&'static str, String, Option<String>)> {
        self.state.lock().unwrap().log.clone()
    }

    pub fn value(&self, name: &str) -> Option<String> {
        self.state.lock().unwrap().values.get(name).cloned()
    }

    /// Changes a state as if from the TriCaster's own panel.
    pub fn set(&self, name: &str, value: &str) {
        self.state
            .lock()
            .unwrap()
            .values
            .insert(name.into(), value.into());
        self.notify("shortcut_states");
    }

    pub fn clip_names(&self, player: &str) -> Vec<String> {
        let s = self.state.lock().unwrap();
        let p = &s.players[player];
        p.banks[p.bank].iter().map(|c| base(&c.path)).collect()
    }

    fn notify(&self, what: &str) {
        let _ = self.changes.send(what.into());
    }

    async fn handle(&self, mut stream: TcpStream) -> anyhow::Result<()> {
        // Look at the request without taking it: WebSocket handshakes need it whole.
        let mut buf = vec![0; 16 * 1024];
        let head = loop {
            let n = stream.peek(&mut buf).await?;
            anyhow::ensure!(n > 0, "closed");
            let text = String::from_utf8_lossy(&buf[..n]);
            if let Some(end) = text.find("\r\n\r\n") {
                break text[..end + 4].to_string();
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        };
        let mut request = head.lines().next().unwrap_or_default().split(' ');
        let method = request.next().unwrap_or_default().to_string();
        let url = url::Url::parse("http://mock")?.join(request.next().unwrap_or("/"))?;
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        let header = |name: &str| {
            head.lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim().to_string())
        };

        if self.auth.is_some() && header("authorization") != self.auth {
            return respond(&mut stream, 401, "text/plain", b"login needed").await;
        }
        if header("upgrade").is_some() {
            if !self.sockets {
                return respond(&mut stream, 404, "text/plain", b"").await;
            }
            let ws = accept_async(stream).await?;
            return self.socket(ws, url.path(), &query).await;
        }

        let length: usize = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut whole = vec![0; head.len() + length];
        stream.read_exact(&mut whole).await?;
        let body = String::from_utf8_lossy(&whole[head.len()..]).into_owned();

        match (method.as_str(), url.path()) {
            ("POST", "/v1/shortcut") => {
                self.run_xml(&body);
                respond(&mut stream, 200, "text/plain", b"").await
            }
            (_, "/v1/shortcut") => {
                self.run(
                    "http",
                    &query["name"],
                    query.get("value").cloned(),
                    &HashMap::new(),
                );
                respond(&mut stream, 200, "text/plain", b"").await
            }
            (_, "/v1/dictionary") => match self.dictionary(&query["key"]) {
                Some(xml) => respond(&mut stream, 200, "text/xml", xml.as_bytes()).await,
                None => respond(&mut stream, 404, "text/plain", b"").await,
            },
            (_, "/v1/image") => {
                let jpeg = self.picture(&query["name"], 320, 180);
                respond(&mut stream, 200, "image/jpeg", &jpeg).await
            }
            // The real one mislabels these as text too.
            (_, "/v1/icon") => {
                let jpeg = self.picture(&query["filename"], 160, 90);
                respond(&mut stream, 200, "text/plain", &jpeg).await
            }
            _ => respond(&mut stream, 404, "text/plain", b"").await,
        }
    }

    async fn socket(
        &self,
        mut ws: WebSocketStream<TcpStream>,
        path: &str,
        query: &HashMap<String, String>,
    ) -> anyhow::Result<()> {
        match path {
            "/v1/shortcut_notifications" => {
                while let Some(Ok(message)) = ws.next().await {
                    if let Message::Text(text) = message {
                        let pairs: HashMap<String, String> = url::form_urlencoded::parse(text.as_bytes())
                            .into_owned()
                            .collect();
                        if let Some(name) = pairs.get("name") {
                            self.run("ws", name, pairs.get("value").cloned(), &HashMap::new());
                        }
                    }
                }
            }
            "/v1/change_notifications" => {
                let mut changes = self.changes.subscribe();
                loop {
                    tokio::select! {
                        what = changes.recv() => match what {
                            Ok(what) => ws.send(Message::text(what)).await?,
                            Err(broadcast::error::RecvError::Lagged(_)) => {
                                ws.send(Message::text("shortcut_states")).await?;
                            }
                            Err(_) => break,
                        },
                        message = ws.next() => if !matches!(message, Some(Ok(_))) { break },
                    }
                }
            }
            "/v1/vu_notifications" => loop {
                ws.send(Message::binary(self.meters())).await?;
                tokio::time::sleep(Duration::from_millis(50)).await;
            },
            "/v1/video_notifications" => {
                let dim = |k: &str| query.get(k).and_then(|v| v.parse().ok()).unwrap_or(320);
                loop {
                    let jpeg = self.picture(&query["name"], dim("xres"), dim("yres"));
                    ws.send(Message::binary(jpeg)).await?;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn run_xml(&self, body: &str) {
        let doc = roxmltree::Document::parse(body).expect("the app sent bad XML");
        for s in doc.descendants().filter(|n| n.has_tag_name("shortcut")) {
            let entries = s
                .children()
                .filter_map(|e| Some((e.attribute("key")?.into(), e.attribute("value")?.into())))
                .collect();
            let name = s.attribute("name").unwrap();
            self.run("xml", name, s.attribute("value").map(str::to_string), &entries);
        }
    }

    fn run(&self, via: &'static str, name: &str, value: Option<String>, entries: &HashMap<String, String>) {
        if self.verbose {
            println!("{via:4} {name} {} {entries:?}", value.as_deref().unwrap_or(""));
        }
        let mut guard = self.state.lock().unwrap();
        let s = &mut *guard;
        s.log.push((via, name.to_string(), value.clone()));
        let index = value.as_deref().and_then(|v| v.parse::<usize>().ok());
        let mut playlist = false;
        let player = PLAYERS
            .into_iter()
            .find_map(|p| Some((p, name.strip_prefix(p)?.strip_prefix('_')?)));
        let set_play = |values: &mut BTreeMap<String, String>, p: &str, on: bool| {
            values.insert(format!("{p}_play"), on.to_string());
        };
        match player {
            Some((p, command)) if !matches!(command, "volume" | "mute" | "solo" | "follow") => {
                let pl = s.players.get_mut(p).unwrap();
                let clips = pl.banks[pl.bank].len();
                match command {
                    "play" => set_play(&mut s.values, p, true),
                    "stop" => set_play(&mut s.values, p, false),
                    "back" => (pl.clip, pl.position) = (pl.clip.saturating_sub(1), 0.),
                    "forward" => (pl.clip, pl.position) = ((pl.clip + 1).min(clips.max(1) - 1), 0.),
                    "select_preset" | "next_preset" | "previous_preset" => {
                        pl.bank = match command {
                            "select_preset" => index.unwrap_or(0),
                            "next_preset" => pl.bank + 1,
                            _ => pl.bank.saturating_sub(1),
                        };
                        if pl.bank >= pl.banks.len() {
                            pl.banks.resize(pl.bank + 1, vec![]);
                        }
                        (pl.clip, pl.position) = (0, 0.);
                        playlist = true;
                    }
                    "move_playhead_to_clip" => (pl.clip, pl.position) = (index.unwrap_or(0), 0.),
                    "scrub_to_time_from_beginning" => {
                        pl.position = value.as_deref().and_then(|v| v.parse().ok()).unwrap_or(0.)
                    }
                    "select_clip" => pl.selected = index.unwrap_or(0),
                    "move_selected" if clips > 0 => {
                        let step = if value.as_deref() == Some("true") {
                            clips - 1
                        } else {
                            1
                        };
                        let to = (pl.selected + step) % clips;
                        pl.banks[pl.bank].swap(pl.selected, to);
                        pl.selected = to;
                        playlist = true;
                    }
                    "play_file" | "add_to_playlist" => {
                        let path = entries.get("path").or(entries.get("filename")).unwrap();
                        let bank = &mut pl.banks[pl.bank];
                        let at = bank.iter().position(|c| c.path == *path).unwrap_or(bank.len());
                        if at == bank.len() || command == "add_to_playlist" {
                            bank.push(Clip {
                                path: path.clone(),
                                length: 30.,
                            });
                        }
                        if command == "play_file" {
                            (pl.clip, pl.position) = (at, 0.);
                            set_play(&mut s.values, p, true);
                        }
                        playlist = true;
                    }
                    toggle if toggle.ends_with("_toggle") => {
                        let v = s.values.entry(name.to_string()).or_default();
                        *v = (v != "true").to_string();
                    }
                    other => panic!("mock doesn't know {p}_{other}"),
                }
            }
            _ => match (name, value) {
                ("audiomixer_solo", _) => {
                    for (k, v) in &mut s.values {
                        if k.ends_with("_solo") {
                            *v = "false".into();
                        }
                    }
                }
                (_, Some(value)) => {
                    s.values.insert(name.into(), value);
                }
                _ => {}
            },
        }
        drop(guard);
        self.notify("shortcut_states");
        if playlist {
            self.notify("ddr_playlist");
        }
    }

    /// Moves playing clips along.
    fn tick(&self) {
        let mut guard = self.state.lock().unwrap();
        let s = &mut *guard;
        let dt = s.ticked.elapsed().as_secs_f64();
        s.ticked = Instant::now();
        for p in PLAYERS {
            let pl = s.players.get_mut(p).unwrap();
            let clips = &pl.banks[pl.bank];
            if s.values[&format!("{p}_play")] != "true" || clips.is_empty() {
                continue;
            }
            pl.position += dt;
            if pl.position > clips[pl.clip].length {
                (pl.clip, pl.position) = ((pl.clip + 1) % clips.len(), 0.);
            }
        }
    }

    fn dictionary(&self, key: &str) -> Option<String> {
        self.tick();
        let s = self.state.lock().unwrap();
        let mut out = String::new();
        match key {
            "shortcut_states" => {
                for (k, v) in &s.values {
                    out += &format!("<shortcut_state name=\"{k}\" value=\"{}\"/>", escape(v));
                }
            }
            "audiomixer" => {
                out += "<inputs>";
                let ins = channels();
                let (ins, outs) = ins.split_at(32 + 7);
                for (i, ch) in ins.iter().enumerate() {
                    let name = if i < 32 {
                        NAMES.get(i).copied().unwrap_or("")
                    } else {
                        ""
                    };
                    out += &row("input", i, ch, name);
                }
                out += "</inputs><outputs>";
                for (i, ch) in outs.iter().enumerate() {
                    out += &row("output", i, ch, "");
                }
                out += "</outputs>";
            }
            "ddr_timecode" => {
                for p in PLAYERS {
                    let pl = &s.players[p];
                    let clips = &pl.banks[pl.bank];
                    let length = clips.get(pl.clip).map_or(0., |c| c.length);
                    out += &format!(
                        "<{p} clip_seconds_elapsed=\"{:.2}\" clip_seconds_remaining=\"{:.2}\" clip_index=\"{}\" num_clips=\"{}\" preset_index=\"{}\" play_speed=\"{}\"/>",
                        pl.position,
                        (length - pl.position).max(0.),
                        pl.clip,
                        clips.len(),
                        pl.bank,
                        if p == "ddr2" { 0.5 } else { 1. }
                    );
                }
            }
            "ddr_playlist" => {
                for p in PLAYERS {
                    let pl = &s.players[p];
                    out += &format!(
                        "<{p}><playlist contains_playhead=\"true\" preset_index=\"{}\" current_clip=\"{}\">",
                        pl.bank, pl.clip
                    );
                    for c in &pl.banks[pl.bank] {
                        out += &format!(
                            "<clip filename=\"{}\" clip_length=\"{}\"/>",
                            escape(&c.path),
                            c.length
                        );
                    }
                    out += &format!("</playlist></{p}>");
                }
            }
            "filebrowser" => {
                for (section, folder, ext, n) in [
                    ("clips", "Clips", "mov", 400),
                    ("audio", "Music", "wav", 60),
                    ("stills", "Logos", "png", 80),
                ] {
                    out += &format!("<{section}>");
                    for i in 1..=n {
                        out += &format!("<file path=\"D:\\Media\\{folder}\\{folder} {i:03}.{ext}\"/>");
                    }
                    out += &format!("</{section}>");
                }
            }
            _ => return None,
        }
        Some(format!("<?xml version=\"1.0\"?><{key}>{out}</{key}>"))
    }

    fn meters(&self) -> Vec<u8> {
        let s = self.state.lock().unwrap();
        let t = s.started.elapsed().as_secs_f32();
        let mut out = vec![];
        for (i, ch) in channels().iter().enumerate() {
            let volume: f32 = s.values[&format!("{ch}_volume")].parse().unwrap_or(-100.);
            let muted = s.values[&format!("{ch}_mute")] == "true";
            out.push(2);
            out.push(if i < 39 { i as u8 } else { 0x80 | (i - 39) as u8 });
            for slot in 0..16 {
                let phase = i as f32 * 1.7 + slot as f32 * 0.3;
                let db = volume - 4. + 9. * (t * 2.3 + phase).sin() * (t * 7.1 + phase).cos();
                let quiet = slot > 1 || volume <= -99.;
                let ratio = if quiet { 0. } else { 10f32.powf(db / 20.) };
                out.extend(ratio.to_le_bytes());
            }
            out.push(muted as u8);
        }
        out
    }

    /// A coloured frame with a bar that moves, so a frozen picture is obvious.
    fn picture(&self, name: &str, w: u32, h: u32) -> Vec<u8> {
        let hash = name
            .bytes()
            .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
        let t = self.state.lock().unwrap().started.elapsed().as_millis() as u32;
        let bar = t / 12 % w;
        let color = [
            hash as u8 / 2 + 40,
            (hash >> 8) as u8 / 2 + 40,
            (hash >> 16) as u8 / 2 + 40,
        ];
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            if x.abs_diff(bar) < 4 {
                image::Rgb([255, 255, 255])
            } else {
                image::Rgb(color.map(|c| (c as u32 * (h + y) / (2 * h)) as u8))
            }
        });
        let mut out = std::io::Cursor::new(vec![]);
        img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }
}

fn channels() -> Vec<String> {
    let mut v: Vec<String> = (1..=32).map(|i| format!("input{i}")).collect();
    v.extend(["ddr1", "ddr2", "ddr3", "ddr4", "sound", "effects", "talkback"].map(String::from));
    v.extend(["master", "aux1", "aux2", "aux3", "phones"].map(String::from));
    v
}

fn row(tag: &str, index: usize, ch: &str, name: &str) -> String {
    format!(
        "<{tag} index=\"{index}\" name=\"{}\" display_name=\"{name}\"/>",
        ch.to_uppercase()
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

fn base(path: &str) -> String {
    let file = path.rsplit('\\').next().unwrap();
    file.rsplit_once('.').map_or(file, |(name, _)| name).to_string()
}

async fn respond(stream: &mut TcpStream, code: u16, kind: &str, body: &[u8]) -> anyhow::Result<()> {
    let head = format!(
        "HTTP/1.1 {code} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.shutdown().await?;
    Ok(())
}
