//! 內建的「說明與記憶」分頁：agent 會讀到的 `CLAUDE.md`、rules 與記憶，照來源與資料夾列成樹；
//! 看與改都在中間欄（`gui/inspector/viewer/edit.rs`），動作呼叫 `actions::claude::memory`（命令列同一組）。

use std::collections::BTreeSet;
use std::path::Path;

use super::changes::listing::{Shape, fold, list};
use crate::actions::Context;
use crate::actions::claude::memory::{self, Kind, Note};
use crate::actions::edit;
use crate::actions::inspect::{open_file, reveal};
use crate::actions::session::Launch;
use crate::gui::addons::tabs::directory;
use crate::gui::main::view::short;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Confirm, Method, Moved, OpenFile, Plugin, Query, Response, TabRow};

pub struct Memory {
    context: Context,
    /// 收合中的分類與資料夾列（不存）
    closed: BTreeSet<String>,
    /// 上次打開的檔案
    selected: String,
}

/// 可以收合的標題列；`id` 的開頭跟資料夾列一樣，按了走同一條路（[`fold`]）
fn heading(id: String, text: String, count: usize, closed: &BTreeSet<String>) -> TabRow {
    TabRow { expanded: Some(!closed.contains(&id)), id, text, detail: count.to_string(), ..TabRow::default() }
}

impl Memory {
    pub const fn new(context: Context) -> Self {
        Self { context, closed: BTreeSet::new(), selected: String::new() }
    }

    fn open(&mut self, note: Note, edit: bool) -> OpenFile {
        self.selected = note.path.display().to_string();
        OpenFile { path: note.path, edit }
    }

    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<Response> {
        let item = query.item.as_deref().unwrap_or_default();
        // 清單最下面那兩列本身就是動作（檔案的代號是完整路徑，不會撞名）
        let row = matches!(item, "generate" | "new").then_some(item);
        let action = query.action.as_deref().or(row);
        if action.is_none() && (item.is_empty() || fold(&mut self.closed, item)) {
            return Ok(Response::default());
        }
        let get = || memory::find(&self.context, directory, item);
        let mut out = Response::default();
        match action {
            None => out.file = Some(self.open(get()?, false)),
            Some("edit") => out.file = Some(self.open(get()?, true)),
            Some("open") => open_file(&self.context, &get()?.path)?,
            Some("reveal") => reveal(&get()?.path)?,
            Some("new") => out.file = Some(self.open(memory::create(directory)?, true)),
            Some("generate") => {
                out.confirm = Some(Confirm {
                    title: tr("Write CLAUDE.md").to_owned(),
                    text: tr("A new session reads the whole folder and writes a CLAUDE.md with what an agent has to know about it. This uses quota once.").to_owned(),
                    label: tr("Start").to_owned(),
                    action: "confirm-generate".to_owned(),
                    ..Confirm::default()
                });
            }
            Some("confirm-generate") => {
                let (made, launch) = memory::generate(&self.context, directory)?;
                out.message = if launch == Launch::Untrusted {
                    trf!("The folder is not trusted yet; opened “{title}” in a terminal", title = made.title)
                } else {
                    trf!("Started the session “{title}”", title = made.title)
                };
            }
            Some("remove") => {
                let one = get()?;
                out.confirm = Some(Confirm {
                    title: tr("Move to Trash").to_owned(),
                    text: trf!("{name} will be moved to the Trash; agents no longer read it.", name = one.label),
                    label: tr("Move to Trash").to_owned(),
                    action: "confirm-remove".to_owned(),
                    item: one.path.display().to_string(),
                    ..Confirm::default()
                });
            }
            Some("confirm-remove") => {
                let one = get()?;
                memory::remove(&one)?;
                // 中間欄正在看或改的就是它時關掉
                out.moved.push(Moved { from: one.path.display().to_string(), to: String::new() });
            }
            Some(action) => return Err(Problem::Refused(trf!("Unknown action: {action}", action))),
        }
        Ok(out)
    }

    fn file(&self, note: &Note) -> TabRow {
        let id = note.path.display().to_string();
        let mut menu = Vec::new();
        if self.context.enabled(edit::PLUGIN) {
            menu.push(Action::new("edit", tr("Edit")));
        }
        menu.extend([
            Action::new("open", tr("Open in the editor")),
            Action::new("reveal", tr("Show in Finder")),
            Action::new("remove", tr("Move to Trash…")),
        ]);
        let refer = format!("memory:{id}");
        TabRow { selected: id == self.selected, id, icon: "file".to_owned(), menu, refer, ..TabRow::default() }
    }

    /// 同一個分類的：上層的每一層資料夾、好幾份記憶各自一組，同名的檔案才分得開
    fn section(&self, kind: Kind, notes: &[Note]) -> Vec<TabRow> {
        let title = heading(format!("dir:{}", kind.name()), kind.label().to_owned(), notes.len(), &self.closed);
        let closed = title.expanded == Some(false);
        let mut rows = vec![TabRow { strong: true, ..title }];
        if closed {
            return rows;
        }
        let groups: Vec<&[Note]> = notes.chunk_by(|left, right| left.base == right.base).collect();
        let named = kind == Kind::Above || groups.len() > 1;
        for group in groups {
            let Some(base) = group.first().map(|one| &one.base) else {
                continue;
            };
            let scope = format!("{}:{}", kind.name(), base.display());
            if named {
                let text = short(&self.context, base).to_string();
                let row = heading(format!("dir:{scope}"), text, group.len(), &self.closed);
                let hidden = row.expanded == Some(false);
                rows.push(TabRow { depth: 1, icon: "folder".to_owned(), ..row });
                if hidden {
                    continue;
                }
            }
            let files: Vec<(String, &Note)> = group.iter().map(|one| (one.relative(), one)).collect();
            let shape = Shape { tree: true, closed: &self.closed, depth: if named { 2 } else { 1 } };
            let folder = |_: &str| TabRow { icon: "folder".to_owned(), ..TabRow::default() };
            rows.extend(list(shape, &scope, &files, |_, note| self.file(note), folder));
        }
        rows
    }

    fn show(&self, directory: &Path) -> Outcome<Response> {
        let notes = memory::list(&self.context, directory)?;
        let groups = notes.chunk_by(|left, right| left.kind == right.kind);
        let mut rows: Vec<TabRow> =
            groups.filter_map(|group| Some(self.section(group.first()?.kind, group))).flatten().collect();
        let mut shown = Response::default();
        if memory::missing(&notes) {
            let missing =
                tr("This folder has no CLAUDE.md of its own. Let an agent write one, or start with an empty file.");
            let actions = [("generate", tr("Have an agent write it…")), ("new", tr("Empty file"))];
            if rows.is_empty() {
                shown.lines = vec![missing.to_owned()];
                shown.footer = actions.map(|(id, title)| Action::new(id, title)).into();
            } else {
                rows.push(TabRow::note(missing.to_owned()));
                rows.extend(actions.map(|(id, title)| TabRow {
                    id: id.to_owned(),
                    text: title.to_owned(),
                    icon: "file".to_owned(),
                    ..TabRow::default()
                }));
            }
        }
        shown.rows = rows;
        Ok(shown)
    }
}

impl Plugin for Memory {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = directory(query)?;
        self.context.refresh();
        let failed = |problem: Problem| Response { message: problem.to_string(), ..Response::default() };
        let done = self.act(&directory, query).unwrap_or_else(failed);
        let shown = self.show(&directory).map_err(|problem| problem.to_string())?;
        Ok(Response { rows: shown.rows, lines: shown.lines, footer: shown.footer, ..done })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use am_plugin::{Method, Plugin as _, Query, Response};

    use super::Memory;
    use crate::actions::Context;

    fn ask(plugin: &mut Memory, directory: &Path, action: &str, item: &str) -> Response {
        let given = |text: &str| Some(text.to_owned()).filter(|one| !one.is_empty());
        let query = Query {
            directory: Some(directory.to_path_buf()),
            action: given(action),
            item: given(item),
            ..Query::default()
        };
        plugin.call(Method::Tab, &query).unwrap()
    }

    fn drawn(found: &Response) -> Vec<(u32, &str)> {
        found.rows.iter().map(|one| (one.depth, one.text.as_str())).collect()
    }

    #[test]
    fn files_are_listed_as_a_tree_and_opened_in_the_middle() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let folder = top.join("shop");
        for name in ["code/lints.md", "code/rust.md", "repo.md"] {
            let file = folder.join(".claude/rules").join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "text").unwrap();
        }
        fs::write(top.join("CLAUDE.md"), "above").unwrap();
        let mut plugin = Memory::new(Context::at(&top));
        let found = ask(&mut plugin, &folder, "", "");
        let mut rows = drawn(&found);
        // 還沒有自己的 CLAUDE.md：清單最下面是說明與兩個動作
        let offered: Vec<&str> = found.rows.iter().rev().take(2).rev().map(|one| one.id.as_str()).collect();
        assert_eq!((offered, found.footer.len()), (vec!["generate", "new"], 0));
        rows.truncate(rows.len() - 3);
        assert_eq!((rows[0], rows[2]), ((0, "From the folders above"), (2, "CLAUDE.md")));
        assert_eq!(
            rows[3..],
            [(0, "This folder"), (1, ".claude/rules"), (2, "code"), (3, "lints.md"), (3, "rust.md"), (2, "repo.md")]
        );

        // 收合一個資料夾、一個分類
        let code = found.rows[5].id.clone();
        let without_code = ask(&mut plugin, &folder, "", &code);
        assert_eq!(drawn(&without_code)[5..7], [(2, "code"), (2, "repo.md")]);
        let shown = ask(&mut plugin, &folder, "", &found.rows[0].id);
        assert_eq!(drawn(&shown)[..2], [(0, "From the folders above"), (0, "This folder")]);

        // 分頁資料夾以外的也打得開；分頁裡不改
        let above = found.rows[2].id.clone();
        let opened = ask(&mut plugin, &folder, "", &above);
        let file = opened.file.unwrap();
        assert_eq!((file.path, file.edit), (top.join("CLAUDE.md"), false));
        assert!(ask(&mut plugin, &folder, "edit", &above).file.unwrap().edit);
        let made = ask(&mut plugin, &folder, "new", "");
        assert_eq!(made.file.unwrap().path, folder.join("CLAUDE.md"));
        assert!(made.commands.is_empty() && made.rows.iter().any(|one| one.selected));

        assert_eq!(ask(&mut plugin, &folder, "generate", "").message, "");
        assert_eq!(ask(&mut plugin, &folder, "remove", &above).confirm.unwrap().item, above);
        // 清單以外的檔案碰不到
        let outside = top.join("notes.md");
        fs::write(&outside, "x").unwrap();
        let refused = ask(&mut plugin, &folder, "edit", outside.to_str().unwrap());
        assert!(refused.file.is_none() && !refused.message.is_empty());
    }
}
