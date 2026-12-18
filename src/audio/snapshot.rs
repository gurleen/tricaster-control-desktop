//! Saved mixer levels that can be faded to.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::taper::FLOOR_DB;
use crate::tricaster::Channel;

/// How far a live level may be from the saved one and still count as a match.
const MATCH_TOLERANCE_DB: f64 = 0.25;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: String,
    pub name: String,
    /// Fade time used when this snapshot is recalled.
    pub fade_ms: u32,
    /// Target level per channel. Channels not listed are left alone on recall.
    pub levels: BTreeMap<Channel, f64>,
}

impl Snapshot {
    pub fn new(name: String, fade_ms: u32, levels: BTreeMap<Channel, f64>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            fade_ms,
            levels,
        }
    }

    pub fn duplicate(&self) -> Self {
        Self::new(format!("{} copy", self.name), self.fade_ms, self.levels.clone())
    }

    /// True when every channel is at its saved level right now.
    pub fn matches(&self, live: impl Fn(&Channel) -> Option<f64>) -> bool {
        let bottom = FLOOR_DB + 1.;
        !self.levels.is_empty()
            && self.levels.iter().all(|(ch, &want)| {
                live(ch).is_some_and(|db| {
                    (db <= bottom && want <= bottom) || (db - want).abs() <= MATCH_TOLERANCE_DB
                })
            })
    }
}

pub fn next_name(snapshots: &[Snapshot]) -> String {
    (snapshots.len() + 1..)
        .map(|n| format!("Snapshot {n}"))
        .find(|name| snapshots.iter().all(|s| s.name != *name))
        .expect("the range is unbounded")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(levels: &[(&str, f64)]) -> Snapshot {
        let levels = levels.iter().map(|(c, db)| (Channel::new(c), *db)).collect();
        Snapshot::new("Snapshot 2".into(), 3000, levels)
    }

    #[test]
    fn matching() {
        let s = snap(&[("input1", -6.), ("input2", -100.)]);
        let live = |a, b| move |ch: &Channel| if ch.as_str() == "input1" { a } else { b };
        assert!(s.matches(live(Some(-6.2), Some(-99.5))));
        assert!(!s.matches(live(Some(-6.5), Some(-100.))));
        assert!(!s.matches(live(Some(-6.), None)));
        assert!(!snap(&[]).matches(|_| Some(0.)));
    }

    #[test]
    fn names_skip_ones_in_use() {
        assert_eq!(next_name(&[]), "Snapshot 1");
        assert_eq!(next_name(&[snap(&[])]), "Snapshot 3");
    }

    #[test]
    fn reads_snapshots_saved_by_the_web_app() {
        let s: Snapshot = serde_json::from_str(
            r#"{"id":"x","name":"Open","fadeMs":1500,"levels":{"input1":-6,"sound":-100}}"#,
        )
        .unwrap();
        assert_eq!(s.fade_ms, 1500);
        assert_eq!(s.levels[&Channel::new("sound")], -100.);
    }
}
