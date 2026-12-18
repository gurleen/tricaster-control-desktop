//! Folders that group macros in the editor and on the pad's list. Folders can
//! hold folders. A macro or folder whose folder is gone shows at the top level.

use serde::{Deserialize, Serialize};

use super::{Macro, new_id};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// The folder it's in; none for the top level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Shown open in the lists.
    pub open: bool,
}

impl Default for Folder {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            parent: None,
            open: true,
        }
    }
}

impl Folder {
    pub fn named(name: String, parent: Option<String>) -> Self {
        Self {
            name,
            parent,
            ..Default::default()
        }
    }
}

pub fn folder_name(f: &Folder) -> &str {
    if f.name.trim().is_empty() {
        "Untitled Folder"
    } else {
        &f.name
    }
}

pub fn find_folder<'a>(folders: &'a [Folder], id: &str) -> Option<&'a Folder> {
    folders.iter().find(|f| f.id == id)
}

/// Whether `id` is `ancestor` or somewhere inside it. Follows the stored
/// parents, so it stops on a loop in a hand-edited file.
pub fn is_within(folders: &[Folder], id: &str, ancestor: &str) -> bool {
    let mut at = Some(id);
    for _ in 0..=folders.len() {
        match at {
            Some(id) if id == ancestor => return true,
            Some(id) => at = find_folder(folders, id).and_then(|f| f.parent.as_deref()),
            None => return false,
        }
    }
    false
}

/// The folder a macro shows in.
pub fn macro_parent<'a>(folders: &[Folder], m: &'a Macro) -> Option<&'a str> {
    m.folder
        .as_deref()
        .filter(|id| find_folder(folders, id).is_some())
}

/// The folder a folder shows in. A folder in a loop shows at the top level.
pub fn folder_parent<'a>(folders: &[Folder], f: &'a Folder) -> Option<&'a str> {
    f.parent
        .as_deref()
        .filter(|p| find_folder(folders, p).is_some() && !is_within(folders, p, &f.id))
}

/// "New Folder", or "New Folder 2" and so on if that's taken alongside it.
pub fn next_folder_name(folders: &[Folder], parent: Option<&str>) -> String {
    let taken = |name: &str| {
        folders
            .iter()
            .any(|f| folder_parent(folders, f) == parent && f.name == name)
    };
    (1..)
        .map(|n| match n {
            1 => "New Folder".to_string(),
            n => format!("New Folder {n}"),
        })
        .find(|name| !taken(name))
        .unwrap_or_default()
}

/// Where the folder is, from the top: "Show › Openers".
pub fn folder_path(folders: &[Folder], id: &str) -> String {
    let mut names = vec![];
    let mut at = find_folder(folders, id);
    while let Some(f) = at {
        names.push(folder_name(f));
        if names.len() > folders.len() {
            break;
        }
        at = folder_parent(folders, f).and_then(|p| find_folder(folders, p));
    }
    names.reverse();
    names.join(" › ")
}

/// One row of the tree.
#[derive(Clone, Copy, Debug)]
pub enum Entry<'a> {
    Folder(&'a Folder, usize),
    Macro(&'a Macro, usize),
}

/// Folders and macros in the order the lists show them, each folder's
/// folders first, then its macros. What's in a closed folder is left out
/// unless `all`.
pub fn tree<'a>(folders: &'a [Folder], macros: &'a [Macro], all: bool) -> Vec<Entry<'a>> {
    fn walk<'a>(
        folders: &'a [Folder],
        macros: &'a [Macro],
        parent: Option<&str>,
        depth: usize,
        all: bool,
        out: &mut Vec<Entry<'a>>,
    ) {
        for f in folders.iter().filter(|f| folder_parent(folders, f) == parent) {
            out.push(Entry::Folder(f, depth));
            if all || f.open {
                walk(folders, macros, Some(&f.id), depth + 1, all, out);
            }
        }
        for m in macros.iter().filter(|m| macro_parent(folders, m) == parent) {
            out.push(Entry::Macro(m, depth));
        }
    }
    let mut out = vec![];
    walk(folders, macros, None, 0, all, &mut out);
    out
}

/// Macros in the folder and in the folders inside it.
pub fn macro_count(folders: &[Folder], macros: &[Macro], id: &str) -> usize {
    macros
        .iter()
        .filter(|m| macro_parent(folders, m).is_some_and(|p| is_within(folders, p, id)))
        .count()
}

/// Puts a macro in `folder` (none: the top level), just before `before` if
/// that's given, else last.
pub fn move_macro(macros: &mut Vec<Macro>, id: &str, folder: Option<String>, before: Option<&str>) {
    if before == Some(id) {
        return;
    }
    let Some(i) = macros.iter().position(|m| m.id == id) else {
        return;
    };
    let mut m = macros.remove(i);
    m.folder = folder;
    match before.and_then(|b| macros.iter().position(|m| m.id == b)) {
        Some(at) => macros.insert(at, m),
        None => macros.push(m),
    }
}

/// Puts a folder in `parent`, just before `before` if that's given, else
/// last. Refused when `parent` is the folder or inside it.
pub fn move_folder(
    folders: &mut Vec<Folder>,
    id: &str,
    parent: Option<String>,
    before: Option<&str>,
) -> bool {
    if before == Some(id) || parent.as_deref().is_some_and(|p| is_within(folders, p, id)) {
        return false;
    }
    let Some(i) = folders.iter().position(|f| f.id == id) else {
        return false;
    };
    let mut f = folders.remove(i);
    f.parent = parent;
    match before.and_then(|b| folders.iter().position(|f| f.id == b)) {
        Some(at) => folders.insert(at, f),
        None => folders.push(f),
    }
    true
}

/// The index of the next or previous macro in the same folder.
pub fn macro_neighbour(folders: &[Folder], macros: &[Macro], id: &str, down: bool) -> Option<(usize, usize)> {
    let i = macros.iter().position(|m| m.id == id)?;
    let here = macro_parent(folders, &macros[i]);
    let same = |j: &usize| macro_parent(folders, &macros[*j]) == here;
    let j = if down {
        (i + 1..macros.len()).find(same)
    } else {
        (0..i).rev().find(same)
    }?;
    Some((i, j))
}

/// The index of the next or previous folder in the same folder.
pub fn folder_neighbour(folders: &[Folder], id: &str, down: bool) -> Option<(usize, usize)> {
    let i = folders.iter().position(|f| f.id == id)?;
    let here = folder_parent(folders, &folders[i]);
    let same = |j: &usize| folder_parent(folders, &folders[*j]) == here;
    let j = if down {
        (i + 1..folders.len()).find(same)
    } else {
        (0..i).rev().find(same)
    }?;
    Some((i, j))
}

/// Deletes a folder. What was in it moves up to the folder's own folder.
pub fn delete_folder(folders: &mut Vec<Folder>, macros: &mut [Macro], id: &str) {
    let Some(f) = find_folder(folders, id) else {
        return;
    };
    let parent = folder_parent(folders, f).map(str::to_string);
    for f in folders.iter_mut().filter(|f| f.parent.as_deref() == Some(id)) {
        f.parent = parent.clone();
    }
    for m in macros.iter_mut().filter(|m| m.folder.as_deref() == Some(id)) {
        m.folder = parent.clone();
    }
    folders.retain(|f| f.id != id);
}

#[cfg(test)]
mod tests {
    use super::{
        Entry, Folder, Macro, delete_folder, folder_neighbour, folder_path, macro_count, macro_neighbour,
        move_folder, move_macro, next_folder_name, tree,
    };

    fn folder(id: &str, parent: Option<&str>) -> Folder {
        Folder {
            id: id.into(),
            name: id.to_uppercase(),
            parent: parent.map(Into::into),
            open: true,
        }
    }

    fn mac(id: &str, folder: Option<&str>) -> Macro {
        Macro {
            id: id.into(),
            name: id.into(),
            folder: folder.map(Into::into),
            ..Default::default()
        }
    }

    fn rows(folders: &[Folder], macros: &[Macro], all: bool) -> Vec<String> {
        tree(folders, macros, all)
            .iter()
            .map(|e| match e {
                Entry::Folder(f, d) => format!("{d}:{}", f.name),
                Entry::Macro(m, d) => format!("{d}:{}", m.name),
            })
            .collect()
    }

    #[test]
    fn folders_come_first_and_nest() {
        let folders = vec![folder("a", None), folder("b", Some("a"))];
        let macros = vec![mac("top", None), mac("in_b", Some("b")), mac("in_a", Some("a"))];
        assert_eq!(
            rows(&folders, &macros, false),
            ["0:A", "1:B", "2:in_b", "1:in_a", "0:top"]
        );
        assert_eq!(macro_count(&folders, &macros, "a"), 2);
        assert_eq!(folder_path(&folders, "b"), "A › B");
    }

    #[test]
    fn closed_folders_hide_their_contents() {
        let mut folders = vec![folder("a", None)];
        folders[0].open = false;
        let macros = vec![mac("x", Some("a"))];
        assert_eq!(rows(&folders, &macros, false), ["0:A"]);
        assert_eq!(rows(&folders, &macros, true), ["0:A", "1:x"]);
    }

    #[test]
    fn missing_folders_and_loops_fall_back_to_the_top() {
        let folders = vec![folder("a", Some("b")), folder("b", Some("a"))];
        let macros = vec![mac("x", Some("gone"))];
        let shown = rows(&folders, &macros, false);
        assert!(shown.contains(&"0:A".to_string()) && shown.contains(&"0:x".to_string()));
    }

    #[test]
    fn a_folder_cannot_go_inside_itself() {
        let mut folders = vec![folder("a", None), folder("b", Some("a"))];
        assert!(!move_folder(&mut folders, "a", Some("b".into()), None));
        assert!(!move_folder(&mut folders, "a", Some("a".into()), None));
        assert!(move_folder(&mut folders, "b", None, Some("a")));
        assert_eq!(folders[0].id, "b");
        assert_eq!(folders[0].parent, None);
    }

    #[test]
    fn macros_move_between_folders_and_before_others() {
        let mut macros = vec![mac("x", None), mac("y", Some("a")), mac("z", Some("a"))];
        move_macro(&mut macros, "x", Some("a".into()), Some("z"));
        let order: Vec<_> = macros.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(order, ["y", "x", "z"]);
        assert_eq!(macros[1].folder.as_deref(), Some("a"));
        move_macro(&mut macros, "x", None, Some("x"));
        assert_eq!(macros[1].folder.as_deref(), Some("a"));
    }

    #[test]
    fn neighbours_stay_in_the_folder() {
        let folders = vec![folder("a", None), folder("b", None), folder("c", Some("a"))];
        let macros = vec![mac("x", Some("a")), mac("y", None), mac("z", Some("a"))];
        assert_eq!(macro_neighbour(&folders, &macros, "x", true), Some((0, 2)));
        assert_eq!(macro_neighbour(&folders, &macros, "y", true), None);
        assert_eq!(folder_neighbour(&folders, "a", true), Some((0, 1)));
        assert_eq!(folder_neighbour(&folders, "c", false), None);
    }

    #[test]
    fn deleting_a_folder_keeps_what_was_in_it() {
        let mut folders = vec![folder("a", None), folder("b", Some("a")), folder("c", Some("b"))];
        let mut macros = vec![mac("x", Some("b")), mac("y", Some("c"))];
        delete_folder(&mut folders, &mut macros, "b");
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[1].parent.as_deref(), Some("a"));
        assert_eq!(macros[0].folder.as_deref(), Some("a"));
        assert_eq!(macros[1].folder.as_deref(), Some("c"));
    }

    #[test]
    fn new_folder_names_count_up_alongside() {
        let mut folders = vec![Folder::named("New Folder".into(), None)];
        assert_eq!(next_folder_name(&folders, None), "New Folder 2");
        assert_eq!(next_folder_name(&folders, Some("x")), "New Folder");
        folders.push(Folder::named("New Folder 2".into(), None));
        assert_eq!(next_folder_name(&folders, None), "New Folder 3");
    }

    #[test]
    fn a_macro_without_a_folder_saves_without_one() {
        let json = serde_json::to_string(&mac("x", None)).unwrap();
        assert!(!json.contains("folder"));
        let back: Macro = serde_json::from_str(&json).unwrap();
        assert_eq!(back.folder, None);
        let json = serde_json::to_string(&mac("x", Some("a"))).unwrap();
        let back: Macro = serde_json::from_str(&json).unwrap();
        assert_eq!(back.folder.as_deref(), Some("a"));
    }
}
