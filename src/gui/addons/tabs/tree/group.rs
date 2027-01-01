//! 核可與待辦分頁共用的分組：資料夾 → 提出它的 session → 項目，每一層都可以收合。
//! 資料夾寫相對路徑、不再分層，項目照原本的順序（樹的模型會重排，所以不走它）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::actions::Context;
use am_plugin::TabRow;

/// 一個項目屬於哪裡
#[derive(Debug, Clone, Copy)]
pub(in super::super) struct Place<'a> {
    pub directory: &'a Path,
    /// 資料夾是放在別處的 worktree 時，主要 repo 的位置
    pub repository: Option<&'a Path>,
    pub session: Option<&'a str>,
}

/// 收起來的列；沒記的都是展開的
#[derive(Debug, Default)]
pub(in super::super) struct Tree {
    folded: BTreeSet<String>,
}

/// 資料夾那一列的名稱：底下的寫相對路徑，別處的 worktree 前面加 repo 名稱
fn folder_name(directory: &Path, base: &Path, repository: Option<&Path>) -> String {
    let name = |path: &Path| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
    match directory.strip_prefix(base) {
        Ok(relative) if relative.as_os_str().is_empty() => name(base),
        Ok(relative) => relative.display().to_string(),
        Err(_) => repository.map_or_else(|| name(directory), |one| format!("{} · {}", name(one), name(directory))),
    }
}

impl Tree {
    /// 是不是資料夾或 session 那一列
    pub(in super::super) fn is_branch(id: &str) -> bool {
        id.starts_with("folder:") || id.starts_with("session:")
    }

    pub(in super::super) fn toggle(&mut self, id: &str) {
        if !self.folded.remove(id) {
            self.folded.insert(id.to_owned());
        }
    }

    pub(in super::super) fn open(&self, id: &str) -> bool {
        !self.folded.contains(id)
    }

    pub(in super::super) fn branch(&self, id: String, text: String, count: usize, depth: u32) -> TabRow {
        let open = self.open(&id);
        TabRow { depth, ..super::section(id, text, count, open) }
    }

    /// 只有 `base` 自己的就不列資料夾；沒有 session（或它已經移除）的直接放在資料夾底下。
    /// `chosen` 是側欄選到的 session，`draw` 把一個項目畫成幾列
    pub(in super::super) fn rows<T>(
        &self,
        context: &Context,
        base: &Path,
        chosen: Option<&str>,
        items: Vec<(Place<'_>, T)>,
        draw: impl Fn(T, u32) -> Vec<TabRow>,
    ) -> Vec<TabRow> {
        let mut folders: BTreeMap<&Path, Vec<(Place<'_>, T)>> = BTreeMap::new();
        for (place, item) in items {
            folders.entry(place.directory).or_default().push((place, item));
        }
        let alone = folders.keys().all(|one| *one == base);
        let mut found = Vec::new();
        for (folder, inside) in folders {
            if !alone {
                let repository = inside.first().and_then(|(place, _)| place.repository);
                let id = format!("folder:{}", folder.display());
                let text = folder_name(folder, base, repository);
                let open = self.open(&id);
                let header = super::folder(self.branch(id, text.clone(), inside.len(), 0), text, open);
                found.push(header);
                if !open {
                    continue;
                }
            }
            let depth = u32::from(!alone);
            // 照第一次出現的順序；沒有 session 的在最前面
            let mut sessions: Vec<(&str, String, Vec<T>)> = Vec::new();
            let mut gone = BTreeSet::new();
            for (place, item) in inside {
                let Some(id) = place.session.filter(|id| !gone.contains(id)) else {
                    found.extend(draw(item, depth));
                    continue;
                };
                if let Some((_, _, own)) = sessions.iter_mut().find(|(known, ..)| *known == id) {
                    own.push(item);
                } else if let Some(session) = context.store.get(id).ok().flatten() {
                    sessions.push((id, session.title, vec![item]));
                } else {
                    gone.insert(id);
                    found.extend(draw(item, depth));
                }
            }
            for (id, title, own) in sessions {
                let row = format!("session:{}:{id}", folder.display());
                let header = TabRow { selected: chosen == Some(id), ..self.branch(row, title, own.len(), depth) };
                let open = header.expanded == Some(true);
                found.push(header);
                if open {
                    found.extend(own.into_iter().flat_map(|item| draw(item, depth.saturating_add(1))));
                }
            }
        }
        found
    }
}
