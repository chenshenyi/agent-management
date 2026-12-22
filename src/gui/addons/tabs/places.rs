//! 快速指令與書籤可以放的地方：側欄裡的資料夾、repo 與 worktree。

use std::path::Path;

use crate::actions::{Context, worktree};
use crate::model::workspace::scan::{Kind, Node};
use crate::model::workspace::tree::Snapshot;
use am_core::problem::Outcome;
use am_plugin::Choice;

fn choice(context: &Context, path: &Path, name: &str, depth: u32) -> Choice {
    let home = path.strip_prefix(&context.local.home);
    Choice {
        id: path.display().to_string(),
        text: name.to_owned(),
        detail: home.map_or_else(|_| path.display().to_string(), |rest| format!("~/{}", rest.display())),
        depth,
    }
}

fn add(context: &Context, all: &Snapshot, node: &Node, depth: u32, found: &mut Vec<Choice>) {
    let name = node.path.file_name().unwrap_or_default().to_string_lossy();
    found.push(choice(context, &node.path, &name, depth));
    let inside = depth.saturating_add(1);
    match &node.kind {
        Kind::Folder(children) => children.iter().for_each(|one| add(context, all, one, inside, found)),
        Kind::Repository => {
            let linked = all.worktrees.get(&node.path).into_iter().flatten().filter(|one| one.path != node.path);
            found.extend(linked.map(|one| {
                let folder = one.path.file_name().unwrap_or_default().to_string_lossy();
                choice(context, &one.path, if one.branch.is_empty() { &folder } else { &one.branch }, inside)
            }));
        }
    }
}

/// 照側欄的層級；`except` 是它現在的資料夾
pub fn list(context: &Context, except: &Path) -> Outcome<Vec<Choice>> {
    let all = worktree::snapshot(context)?;
    let mut found = Vec::new();
    for root in &all.roots {
        add(context, &all, root, 0, &mut found);
    }
    let except = except.display().to_string();
    found.retain(|one| one.id != except);
    Ok(found)
}
