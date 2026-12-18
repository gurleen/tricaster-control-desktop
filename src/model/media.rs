use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

use gpui_kit::*;

use super::{Device, DeviceEvent};
use crate::tricaster::{
    Player, PlayerCommand, Shortcut,
    connection::{describe, request},
    library::{self, File},
    player::{Clip, Playlist, Timecode, parse_playlists, parse_timecodes},
};

const POLL_PLAYING: Duration = Duration::from_millis(250);
const POLL_IDLE: Duration = Duration::from_millis(1500);
/// Time the TriCaster needs to apply an edit before its playlist is re-read.
const SETTLE: Duration = Duration::from_millis(600);
/// Gap between reorder steps: the TriCaster runs these shortcuts on threads.
const MOVE_STEP: Duration = Duration::from_millis(80);
const RESCAN: Duration = Duration::from_millis(400);

/// Positions, playlists and media library of the TriCaster's players.
pub struct Media {
    device: Entity<Device>,
    wanted: bool,
    codes: HashMap<Player, Timecode>,
    playlists: HashMap<Player, Playlist>,
    pub playlist_error: Option<String>,
    reorders: HashMap<Player, Reorder>,
    poll: Option<Task<()>>,
    playlist_read: Option<Task<()>>,
    library: Vec<File>,
    pub library_loaded: bool,
    pub library_error: Option<String>,
    library_read: Option<Task<()>>,
}

/// Clip moves on their way to the TriCaster, with the order they lead to.
struct Reorder {
    clips: Vec<Clip>,
    queue: VecDeque<PlayerCommand>,
    /// `None` once every step is sent and only the re-read is outstanding.
    sender: Option<Task<()>>,
}

impl Media {
    pub fn new(device: Entity<Device>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&device, |this, _, event, cx| match event {
            DeviceEvent::Switched => {
                let (device, wanted) = (this.device.clone(), this.wanted);
                *this = Self::empty(device);
                this.set_wanted(wanted, cx);
                cx.notify();
            }
            DeviceEvent::States(changed) => {
                let started = |p: Player| changed.contains(&format!("{p}_play"));
                if this.wanted && Player::ALL.into_iter().any(started) {
                    this.start_polling(cx);
                }
            }
            DeviceEvent::Dictionary(name) => {
                if this.wanted && name.contains("ddr_playlist") {
                    this.refresh(cx);
                }
            }
        })
        .detach();
        Self::empty(device)
    }

    fn empty(device: Entity<Device>) -> Self {
        Self {
            device,
            wanted: false,
            codes: HashMap::new(),
            playlists: HashMap::new(),
            playlist_error: None,
            reorders: HashMap::new(),
            poll: None,
            playlist_read: None,
            library: vec![],
            library_loaded: false,
            library_error: None,
            library_read: None,
        }
    }

    /// Follows the players only while something on screen shows them.
    pub fn set_wanted(&mut self, wanted: bool, cx: &mut Context<Self>) {
        if self.wanted == wanted {
            return;
        }
        self.wanted = wanted;
        if wanted {
            self.start_polling(cx);
            self.refresh(cx);
        } else {
            self.poll = None;
        }
    }

    /// Reads positions now, then four times a second while anything plays.
    fn start_polling(&mut self, cx: &mut Context<Self>) {
        let Some(endpoint) = self.device.read(cx).endpoint() else {
            return;
        };
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let endpoint = endpoint.clone();
                let read =
                    request(async move { parse_timecodes(&endpoint.dictionary("ddr_timecode").await?) });
                let codes = read.await;
                let wait = this.update(cx, |this, cx| {
                    if let Ok(codes) = codes {
                        this.apply_codes(codes, cx);
                    }
                    let playing = Player::ALL.into_iter().any(|p| this.is_playing(p, cx));
                    if playing { POLL_PLAYING } else { POLL_IDLE }
                });
                let Ok(wait) = wait else { return };
                cx.background_executor().timer(wait).await;
            }
        }));
    }

    fn apply_codes(&mut self, codes: HashMap<Player, Timecode>, cx: &mut Context<Self>) {
        if self.codes == codes {
            return;
        }
        let shape =
            |codes: &HashMap<Player, Timecode>| Player::ALL.map(|p| codes.get(&p).map(|c| (c.clips, c.bank)));
        // Moves queued for one bank must not run on another.
        self.reorders.retain(|p, _| {
            let bank = |codes: &HashMap<Player, Timecode>| codes.get(p).map(|c| c.bank);
            bank(&self.codes) == bank(&codes)
        });
        let reload = shape(&self.codes) != shape(&codes);
        self.codes = codes;
        if reload {
            self.refresh(cx);
        }
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_after(Duration::ZERO, cx);
    }

    /// Re-reads the playlists after `delay`, replacing any read in progress.
    fn refresh_after(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(endpoint) = self.device.read(cx).endpoint() else {
            return;
        };
        self.playlist_read = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let read = request(async move { parse_playlists(&endpoint.dictionary("ddr_playlist").await?) });
            let playlists = read.await;
            let _ = this.update(cx, |this, cx| {
                match playlists {
                    Ok(playlists) => {
                        this.playlists = playlists;
                        this.playlist_error = None;
                        this.reorders.retain(|_, r| r.sender.is_some());
                    }
                    Err(err) => {
                        this.playlist_error = Some(format!("Could not read playlists: {}", describe(&err)));
                    }
                }
                cx.notify();
            });
        }));
    }

    // ---- reading ------------------------------------------------------------

    pub fn is_playing(&self, player: Player, cx: &App) -> bool {
        self.device.read(cx).flag(&format!("{player}_play"))
    }

    pub fn timecode(&self, player: Player) -> Option<&Timecode> {
        self.codes.get(&player)
    }

    pub fn playlist(&self, player: Player) -> Option<&Playlist> {
        self.playlists.get(&player)
    }

    /// Clips in the current bank, with moves in progress already applied.
    pub fn clips(&self, player: Player) -> &[Clip] {
        match (self.reorders.get(&player), self.playlists.get(&player)) {
            (Some(r), _) => &r.clips,
            (None, Some(list)) => &list.clips,
            (None, None) => &[],
        }
    }

    pub fn current_clip(&self, player: Player) -> usize {
        self.timecode(player)
            .map(|c| c.clip)
            .or(self.playlist(player).map(|l| l.current))
            .unwrap_or(0)
    }

    pub fn bank(&self, player: Player) -> usize {
        self.timecode(player)
            .map(|c| c.bank)
            .or(self.playlist(player).map(|l| l.bank))
            .unwrap_or(0)
    }

    // ---- commands -----------------------------------------------------------

    pub fn send(&mut self, player: Player, command: PlayerCommand, cx: &mut Context<Self>) {
        use PlayerCommand::*;
        if matches!(command, SelectBank(_) | PreviousBank | NextBank) {
            self.reorders.remove(&player);
        }
        let edits = matches!(command, PlayFile(_) | AddFile(_));
        self.device.update(cx, |device, cx| {
            device.send(Shortcut::Player(player, command), cx);
        });
        if edits {
            self.refresh_after(SETTLE, cx);
        }
    }

    /// Moves a clip within the current bank. The TriCaster can only nudge the
    /// selected clip one place at a time, so this selects it and steps it.
    pub fn move_clip(&mut self, player: Player, from: usize, to: usize, cx: &mut Context<Self>) {
        let mut clips = self.clips(player).to_vec();
        if from == to || from >= clips.len() || to >= clips.len() {
            return;
        }
        let clip = clips.remove(from);
        clips.insert(to, clip);
        let reorder = self.reorders.entry(player).or_insert_with(|| Reorder {
            clips: vec![],
            queue: VecDeque::new(),
            sender: None,
        });
        reorder.clips = clips;
        reorder.queue.push_back(PlayerCommand::SelectClip(from));
        let step = PlayerCommand::MoveSelected { earlier: to < from };
        reorder.queue.extend(std::iter::repeat_n(step, from.abs_diff(to)));
        if reorder.sender.is_none() {
            reorder.sender = Some(cx.spawn(async move |this, cx| {
                loop {
                    let sent = this.update(cx, |this, cx| this.send_next_move(player, cx));
                    if !sent.unwrap_or(false) {
                        return;
                    }
                    cx.background_executor().timer(MOVE_STEP).await;
                }
            }));
        }
        cx.notify();
    }

    fn send_next_move(&mut self, player: Player, cx: &mut Context<Self>) -> bool {
        let Some(reorder) = self.reorders.get_mut(&player) else {
            return false;
        };
        let Some(command) = reorder.queue.pop_front() else {
            if let Some(sender) = reorder.sender.take() {
                // This runs inside that task, so it can't be dropped here.
                sender.detach();
            }
            self.refresh_after(SETTLE, cx);
            return false;
        };
        self.send(player, command, cx);
        true
    }

    // ---- library ------------------------------------------------------------

    pub fn library(&self) -> &[File] {
        &self.library
    }

    pub fn is_library_loading(&self) -> bool {
        self.library_read.is_some()
    }

    /// Asks the TriCaster to rescan its media folders, then reads the list.
    pub fn load_library(&mut self, cx: &mut Context<Self>) {
        if self.library_read.is_some() {
            return;
        }
        let Some(endpoint) = self.device.read(cx).endpoint() else {
            return;
        };
        self.device
            .update(cx, |device, cx| device.send(Shortcut::RescanMedia, cx));
        self.library_read = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESCAN).await;
            let read = request(async move { library::parse(&endpoint.dictionary("filebrowser").await?) });
            let files = read.await;
            let _ = this.update(cx, |this, cx| {
                match files {
                    Ok(files) => {
                        this.library = files;
                        this.library_loaded = true;
                        this.library_error = None;
                    }
                    Err(err) => {
                        this.library_error =
                            Some(format!("Could not read the media library: {}", describe(&err)));
                    }
                }
                if let Some(task) = this.library_read.take() {
                    task.detach();
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
