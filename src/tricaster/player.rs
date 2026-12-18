//! The TriCaster's media players: positions and playlists.

use std::{collections::HashMap, fmt, path::Path};

use super::{Channel, xml};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Player {
    Ddr1,
    Ddr2,
    Ddr3,
    Ddr4,
    Sound,
}

impl Player {
    pub const ALL: [Self; 5] = [Self::Ddr1, Self::Ddr2, Self::Ddr3, Self::Ddr4, Self::Sound];
    pub const DDRS: [Self; 4] = [Self::Ddr1, Self::Ddr2, Self::Ddr3, Self::Ddr4];

    pub fn id(self) -> &'static str {
        match self {
            Self::Ddr1 => "ddr1",
            Self::Ddr2 => "ddr2",
            Self::Ddr3 => "ddr3",
            Self::Ddr4 => "ddr4",
            Self::Sound => "sound",
        }
    }

    pub fn channel(self) -> Channel {
        Channel::new(self.id())
    }
}

impl fmt::Display for Player {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Live position of a media player, from `ddr_timecode`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timecode {
    /// Seconds into the clip, counted from its in-point.
    pub elapsed: f64,
    pub remaining: f64,
    pub clip: usize,
    pub clips: usize,
    pub bank: usize,
    pub speed: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub path: String,
    /// Playable length after in and out points, seconds.
    pub length: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    /// Display name set on the TriCaster.
    pub name: Option<String>,
    pub bank: usize,
    pub current: usize,
    pub clips: Vec<Clip>,
}

pub fn parse_timecodes(text: &str) -> anyhow::Result<HashMap<Player, Timecode>> {
    let doc = xml::parse(text)?;
    Ok(Player::ALL
        .into_iter()
        .filter_map(|p| {
            let n = xml::find(doc.root(), p.id())?;
            let num = |attr| xml::number(n, attr).unwrap_or(0.);
            let code = Timecode {
                elapsed: num("clip_seconds_elapsed"),
                remaining: num("clip_seconds_remaining"),
                clip: xml::index(n, "clip_index"),
                clips: xml::index(n, "num_clips"),
                bank: xml::index(n, "preset_index"),
                speed: xml::number(n, "play_speed").unwrap_or(1.),
            };
            Some((p, code))
        })
        .collect())
}

pub fn parse_playlists(text: &str) -> anyhow::Result<HashMap<Player, Playlist>> {
    let doc = xml::parse(text)?;
    Ok(Player::ALL
        .into_iter()
        .filter_map(|p| {
            let n = xml::find(doc.root(), p.id())?;
            let name = xml::text(n, "custom_long_name")
                .or(xml::text(n, "custom_short_name"))
                .map(str::to_string);
            let list = xml::all(n, "playlist")
                .find(|l| l.attribute("contains_playhead") == Some("true"))
                .or_else(|| xml::find(n, "playlist"));
            let Some(list) = list else {
                return Some((
                    p,
                    Playlist {
                        name,
                        ..Default::default()
                    },
                ));
            };
            let clips = xml::all(list, "clip")
                .map(|c| {
                    let path = c.attribute("filename").unwrap_or_default();
                    Clip {
                        name: xml::text(c, "alias").map_or_else(|| base_name(path), str::to_string),
                        path: path.to_string(),
                        length: xml::number(c, "clip_length")
                            .or(xml::number(c, "file_length"))
                            .unwrap_or(0.),
                    }
                })
                .collect();
            let playlist = Playlist {
                name,
                bank: xml::index(list, "preset_index"),
                current: xml::index(list, "current_clip"),
                clips,
            };
            Some((p, playlist))
        })
        .collect())
}

/// File name without folder or extension. Paths are the TriCaster's, so Windows style.
pub(super) fn base_name(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    Path::new(file)
        .file_stem()
        .map_or_else(|| file.to_string(), |s| s.to_string_lossy().into_owned())
}

pub fn fmt_clock(seconds: f64) -> String {
    let s = if seconds.is_finite() {
        seconds.max(0.) as u64
    } else {
        0
    };
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_playlist_under_the_playhead() {
        let lists = parse_playlists(
            r#"<ddr_playlist><ddr1 custom_long_name="Replay">
                 <playlist preset_index="0"><clip filename="D:\a.mov"/></playlist>
                 <playlist preset_index="3" current_clip="1" contains_playhead="true">
                   <clip filename="D:\Media\Open v1.2.mov" clip_length="12.5" file_length="20"/>
                   <clip filename="D:\b.mov" alias="Bumper" file_length="5"/>
                 </playlist></ddr1><sound/></ddr_playlist>"#,
        )
        .unwrap();
        let l = &lists[&Player::Ddr1];
        assert_eq!((l.name.as_deref(), l.bank, l.current), (Some("Replay"), 3, 1));
        assert_eq!(l.clips[0].name, "Open v1.2");
        assert_eq!(l.clips[0].length, 12.5);
        assert_eq!((l.clips[1].name.as_str(), l.clips[1].length), ("Bumper", 5.));
        assert!(lists[&Player::Sound].clips.is_empty());
        assert!(!lists.contains_key(&Player::Ddr2));
    }

    #[test]
    fn clock() {
        assert_eq!(fmt_clock(65.9), "1:05");
        assert_eq!(fmt_clock(3661.), "1:01:01");
        assert_eq!(fmt_clock(-1.), "0:00");
        assert_eq!(fmt_clock(f64::NAN), "0:00");
    }
}
