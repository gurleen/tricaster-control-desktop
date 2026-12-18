use std::{fs, io, path::PathBuf, time::Duration};

use anyhow::Context as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::{
    audio::snapshot::Snapshot,
    macros::{Folder, Macro, Pad},
    tricaster::Channel,
};

const SAVE_DELAY: Duration = Duration::from_millis(300);
pub const PREVIEW_RATES: [u32; 4] = [0, 1, 2, 5];
pub const MAX_BANKS: usize = 40;
pub const MAX_GRID: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Page {
    #[default]
    Audio,
    Ddr,
    Multiview,
    Macros,
}

/// The two halves of the Macros page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MacroView {
    #[default]
    Editor,
    Pad,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Address of the TriCaster, e.g. "192.168.1.50". The password is kept in
    /// the system keychain.
    pub address: String,
    pub username: String,
    pub page: Page,
    /// How many inputs the mixer shows; `None` for all of them.
    pub inputs_shown: Option<usize>,
    pub hidden_media: Vec<Channel>,
    /// Time each strip's Fade button takes.
    pub fade_seconds: f64,
    pub show_snapshots: bool,
    pub snapshots_width: f32,
    pub snapshots: Vec<Snapshot>,
    pub show_sound: bool,
    pub sound_height: f32,
    /// Fade the Sound channel with play and stop.
    pub sound_fade: bool,
    pub sound_fade_seconds: f64,
    /// Level the Sound player fades up to, dB.
    pub sound_up_db: f64,
    /// The TriCaster doesn't report how many banks exist.
    pub bank_count: usize,
    pub ddr_preview_fps: u32,
    pub ddr_thumbnails: bool,
    pub multiview: MultiviewSettings,
    pub macros: Vec<Macro>,
    pub macro_folders: Vec<Folder>,
    pub pad: Pad,
    pub macro_view: MacroView,
    /// The macro open in the editor.
    pub open_macro: Option<String>,
    pub window: Option<WindowPlace>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            address: String::new(),
            username: String::new(),
            page: Page::Audio,
            inputs_shown: None,
            hidden_media: ["ddr3", "ddr4", "effects"].map(Channel::new).to_vec(),
            fade_seconds: 3.,
            show_snapshots: true,
            snapshots_width: 320.,
            snapshots: vec![],
            show_sound: true,
            sound_height: 232.,
            sound_fade: true,
            sound_fade_seconds: 3.,
            sound_up_db: 0.,
            bank_count: 8,
            ddr_preview_fps: 2,
            ddr_thumbnails: true,
            multiview: MultiviewSettings::default(),
            macros: vec![],
            macro_folders: vec![],
            pad: Pad::default(),
            macro_view: MacroView::Editor,
            open_macro: None,
            window: None,
        }
    }
}

impl Settings {
    pub fn fade_time(&self) -> Duration {
        Duration::from_secs_f64(self.fade_seconds.clamp(0., 120.))
    }

    pub fn is_media_shown(&self, ch: &Channel) -> bool {
        !self.hidden_media.contains(ch)
    }

    pub fn toggle_media(&mut self, ch: &Channel) {
        if self.is_media_shown(ch) {
            self.hidden_media.push(ch.clone());
        } else {
            self.hidden_media.retain(|c| c != ch);
        }
    }

    pub fn snapshot_mut(&mut self, id: &str) -> Option<&mut Snapshot> {
        self.snapshots.iter_mut().find(|s| s.id == id)
    }

    pub fn macro_mut(&mut self, id: &str) -> Option<&mut Macro> {
        self.macros.iter_mut().find(|m| m.id == id)
    }

    pub fn folder_mut(&mut self, id: &str) -> Option<&mut Folder> {
        self.macro_folders.iter_mut().find(|f| f.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

// ---- multiview ----------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub source: Option<String>,
    /// Takes a 2×2 block of cells.
    pub big: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MultiviewSettings {
    pub cols: usize,
    pub rows: usize,
    pub fps: u32,
    pub labels: bool,
    pub tally: bool,
    pub tiles: Vec<Tile>,
}

impl Default for MultiviewSettings {
    fn default() -> Self {
        let tile = |source: &str, big| Tile {
            source: Some(source.into()),
            big,
        };
        Self {
            cols: 4,
            rows: 3,
            fps: 2,
            labels: true,
            tally: true,
            tiles: vec![
                tile("preview", true),
                tile("output1", true),
                tile("input1", false),
                tile("input2", false),
                tile("input3", false),
                tile("input4", false),
            ],
        }
    }
}

/// A tile's cell in the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub index: usize,
    pub tile: Tile,
    /// Cells per side: 2 for a big tile that found room, else 1.
    pub span: usize,
    pub row: usize,
    pub col: usize,
}

impl MultiviewSettings {
    /// Places tiles in order, left to right and top to bottom. A big tile goes
    /// in the first free 2×2 block; if there is none it shows at normal size.
    /// Tiles after the grid is full are left out, but keep their settings.
    pub fn layout(&self) -> Vec<Placed> {
        let (cols, rows) = (self.cols.clamp(1, MAX_GRID), self.rows.clamp(1, MAX_GRID));
        let mut used = [[false; MAX_GRID]; MAX_GRID];
        let mut placed = vec![];
        for index in 0.. {
            let tile = self.tiles.get(index).cloned().unwrap_or_default();
            let find = |span: usize| {
                (0..rows)
                    .flat_map(|r| (0..cols).map(move |c| (r, c)))
                    .filter(|(r, c)| r + span <= rows && c + span <= cols)
                    .find(|&(r, c)| {
                        used[r..r + span]
                            .iter()
                            .all(|row| !row[c..c + span].contains(&true))
                    })
                    .map(|at| (span, at))
            };
            let spot = tile.big.then(|| find(2)).flatten().or_else(|| find(1));
            let Some((span, (row, col))) = spot else {
                break;
            };
            for r in &mut used[row..row + span] {
                r[col..col + span].fill(true);
            }
            placed.push(Placed {
                index,
                tile,
                span,
                row,
                col,
            });
        }
        placed
    }

    fn reserve(&mut self, index: usize) {
        if self.tiles.len() <= index {
            self.tiles.resize_with(index + 1, Tile::default);
        }
    }

    pub fn tile_mut(&mut self, index: usize) -> &mut Tile {
        self.reserve(index);
        &mut self.tiles[index]
    }

    pub fn swap(&mut self, a: usize, b: usize) {
        self.reserve(a.max(b));
        self.tiles.swap(a, b);
    }
}

// ---- store --------------------------------------------------------------------

/// Settings on disk. Changes are written shortly after they are made.
pub struct SettingsStore {
    data: Settings,
    path: PathBuf,
    /// Why settings can't be read or written, to show to the user.
    pub problem: Option<String>,
    unsaved: bool,
    save: Option<Task<()>>,
}

/// Settings file, or `TRICASTER_SETTINGS` when set.
fn settings_path() -> PathBuf {
    if let Some(path) = std::env::var_os("TRICASTER_SETTINGS") {
        return path.into();
    }
    dirs::config_dir()
        .unwrap_or_default()
        .join("TriCaster Control")
        .join("settings.json")
}

impl SettingsStore {
    pub fn load() -> Self {
        Self::load_from(settings_path())
    }

    fn load_from(path: PathBuf) -> Self {
        let mut problem = None;
        let data = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                // Keep the unreadable file: it may hold the user's snapshots.
                let kept = path.with_extension("unreadable.json");
                let _ = fs::copy(&path, &kept);
                problem = Some(format!(
                    "Settings could not be read ({err}). The old file was kept as {}.",
                    kept.display()
                ));
                Settings::default()
            }),
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    problem = Some(format!("Settings could not be read: {err}"));
                }
                Settings::default()
            }
        };
        Self {
            data,
            path,
            problem,
            unsaved: false,
            save: None,
        }
    }

    pub fn get(&self) -> &Settings {
        &self.data
    }

    pub fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        let before = self.data.clone();
        change(&mut self.data);
        if self.data == before {
            return;
        }
        cx.notify();
        self.unsaved = true;
        if self.save.is_none() {
            self.save = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE_DELAY).await;
                let _ = this.update(cx, |this, cx| {
                    this.save = None;
                    this.save_now();
                    if this.problem.is_some() {
                        cx.notify();
                    }
                });
            }));
        }
    }

    pub fn save_now(&mut self) {
        if !std::mem::take(&mut self.unsaved) {
            return;
        }
        if let Err(err) = self.write() {
            self.problem = Some(format!("Settings could not be saved: {err:#}"));
        }
    }

    fn write(&self) -> anyhow::Result<()> {
        let folder = self.path.parent().context("no settings folder")?;
        fs::create_dir_all(folder)?;
        // Written aside first, so a crash can't leave half a file.
        let temp = self.path.with_extension("tmp");
        fs::write(&temp, serde_json::to_string_pretty(&self.data)?)?;
        fs::rename(&temp, &self.path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's `test` macro would shadow the standard one.
    use super::{MultiviewSettings, Settings, SettingsStore, Tile, fs};

    fn spots(m: &MultiviewSettings) -> Vec<(usize, usize, usize, usize)> {
        m.layout()
            .iter()
            .map(|p| (p.index, p.row, p.col, p.span))
            .collect()
    }

    #[test]
    fn default_grid() {
        assert_eq!(
            spots(&MultiviewSettings::default()),
            [
                (0, 0, 0, 2),
                (1, 0, 2, 2),
                (2, 2, 0, 1),
                (3, 2, 1, 1),
                (4, 2, 2, 1),
                (5, 2, 3, 1)
            ]
        );
    }

    #[test]
    fn big_tiles_shrink_when_there_is_no_room() {
        let m = MultiviewSettings {
            cols: 3,
            rows: 2,
            ..Default::default()
        };
        assert_eq!(spots(&m), [(0, 0, 0, 2), (1, 0, 2, 1), (2, 1, 2, 1)]);
        let one = MultiviewSettings {
            cols: 1,
            rows: 1,
            ..Default::default()
        };
        assert_eq!(spots(&one), [(0, 0, 0, 1)]);
    }

    #[test]
    fn swapping_past_the_end_adds_empty_tiles() {
        let mut m = MultiviewSettings::default();
        m.swap(0, 8);
        assert_eq!(m.tiles[0], Tile::default());
        assert_eq!(m.tiles[8].source.as_deref(), Some("preview"));
    }

    #[test]
    fn unreadable_settings_are_kept() {
        let dir = std::env::temp_dir().join(format!("tc-settings-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, "{\"address\": \"tc\", oops").unwrap();
        let store = SettingsStore::load_from(path);
        assert!(store.problem.is_some());
        let kept = fs::read_to_string(dir.join("settings.unreadable.json")).unwrap();
        assert!(kept.contains("oops"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_fields_use_defaults() {
        let s: Settings = serde_json::from_str(r#"{"address":"tc"}"#).unwrap();
        assert_eq!(
            s,
            Settings {
                address: "tc".into(),
                ..Default::default()
            }
        );
    }
}
