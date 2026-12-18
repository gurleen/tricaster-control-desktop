//! Macros: TriCaster actions placed on a timeline, and the pad of buttons that
//! plays them. Plain data; the runner is in `model::macros`.

pub mod catalog;
pub mod folders;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::tricaster::shortcut::Wire;
use catalog::Catalog;
pub use folders::{Entry, Folder};

/// How deep macros may call macros. Cycles are refused when editing, so this
/// only guards against a hand-edited settings file.
const MAX_DEPTH: usize = 16;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Macro {
    pub id: String,
    pub name: String,
    /// Index into the pad's colours.
    pub color: usize,
    /// Tracks shown in the editor. Items on the same track can still overlap.
    pub tracks: usize,
    pub items: Vec<Item>,
    /// The folder it's in; none for the top level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

impl Default for Macro {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            color: 0,
            tracks: 3,
            items: vec![],
            folder: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    /// Time from the start of the macro.
    pub at_ms: u64,
    #[serde(default)]
    pub track: usize,
    pub step: Step,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Step {
    /// An action from the catalog, with its arguments as text.
    Action {
        action: String,
        #[serde(default)]
        args: BTreeMap<String, String>,
    },
    /// Plays another macro from this point.
    Macro {
        #[serde(rename = "macro")]
        id: String,
    },
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Item {
    pub fn new(at_ms: u64, track: usize, step: Step) -> Self {
        Self {
            id: new_id(),
            at_ms,
            track,
            step,
        }
    }

    pub fn duplicate(&self) -> Self {
        Self {
            id: new_id(),
            ..self.clone()
        }
    }

    /// What the item does, in a few words.
    pub fn label(&self, macros: &[Macro]) -> String {
        match &self.step {
            Step::Action { action, args } => match Catalog::get().action(action) {
                Some(a) => a.summary(args),
                None => format!("Unknown action “{action}”"),
            },
            Step::Macro { id } => match find(macros, id) {
                Some(m) => format!("Play “{}”", display_name(m)),
                None => "Missing macro".into(),
            },
        }
    }

    /// How long the item lasts: a called macro's length, else nothing.
    pub fn length_ms(&self, macros: &[Macro]) -> u64 {
        match &self.step {
            Step::Action { .. } => 0,
            Step::Macro { id } => length_at(macros, id, 1),
        }
    }

    pub fn is_broken(&self, macros: &[Macro]) -> bool {
        match &self.step {
            Step::Action { action, .. } => Catalog::get().action(action).is_none(),
            Step::Macro { id } => find(macros, id).is_none(),
        }
    }
}

impl Macro {
    pub fn named(name: String) -> Self {
        Self {
            name,
            ..Default::default()
        }
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn item_mut(&mut self, id: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    /// A copy with new ids, called "… copy".
    pub fn duplicate(&self) -> Self {
        Self {
            id: new_id(),
            name: format!("{} copy", display_name(self)),
            items: self.items.iter().map(Item::duplicate).collect(),
            ..self.clone()
        }
    }

    /// Tracks the editor shows: enough for every item.
    pub fn track_count(&self) -> usize {
        let used = self.items.iter().map(|i| i.track + 1).max().unwrap_or(0);
        self.tracks.max(used).max(1)
    }
}

pub fn display_name(m: &Macro) -> &str {
    if m.name.trim().is_empty() {
        "Untitled"
    } else {
        &m.name
    }
}

/// "Macro 3", one past the highest such name.
pub fn next_name(macros: &[Macro]) -> String {
    let n = macros
        .iter()
        .filter_map(|m| m.name.strip_prefix("Macro ")?.parse::<usize>().ok())
        .max()
        .unwrap_or(0);
    format!("Macro {}", n + 1)
}

pub fn find<'a>(macros: &'a [Macro], id: &str) -> Option<&'a Macro> {
    macros.iter().find(|m| m.id == id)
}

/// Time until the last item ends, nested macros included.
pub fn length_ms(macros: &[Macro], id: &str) -> u64 {
    length_at(macros, id, 0)
}

fn length_at(macros: &[Macro], id: &str, depth: usize) -> u64 {
    let Some(m) = find(macros, id).filter(|_| depth < MAX_DEPTH) else {
        return 0;
    };
    m.items
        .iter()
        .map(|item| {
            let length = match &item.step {
                Step::Action { .. } => 0,
                Step::Macro { id } => length_at(macros, id, depth + 1),
            };
            item.at_ms + length
        })
        .max()
        .unwrap_or(0)
}

/// Whether `from` plays `target`, directly or through other macros.
pub fn calls(macros: &[Macro], from: &str, target: &str) -> bool {
    fn walk(macros: &[Macro], from: &str, target: &str, seen: &mut Vec<String>) -> bool {
        if seen.iter().any(|s| s == from) {
            return false;
        }
        seen.push(from.to_string());
        let Some(m) = find(macros, from) else {
            return false;
        };
        m.items.iter().any(|item| match &item.step {
            Step::Macro { id } => id == target || walk(macros, id, target, seen),
            Step::Action { .. } => false,
        })
    }
    walk(macros, from, target, &mut vec![])
}

/// Whether `caller` may play `callee` without the two playing each other forever.
pub fn can_call(macros: &[Macro], caller: &str, callee: &str) -> bool {
    caller != callee && !calls(macros, callee, caller)
}

/// One shortcut of a macro run, at its time from the start.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub at_ms: u64,
    pub wire: Wire,
}

/// Everything a macro sends, nested macros expanded, in time order. Items at
/// the same time go in track order. Actions the catalog no longer has are left out.
pub fn schedule(macros: &[Macro], id: &str) -> Vec<Cue> {
    let mut cues = vec![];
    expand(macros, id, 0, 0, &mut cues);
    // Stable, so expansion order breaks ties.
    cues.sort_by_key(|(cue, order): &(Cue, (u64, usize))| (cue.at_ms, *order));
    cues.into_iter().map(|(cue, _)| cue).collect()
}

fn expand(macros: &[Macro], id: &str, offset: u64, depth: usize, out: &mut Vec<(Cue, (u64, usize))>) {
    let Some(m) = find(macros, id).filter(|_| depth < MAX_DEPTH) else {
        return;
    };
    let mut items: Vec<&Item> = m.items.iter().collect();
    items.sort_by_key(|i| (i.at_ms, i.track));
    for item in items {
        let at_ms = offset + item.at_ms;
        match &item.step {
            Step::Action { action, args } => {
                if let Some(action) = Catalog::get().action(action) {
                    let cue = Cue {
                        at_ms,
                        wire: action.wire(args),
                    };
                    out.push((cue, (at_ms, item.track)));
                }
            }
            Step::Macro { id } => expand(macros, id, at_ms, depth + 1, out),
        }
    }
}

// ---- pad ----------------------------------------------------------------------------

pub const MAX_PAD_SIDE: usize = 8;

/// Buttons that play macros, in pages of `cols` × `rows`. A Stream Deck or
/// similar can show the same pages key for key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pad {
    pub cols: usize,
    pub rows: usize,
    pub pages: Vec<PadPage>,
    /// The page on screen.
    pub page: usize,
}

impl Default for Pad {
    /// The size of a Stream Deck MK.2.
    fn default() -> Self {
        Self {
            cols: 5,
            rows: 3,
            pages: vec![PadPage::named("Page 1".into())],
            page: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PadPage {
    pub name: String,
    /// Left to right, then top to bottom. May be shorter than the grid.
    pub keys: Vec<PadKey>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PadKey {
    pub macro_id: Option<String>,
    /// Shown in place of the macro's name.
    pub label: Option<String>,
}

impl PadPage {
    pub fn named(name: String) -> Self {
        Self { name, keys: vec![] }
    }

    pub fn key(&self, index: usize) -> Option<&PadKey> {
        self.keys.get(index)
    }

    pub fn key_mut(&mut self, index: usize) -> &mut PadKey {
        if self.keys.len() <= index {
            self.keys.resize_with(index + 1, PadKey::default);
        }
        &mut self.keys[index]
    }
}

impl Pad {
    pub fn size(&self) -> (usize, usize) {
        (self.cols.clamp(1, MAX_PAD_SIDE), self.rows.clamp(1, MAX_PAD_SIDE))
    }

    pub fn current(&self) -> usize {
        self.page.min(self.pages.len().saturating_sub(1))
    }

    /// Takes a deleted macro off every key.
    pub fn forget(&mut self, macro_id: &str) {
        for key in self.pages.iter_mut().flat_map(|p| &mut p.keys) {
            if key.macro_id.as_deref() == Some(macro_id) {
                *key = PadKey::default();
            }
        }
    }
}

/// Takes a deleted macro out of the macros that play it.
pub fn forget(macros: &mut [Macro], id: &str) {
    for m in macros {
        m.items
            .retain(|item| !matches!(&item.step, Step::Macro { id: called } if called == id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(at_ms: u64, track: usize, id: &str, args: &[(&str, &str)]) -> Item {
        Item::new(
            at_ms,
            track,
            Step::Action {
                action: id.into(),
                args: args.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            },
        )
    }

    fn call(at_ms: u64, id: &str) -> Item {
        Item::new(at_ms, 0, Step::Macro { id: id.into() })
    }

    fn named(id: &str, items: Vec<Item>) -> Macro {
        Macro {
            id: id.into(),
            name: id.into(),
            items,
            ..Default::default()
        }
    }

    fn names(cues: &[Cue]) -> Vec<(u64, String)> {
        cues.iter().map(|c| (c.at_ms, c.wire.name.clone())).collect()
    }

    #[test]
    fn nested_macros_play_at_their_offset() {
        let macros = vec![
            named(
                "intro",
                vec![
                    action(500, 0, "media.play", &[("player", "ddr1")]),
                    call(1000, "key"),
                    action(0, 1, "switcher.preview", &[("value", "input2")]),
                ],
            ),
            named(
                "key",
                vec![
                    action(0, 0, "switcher.auto", &[("layer", "_dsk1")]),
                    action(2000, 0, "switcher.auto", &[("layer", "_dsk1")]),
                ],
            ),
        ];
        assert_eq!(
            names(&schedule(&macros, "intro")),
            [
                (0, "main_b_row_named_input".into()),
                (500, "ddr1_play".into()),
                (1000, "main_dsk1_auto".into()),
                (3000, "main_dsk1_auto".into()),
            ]
        );
        assert_eq!(length_ms(&macros, "intro"), 3000);
        assert_eq!(macros[0].items[1].length_ms(&macros), 2000);
    }

    #[test]
    fn same_time_goes_in_track_order() {
        let macros = vec![named(
            "m",
            vec![
                action(100, 2, "media.stop", &[("player", "ddr2")]),
                action(100, 0, "media.stop", &[("player", "ddr1")]),
            ],
        )];
        assert_eq!(
            names(&schedule(&macros, "m")),
            [(100, "ddr1_stop".into()), (100, "ddr2_stop".into())]
        );
    }

    #[test]
    fn cycles_are_refused_and_survived() {
        let mut macros = vec![
            named("a", vec![call(0, "b")]),
            named("b", vec![call(0, "c")]),
            named("c", vec![]),
        ];
        assert!(can_call(&macros, "a", "c"));
        assert!(!can_call(&macros, "c", "a"));
        assert!(!can_call(&macros, "a", "a"));
        // A file edited by hand can still hold a loop.
        macros[2].items.push(call(10, "a"));
        assert!(schedule(&macros, "a").is_empty());
        assert!(length_ms(&macros, "a") < 1000);
    }

    #[test]
    fn unknown_actions_are_skipped() {
        let macros = vec![named(
            "m",
            vec![
                action(0, 0, "no.such.action", &[]),
                action(5, 0, "record.start", &[]),
            ],
        )];
        assert_eq!(names(&schedule(&macros, "m")), [(5, "record_start".into())]);
        assert!(macros[0].items[0].is_broken(&macros));
    }

    #[test]
    fn deleting_a_macro_removes_its_calls() {
        let mut macros = vec![named("a", vec![call(0, "b"), action(5, 0, "record.start", &[])])];
        forget(&mut macros, "b");
        assert_eq!(macros[0].items.len(), 1);
        let mut pad = Pad::default();
        pad.pages[0].key_mut(3).macro_id = Some("b".into());
        pad.forget("b");
        assert_eq!(pad.pages[0].keys[3], PadKey::default());
    }

    #[test]
    fn names_count_up() {
        let macros = vec![Macro::named("Macro 4".into()), Macro::named("Intro".into())];
        assert_eq!(next_name(&macros), "Macro 5");
        assert_eq!(next_name(&[]), "Macro 1");
    }

    #[test]
    fn saved_macros_read_back() {
        let m = named(
            "m",
            vec![
                call(250, "x"),
                action(0, 1, "audio.mute", &[("channel", "input2")]),
            ],
        );
        let json = serde_json::to_string(&m).unwrap();
        assert!(json.contains(r#""type":"macro","macro":"x""#), "{json}");
        assert_eq!(serde_json::from_str::<Macro>(&json).unwrap(), m);
    }
}
