//! 看一個已經有的 release：說明、附檔，與改它、發出草稿、上傳檔案、刪掉它。

use std::path::PathBuf;

use super::super::super::cards::{age, note, writing};
use super::super::super::heading;
use super::super::{standing, titled};
use crate::actions::approval::attach_files;
use crate::actions::inspect;
use crate::actions::remote::tracker::{Change, Onto};
use crate::model::approval::attached::Attached;
use crate::model::approval::edit::Edit;
use crate::model::plugins::size_text;
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::tracker::release::Release;
use am_plugin::{Action, Field, Prompt, Query, Response, TabRow};

const FILE: &str = "file:";
const NOTES: &str = "notes";
const REVISE: &str = "revise";
const REVISED: &str = "revise-ask";
const DROP: &str = "revise-cancel";
const RENAME: &str = "rename";
const RENAMED: &str = "renamed";
const UPLOAD: &str = "upload";
const PICKED: &str = "picked";
const PUBLISH: &str = "publish-draft";
const DELETE: &str = "delete";

/// 改到一半的說明
#[derive(Debug, Default)]
pub(super) struct Sheet {
    /// 開始改時網站上的，與現在框裡的
    writing: Option<(String, String)>,
    /// 開始改幾次了：晚到的字不會寫進新的一份
    round: u32,
}

impl Sheet {
    /// 代號帶著標籤：晚到的字不會寫到別的 release 上
    fn field(&self, tag: &str) -> String {
        format!("{NOTES}:{}:{tag}", self.round)
    }
}

/// 要送什麼與確認框（標題、內容、按鈕）
type Asked = (Change, (String, String, &'static str));

fn unchanged() -> String {
    tr("Nothing has been changed yet").to_owned()
}

/// 對話框的內容：標題說了標籤沒說的事才放在前面，標籤已經寫在對話框的標題
fn under(one: &Release, text: &str) -> String {
    if titled(one) { format!("{}\n\n{text}", one.title) } else { text.to_owned() }
}

fn on(one: &Release, act: Onto) -> Change {
    Change::OnRelease { tag: one.tag.clone(), title: one.title.clone(), act }
}

fn revised(one: &Release, sheet: &Sheet) -> Result<Asked, String> {
    let (before, text) = sheet.writing.as_ref().ok_or_else(unchanged)?;
    if text.trim() == before.trim() {
        return Err(unchanged());
    }
    if text.trim().is_empty() {
        return Err(tr("Write the notes first").to_owned());
    }
    let edit = Edit { describe: true, ..Edit::default() };
    let change = on(one, Onto::Edit { edit: Box::new(edit), body: text.clone(), before: before.clone() });
    let title = trf!("Save the new notes of {reference}?", reference = one.tag);
    Ok((change, (title, text.clone(), tr("Save changes"))))
}

fn renamed(one: &Release, typed: &str) -> Result<Asked, String> {
    let title = Some(typed.trim()).filter(|title| !title.is_empty() && *title != one.title).ok_or_else(unchanged)?;
    let edit = Edit { title: Some(title.to_owned()), ..Edit::default() };
    let text = under(one, &edit.lines().join("\n"));
    let change = on(one, Onto::Edit { edit: Box::new(edit), body: String::new(), before: String::new() });
    Ok((change, (trf!("Save the changes to {reference}?", reference = one.tag), text, tr("Save changes"))))
}

fn publish(one: &Release, forge: Forge) -> Asked {
    let text = under(one, &one.body);
    let title = trf!("Publish {tag} on {name}?", tag = one.tag, name = forge.name());
    (on(one, Onto::Publish { notes: one.body.clone() }), (title, text, tr("Publish")))
}

/// `typed` 是選到的路徑（JSON 陣列）
fn upload(one: &Release, forge: Forge, typed: &str) -> Result<Asked, String> {
    let paths: Vec<PathBuf> = serde_json::from_str(typed).map_err(|error| error.to_string())?;
    let files = attach_files(&paths).map_err(|problem| problem.to_string())?;
    if let Some(name) = files.iter().map(Attached::name).find(|name| one.assets.iter().any(|old| old.name == *name)) {
        return Err(trf!("This release already has a file called {name}", name));
    }
    let listed = files.iter().map(|file| format!("{}  {}", file.path.display(), size_text(file.size)));
    let text = under(one, &listed.collect::<Vec<_>>().join("\n"));
    let title = trf!("Upload to {tag} on {name}?", tag = one.tag, name = forge.name());
    Ok((on(one, Onto::Upload { files }), (title, text, tr("Upload"))))
}

fn delete(one: &Release, forge: Forge) -> Asked {
    let mut text = under(one, tr("Its notes and the files on it are gone for good."));
    if !one.draft {
        text = format!("{text} {}", trf!("The tag {tag} stays.", tag = one.tag));
    }
    let title = trf!("Delete the release {tag} on {name}?", tag = one.tag, name = forge.name());
    (on(one, Onto::Delete), (title, text, tr("Delete")))
}

/// `busy` 是正在送：按鈕按不下去
pub(super) fn show(one: &Release, forge: Forge, (sheet, busy): (&Sheet, bool), response: &mut Response) {
    response.summary.clone_from(&one.title);
    let facts = [standing(one).unwrap_or_default().to_owned(), one.tag.clone(), one.author.clone(), age(&one.at)];
    response.lines.push(facts.into_iter().filter(|fact| !fact.is_empty()).collect::<Vec<_>>().join(" · "));
    response.more = vec![
        Action::new("web", tr("Open on the web")),
        Action::new(RENAME, tr("Rename…")),
        Action::new(DELETE, tr("Delete…")),
    ];
    if one.draft && forge == Forge::GitHub {
        response.commands = vec![Action::new(PUBLISH, tr("Publish…")).disabled(busy)];
    }
    response.rows = vec![if let Some((_, text)) = &sheet.writing {
        let buttons = vec![
            Action::new(REVISED, tr("Save changes…")).checked(true).disabled(busy),
            Action::new(DROP, tr("Cancel")),
        ];
        let card = writing(NOTES, (&sheet.field(&one.tag), tr("Notes (markdown)"), text), buttons);
        TabRow { field: card.field.map(|field| Field { tall: true, ..field }), ..card }
    } else {
        let words = note(NOTES.to_owned(), &one.author, &one.at, &one.body);
        let body = if words.body.is_empty() { tr("No notes").to_owned() } else { words.body };
        TabRow { body, aside: vec![Action::new(REVISE, tr("Edit"))], ..words }
    }];
    let add = Action::new(UPLOAD, tr("Upload files…")).icon("plus").disabled(busy);
    // 只有這兩樣，不分左右兩欄：窄的時候附檔會被收到另一個分頁
    response.rows.push(TabRow { buttons: vec![add], ..heading(tr("Files"), one.assets.len()) });
    response.rows.extend(one.assets.iter().enumerate().map(|(at, file)| TabRow {
        id: format!("{FILE}{at}"),
        text: file.name.clone(),
        detail: file.size.map_or_default(size_text),
        depth: 1,
        ..TabRow::default()
    }));
}

/// 在瀏覽器打開它或它的一個附檔
fn browse(url: &str, response: &mut Response) {
    if let Err(problem) = inspect::open_url(url) {
        response.message = problem.to_string();
    }
}

/// 改到一半的字；`field` 不是現在這一份的不理會
pub(super) fn typed(sheet: &mut Sheet, tag: &str, field: &str, text: &str) {
    let current = field == sheet.field(tag);
    if let Some((_, writing)) = sheet.writing.as_mut().filter(|_| current) {
        text.clone_into(writing);
    }
}

/// 對正在看的這一個做一件事；要送的回傳給人問，不能送的是原因
pub(super) fn act(
    one: &Release,
    forge: Forge,
    (sheet, query): (&mut Sheet, &Query),
    response: &mut Response,
) -> Option<Result<Asked, String>> {
    let on_row = query.item.as_deref().unwrap_or_default();
    let text = query.input.as_deref().unwrap_or_default();
    let prompt = |title: String, value: &str, action: &str| Prompt {
        title,
        value: value.to_owned(),
        action: action.to_owned(),
        item: one.tag.clone(),
    };
    let Some(wanted) = query.action.as_deref() else {
        let file = on_row.strip_prefix(FILE).and_then(|at| one.assets.get(at.parse::<usize>().ok()?));
        file.inspect(|file| browse(&file.url, response));
        return None;
    };
    match wanted {
        REVISED => return Some(revised(one, sheet)),
        // 選檔案、打字的時候換去看別的了
        RENAMED | PICKED if on_row != one.tag => {}
        RENAMED => return Some(renamed(one, text)),
        PICKED => return Some(upload(one, forge, text)),
        PUBLISH if one.draft => return Some(Ok(publish(one, forge))),
        DELETE => return Some(Ok(delete(one, forge))),
        "web" => browse(&one.url, response),
        REVISE => {
            sheet.round = sheet.round.wrapping_add(1);
            sheet.writing = Some((one.body.clone(), one.body.clone()));
        }
        DROP => sheet.writing = None,
        RENAME => {
            let title = trf!("New title for {reference}", reference = one.tag);
            response.prompt = Some(prompt(title, &one.title, RENAMED));
        }
        UPLOAD => {
            let title = trf!("Files to upload to {tag}", tag = one.tag);
            response.files = Some(prompt(title, "", PICKED));
        }
        _ => {}
    }
    None
}
