//! Commands the app can send. Each one maps to a shortcut in
//! `config/shortcuts_cfg.xml`; the test below fails if a name or value type
//! doesn't match that file.

use url::form_urlencoded;

use super::{Channel, Player, xml::escape};

#[derive(Clone, Debug, PartialEq)]
pub enum Shortcut {
    Volume(Channel, f64),
    Mute(Channel, bool),
    Solo(Channel, bool),
    Follow(Channel, bool),
    ClearSolo,
    /// Zero-based mixer memory slot.
    StoreMemory(usize),
    RecallMemory(usize),
    RescanMedia,
    Player(Player, PlayerCommand),
    /// Any shortcut, as macros build them from the catalog.
    Raw(Wire),
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlayerCommand {
    Play,
    Stop,
    Back,
    Forward,
    SelectBank(usize),
    PreviousBank,
    NextBank,
    /// Seconds from the clip's in-point.
    Seek(f64),
    Cue(usize),
    SelectClip(usize),
    /// Nudges the selected clip one place.
    MoveSelected {
        earlier: bool,
    },
    PlayFile(String),
    AddFile(String),
    ToggleLoop,
    ToggleAutoplay,
    ToggleSingle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(usize),
    Double(f64),
    Text(String),
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bool(v) => v.fmt(f),
            Self::Int(v) => v.fmt(f),
            Self::Double(v) => v.fmt(f),
            Self::Text(v) => v.fmt(f),
        }
    }
}

/// A shortcut as the TriCaster's API takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Wire {
    pub name: String,
    pub value: Option<Value>,
    pub entries: Vec<(String, Value)>,
}

impl Wire {
    /// `name=…&value=…`, used by the WebSocket and by HTTP GET.
    pub fn query(&self) -> String {
        let mut q = form_urlencoded::Serializer::new(String::new());
        q.append_pair("name", &self.name);
        if let Some(v) = &self.value {
            q.append_pair("value", &v.to_string());
        }
        q.finish()
    }

    /// XML body for shortcuts that carry dictionary entries.
    pub fn xml(&self) -> String {
        let value = self
            .value
            .as_ref()
            .map(|v| format!(" value=\"{}\"", escape(&v.to_string())))
            .unwrap_or_default();
        let entries: String = self
            .entries
            .iter()
            .map(|(k, v)| {
                format!(
                    "<entry key=\"{}\" value=\"{}\" />",
                    escape(k),
                    escape(&v.to_string())
                )
            })
            .collect();
        format!(
            "<shortcuts><shortcut name=\"{}\"{value}>{entries}</shortcut></shortcuts>",
            escape(&self.name)
        )
    }
}

impl Shortcut {
    pub fn wire(&self) -> Wire {
        use Value::*;
        let (name, value) = match self {
            Self::Volume(ch, db) => (format!("{ch}_volume"), Some(Double(*db))),
            Self::Mute(ch, on) => (format!("{ch}_mute"), Some(Bool(*on))),
            Self::Solo(ch, on) => (format!("{ch}_solo"), Some(Bool(*on))),
            Self::Follow(ch, on) => (format!("{ch}_follow"), Some(Bool(*on))),
            Self::ClearSolo => ("audiomixer_solo".into(), Some(Text(String::new()))),
            Self::StoreMemory(i) => ("audiomixer_save_to_emem".into(), Some(Int(*i))),
            Self::RecallMemory(i) => ("audiomixer_load_from_emem".into(), Some(Int(*i))),
            Self::RescanMedia => ("request_filebrowser_update".into(), None),
            Self::Player(p, cmd) => return cmd.wire(*p),
            Self::Raw(wire) => return wire.clone(),
        };
        Wire {
            name,
            value,
            entries: vec![],
        }
    }
}

impl PlayerCommand {
    fn wire(&self, player: Player) -> Wire {
        use Value::*;
        let mut entries = vec![];
        let (suffix, value) = match self {
            Self::Play => ("play", None),
            Self::Stop => ("stop", None),
            Self::Back => ("back", None),
            Self::Forward => ("forward", None),
            Self::SelectBank(i) => ("select_preset", Some(Int(*i))),
            Self::PreviousBank => ("previous_preset", None),
            Self::NextBank => ("next_preset", None),
            Self::Seek(t) => ("scrub_to_time_from_beginning", Some(Double(*t))),
            Self::Cue(i) => ("move_playhead_to_clip", Some(Int(*i))),
            Self::SelectClip(i) => ("select_clip", Some(Int(*i))),
            Self::MoveSelected { earlier } => ("move_selected", Some(Bool(*earlier))),
            Self::PlayFile(path) => {
                entries.push(("path".into(), Text(path.clone())));
                ("play_file", None)
            }
            Self::AddFile(path) => {
                entries.push(("filename".into(), Text(path.clone())));
                entries.push(("current".into(), Bool(true)));
                entries.push(("select".into(), Bool(false)));
                ("add_to_playlist", None)
            }
            Self::ToggleLoop => ("loop_mode_toggle", None),
            Self::ToggleAutoplay => ("autoplay_mode_toggle", None),
            Self::ToggleSingle => ("single_mode_toggle", None),
        };
        Wire {
            name: format!("{player}_{suffix}"),
            value,
            entries,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;

    use super::*;

    pub(crate) struct Spec {
        pub value: String,
        pub entries: HashMap<String, String>,
    }

    /// Every shortcut in shortcuts_cfg.xml, with groups expanded.
    pub(crate) fn config() -> HashMap<String, Vec<Spec>> {
        let xml = include_str!("../../config/shortcuts_cfg.xml");
        let doc = super::super::xml::parse(xml).unwrap();
        let spec = |n: roxmltree::Node| Spec {
            value: n
                .attribute("shortcut_type")
                .or(n.attribute("type"))
                .unwrap_or("unknown")
                .into(),
            entries: n
                .children()
                .filter(|c| c.has_tag_name("shortcut_dictionary"))
                .flat_map(|d| d.children().filter(|e| e.has_tag_name("entry")))
                .map(|e| {
                    (
                        e.attribute("key").unwrap().to_string(),
                        e.attribute("type").unwrap_or("unknown").to_string(),
                    )
                })
                .collect(),
        };
        let mut out: HashMap<String, Vec<Spec>> = HashMap::new();
        for n in doc.descendants() {
            if n.has_tag_name("shortcut") {
                let name = n.attribute("name").unwrap().to_string();
                out.entry(name).or_default().push(spec(n));
            }
            if n.has_tag_name("group") {
                let named = |tag: &'static str| {
                    n.children()
                        .filter(move |c| c.has_tag_name(tag) && c.attribute("name").is_some())
                };
                for p in named("prefix") {
                    for s in named("suffix") {
                        let name =
                            format!("{}{}", p.attribute("name").unwrap(), s.attribute("name").unwrap());
                        out.entry(name).or_default().push(spec(s));
                    }
                }
            }
        }
        out
    }

    pub(crate) fn accepts(tag: &str, value: Option<&Value>) -> bool {
        match value {
            None => matches!(tag, "void" | "unknown" | "string"),
            Some(Value::Bool(_)) => matches!(tag, "bool" | "unknown"),
            Some(Value::Int(_)) => matches!(tag, "int" | "long" | "unknown"),
            Some(Value::Double(_)) => matches!(tag, "double" | "unknown"),
            Some(Value::Text(_)) => matches!(tag, "string" | "unknown"),
        }
    }

    #[test]
    fn every_command_is_in_the_config() {
        use PlayerCommand::*;
        let ch = || Channel::new("input1");
        let mut all = vec![
            Shortcut::Solo(ch(), true),
            Shortcut::Follow(ch(), true),
            Shortcut::ClearSolo,
            Shortcut::StoreMemory(0),
            Shortcut::RecallMemory(0),
            Shortcut::RescanMedia,
        ];
        for ch in [
            "input32", "ddr4", "sound", "effects", "talkback", "master", "aux3", "phones",
        ] {
            all.push(Shortcut::Volume(Channel::new(ch), -6.));
            all.push(Shortcut::Mute(Channel::new(ch), true));
        }
        for p in Player::ALL {
            for cmd in [
                Play,
                Stop,
                Back,
                Forward,
                SelectBank(1),
                PreviousBank,
                NextBank,
                Seek(1.5),
                Cue(0),
                SelectClip(0),
                MoveSelected { earlier: true },
                PlayFile("a".into()),
                AddFile("a".into()),
                ToggleLoop,
                ToggleAutoplay,
                ToggleSingle,
            ] {
                all.push(Shortcut::Player(p, cmd));
            }
        }

        let config = config();
        let mut wrong = vec![];
        for s in all {
            let wire = s.wire();
            let ok = config.get(&wire.name).is_some_and(|specs| {
                specs.iter().any(|spec| {
                    accepts(&spec.value, wire.value.as_ref())
                        && wire
                            .entries
                            .iter()
                            .all(|(k, v)| spec.entries.get(k).is_some_and(|t| accepts(t, Some(v))))
                })
            });
            if !ok {
                wrong.push(format!("{wire:?}"));
            }
        }
        assert!(
            wrong.is_empty(),
            "not in shortcuts_cfg.xml:\n{}",
            wrong.join("\n")
        );
    }

    #[test]
    fn query_matches_the_web_client() {
        let w = Shortcut::Volume(Channel::new("input3"), -6.).wire();
        assert_eq!(w.query(), "name=input3_volume&value=-6");
        assert_eq!(Shortcut::ClearSolo.wire().query(), "name=audiomixer_solo&value=");
    }

    #[test]
    fn paths_are_escaped_in_xml() {
        let w = Shortcut::Player(Player::Ddr1, PlayerCommand::PlayFile(r#"D:\R&B "x".mov"#.into()));
        assert_eq!(
            w.wire().xml(),
            r#"<shortcuts><shortcut name="ddr1_play_file"><entry key="path" value="D:\R&#38;B &#34;x&#34;.mov" /></shortcut></shortcuts>"#
        );
    }
}
