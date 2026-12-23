//! 內建的「說明與記憶」分頁：agent 會讀到的 `CLAUDE.md`、rules 與記憶；動作呼叫 `actions::claude::memory`（命令列同一組）。

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::actions::Context;
use crate::actions::claude::memory::{self, Note};
use crate::actions::inspect::{open_file, reveal};
use crate::actions::session::Launch;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Confirm, Field, Method, Plugin, Query, Response, TabRow};

const INTERVAL: Duration = Duration::from_secs(10);

/// 正在改的那一個
struct Edit {
    /// 在哪個資料夾打開的；換到別的資料夾時先收著
    directory: PathBuf,
    note: Note,
    /// 打開時的內容，存的時候比對
    seen: String,
    text: String,
}

pub struct Memory {
    context: Context,
    edit: Option<Edit>,
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

fn row(one: &Note) -> TabRow {
    TabRow {
        id: one.path.display().to_string(),
        text: one.label.clone(),
        depth: 1,
        icon: "file".to_owned(),
        menu: vec![
            button("edit", tr("Edit"), ""),
            button("open", tr("Open in the editor"), ""),
            button("reveal", tr("Show in Finder"), ""),
            button("remove", tr("Move to Trash…"), ""),
        ],
        ..TabRow::default()
    }
}

impl Edit {
    fn show(&self, message: String) -> Response {
        let field = Field {
            id: "text".to_owned(),
            placeholder: tr("Nothing written yet").to_owned(),
            value: self.text.clone(),
            multiline: true,
            tall: true,
            ..Field::default()
        };
        Response {
            fields: vec![field],
            // 每一層都有 `CLAUDE.md`，要看得出是哪一個
            lines: vec![format!("{} · {}", self.note.kind.label(), self.note.label)],
            commands: vec![button("save", tr("Save"), ""), button("cancel", tr("Cancel"), "")],
            message,
            ..Response::default()
        }
    }
}

impl Memory {
    pub const fn new(context: Context) -> Self {
        Self { context, edit: None }
    }

    fn start(&mut self, directory: &Path, note: Note) -> Outcome {
        let seen = memory::read(&note)?;
        self.edit = Some(Edit { directory: directory.to_path_buf(), note, text: seen.clone(), seen });
        Ok(())
    }

    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<Response> {
        let item = query.item.as_deref().unwrap_or_default();
        let get = || memory::find(&self.context, directory, item);
        let mut out = Response::default();
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None | Some("edit") => self.start(directory, get()?)?,
            Some("open") => open_file(&self.context, &get()?.path)?,
            Some("reveal") => reveal(&get()?.path)?,
            Some("new") => self.start(directory, memory::create(directory)?)?,
            Some("set:text") => {
                if let Some(edit) = &mut self.edit {
                    edit.text = query.input.clone().unwrap_or_default();
                }
            }
            Some("save") => {
                if let Some(edit) = &self.edit {
                    memory::write(&edit.note, &edit.seen, &edit.text)?;
                    out.message = trf!("Saved {name}", name = edit.note.label);
                    out.reload = true;
                }
                self.edit = None;
            }
            Some("cancel") => self.edit = None,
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
                memory::remove(&get()?)?;
                out.reload = true;
            }
            Some(action) => return Err(Problem::Refused(trf!("Unknown action: {action}", action))),
        }
        Ok(out)
    }

    fn show(&self, directory: &Path, message: String) -> Outcome<Response> {
        if let Some(edit) = self.edit.as_ref().filter(|one| one.directory == directory) {
            return Ok(edit.show(message));
        }
        let notes = memory::list(&self.context, directory)?;
        let mut rows: Vec<TabRow> = Vec::new();
        let mut last = None;
        for one in &notes {
            if last != Some(one.kind) {
                last = Some(one.kind);
                rows.push(TabRow { text: one.kind.label().to_owned(), tone: "muted".to_owned(), ..TabRow::default() });
            }
            rows.push(row(one));
        }
        let missing = memory::missing(&notes);
        let lines = if missing {
            vec![
                tr("This folder has no CLAUDE.md of its own. Let an agent write one, or start with an empty file.")
                    .to_owned(),
            ]
        } else {
            Vec::new()
        };
        let commands = if missing {
            vec![button("generate", tr("Have an agent write it…"), ""), button("new", tr("Empty file"), "")]
        } else {
            Vec::new()
        };
        Ok(Response { rows, lines, commands, message, ..Response::default() })
    }
}

impl Plugin for Memory {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())?;
        self.context.refresh();
        let failed = |problem: Problem| Response { message: problem.to_string(), ..Response::default() };
        let done = self.act(&directory, query).unwrap_or_else(failed);
        let shown = self.show(&directory, done.message).map_err(|problem| problem.to_string())?;
        Ok(Response { confirm: done.confirm, reload: done.reload, ..shown })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use am_plugin::{Method, Plugin as _, Query, Response};

    use super::Memory;
    use crate::actions::Context;

    fn ask(plugin: &mut Memory, directory: &Path, action: &str, item: &str, input: &str) -> Response {
        let given = |text: &str| Some(text.to_owned()).filter(|one| !one.is_empty());
        let query = Query {
            directory: Some(directory.to_path_buf()),
            action: given(action),
            item: given(item),
            input: Some(input.to_owned()),
            ..Query::default()
        };
        plugin.call(Method::Tab, &query).unwrap()
    }

    #[test]
    fn a_file_is_made_edited_and_listed() {
        let root = tempfile::tempdir().unwrap();
        let folder = fs::canonicalize(root.path()).unwrap().join("shop");
        fs::create_dir_all(&folder).unwrap();
        let mut plugin = Memory::new(Context::at(root.path()));
        let empty = ask(&mut plugin, &folder, "", "", "");
        assert_eq!((empty.commands.len(), empty.rows.len()), (2, 0));
        assert!(ask(&mut plugin, &folder, "generate", "", "").confirm.is_some());

        ask(&mut plugin, &folder, "new", "", "");
        ask(&mut plugin, &folder, "set:text", "", "Use tabs.");
        let saved = ask(&mut plugin, &folder, "save", "", "");
        assert_eq!((saved.message.as_str(), saved.commands.len()), ("Saved CLAUDE.md", 0));
        let texts: Vec<_> = saved.rows.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(texts, ["This folder", "CLAUDE.md"]);

        // 存之前被別人改過：不蓋掉，打的字也還在
        let id = saved.rows[1].id.clone();
        assert_eq!(ask(&mut plugin, &folder, "", &id, "").fields[0].value, "Use tabs.");
        ask(&mut plugin, &folder, "set:text", "", "Mine.");
        fs::write(folder.join("CLAUDE.md"), "Theirs.").unwrap();
        let refused = ask(&mut plugin, &folder, "save", "", "");
        assert!(refused.message.contains("changed") && refused.fields[0].value == "Mine.");
        ask(&mut plugin, &folder, "cancel", "", "");
        assert_eq!(ask(&mut plugin, &folder, "remove", &id, "").confirm.unwrap().item, id);
        assert_eq!(fs::read_to_string(folder.join("CLAUDE.md")).unwrap(), "Theirs.");
    }
}
