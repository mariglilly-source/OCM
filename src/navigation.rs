use crate::tr;
use crate::store::{Room, State};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

const DEMO: &str = "demo:";

pub fn folder_key(cwd: &Path) -> String {
    format!(
        "folder:{}",
        cwd.to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase()
    )
}

pub fn folder_title(cwd: &Path) -> String {
    cwd.file_name()
        .unwrap_or_else(|| cwd.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone)]
pub struct ProjectRow {
    pub key: String,
    pub cwd: Option<PathBuf>,
    pub title: String,
}

pub struct SessionRow<'a> {
    pub room: &'a Room,
    pub depth: usize,
    pub has_forks: bool,
}

pub struct ProjectTree<'a> {
    pub project: ProjectRow,
    pub sessions: Vec<SessionRow<'a>>,
}

fn anchor<'a>(room: &'a Room, by_id: &HashMap<&'a str, &'a Room>) -> (&'a Room, Option<&'a str>) {
    let mut top = room;
    let mut parent = None;
    let mut seen = HashSet::from([room.id.as_str()]);
    while let Some(ancestor) = top.forked_from.as_deref().and_then(|id| by_id.get(id)) {
        if !seen.insert(ancestor.id.as_str()) {
            return (room, None);
        }
        if (room.mode == "demo") != (ancestor.mode == "demo") {
            break;
        }
        if parent.is_none() && ancestor.deleted_at.is_none() {
            parent = Some(ancestor.id.as_str());
        }
        top = ancestor;
    }
    (top, parent)
}

pub fn tree(state: &State) -> Vec<ProjectTree<'_>> {
    let by_id: HashMap<_, _> = state
        .rooms
        .iter()
        .map(|room| (room.id.as_str(), room))
        .collect();
    let mut children: HashMap<&str, Vec<&Room>> = HashMap::new();
    let mut groups = Vec::<(ProjectRow, Vec<&Room>)>::new();
    for room in state.rooms.iter().filter(|room| room.deleted_at.is_none()) {
        let (root, parent) = anchor(room, &by_id);
        if let Some(parent) = parent {
            children.entry(parent).or_default().push(room);
            continue;
        }
        let cwd = (root.mode != "demo").then(|| root.cwd.clone());
        let key = cwd
            .as_deref()
            .map(folder_key)
            .unwrap_or_else(|| DEMO.into());
        if let Some(group) = groups.iter_mut().find(|group| group.0.key == key) {
            group.1.push(room);
            continue;
        }
        let title = state
            .projects
            .get(&key)
            .filter(|project| !project.title.is_empty())
            .map(|project| project.title.clone())
            .or_else(|| cwd.as_deref().map(folder_title))
            .unwrap_or_else(|| tr("데모", "Demo").into());
        groups.push((ProjectRow { key, cwd, title }, vec![room]));
    }
    for (key, project) in state
        .projects
        .iter()
        .filter(|(_, project)| !project.removed)
    {
        if !groups.iter().any(|group| &group.0.key == key) {
            groups.push((
                ProjectRow {
                    key: key.clone(),
                    cwd: Some(project.cwd.clone()),
                    title: if project.title.is_empty() {
                        folder_title(&project.cwd)
                    } else {
                        project.title.clone()
                    },
                },
                Vec::new(),
            ));
        }
    }
    groups
        .into_iter()
        .map(|(project, roots)| {
            let mut stack: Vec<_> = roots.into_iter().rev().map(|room| (room, 0)).collect();
            let mut sessions = Vec::new();
            while let Some((room, depth)) = stack.pop() {
                let forks = children.get(room.id.as_str());
                sessions.push(SessionRow {
                    room,
                    depth,
                    has_forks: forks.is_some(),
                });
                if let Some(forks) = forks {
                    stack.extend(forks.iter().rev().map(|room| (*room, depth + 1)));
                }
            }
            ProjectTree { project, sessions }
        })
        .collect()
}

pub fn reveal(state: &mut State, id: &str) -> bool {
    if state.collapsed_projects.is_empty() && state.collapsed_forks.is_empty() {
        return false;
    }
    let Some((project, ancestors)) = tree(state).into_iter().find_map(|group| {
        let index = group.sessions.iter().position(|row| row.room.id == id)?;
        let mut depth = group.sessions[index].depth;
        let mut ancestors = Vec::new();
        for row in group.sessions[..index].iter().rev() {
            if row.depth < depth {
                depth = row.depth;
                ancestors.push(row.room.id.clone());
            }
            if depth == 0 {
                break;
            }
        }
        Some((group.project.key, ancestors))
    }) else {
        return false;
    };
    let mut changed = state.collapsed_projects.remove(&project);
    for id in ancestors {
        changed |= state.collapsed_forks.remove(&id);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: &str, folder: &str, parent: Option<&str>) -> Room {
        Room {
            id: id.into(),
            title: id.into(),
            cwd: folder.into(),
            mode: "live".into(),
            forked_from: parent.map(str::to_owned),
            ..Room::default()
        }
    }

    #[test]
    fn forks_follow_ancestry_and_survive_removing_the_parent() {
        let mut state = State {
            rooms: vec![
                room("grandchild", r"D:\branch", Some("fork")),
                room("fork", r"D:\branch", Some("root")),
                room("root", r"C:\Project", None),
                room("separate", r"c:\project", None),
            ],
            ..State::default()
        };
        let layout = |state: &State| {
            tree(state)
                .into_iter()
                .map(|group| {
                    (
                        group.project.key,
                        group
                            .sessions
                            .into_iter()
                            .map(|row| (row.room.id.clone(), row.depth))
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            layout(&state),
            vec![(
                "folder:c:/project".into(),
                vec![
                    ("root".into(), 0),
                    ("fork".into(), 1),
                    ("grandchild".into(), 2),
                    ("separate".into(), 0)
                ]
            )]
        );
        state.rooms[1].deleted_at = Some("now".into());
        assert_eq!(layout(&state)[0].1[1], ("grandchild".into(), 1));
        state.rooms[1].deleted_at = None;
        state.collapsed_projects.insert("folder:c:/project".into());
        state.collapsed_forks.extend(["root".into(), "fork".into()]);
        assert!(reveal(&mut state, "grandchild"));
        assert!(state.collapsed_projects.is_empty() && state.collapsed_forks.is_empty());
    }

    #[test]
    fn malformed_cycle_does_not_hide_rooms() {
        let state = State {
            rooms: vec![
                room("a", r"C:\Project", Some("b")),
                room("b", r"C:\Project", Some("a")),
            ],
            ..State::default()
        };
        let groups = tree(&state);
        assert_eq!(
            groups[0]
                .sessions
                .iter()
                .map(|row| row.depth)
                .collect::<Vec<_>>(),
            [0, 0]
        );
    }
}
