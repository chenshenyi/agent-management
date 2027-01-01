//! 把畫面上的東西寫成給 agent 的引用：是什麼、代號或路徑、目前的內容、要改它時用哪個命令。
//! 視窗拖進對話與命令列的 `--refer` 都走 [`resolve`]，送出時才讀內容。
//! 東西上的字（標題、訊息、網址、路徑）一律放進圍欄，不能變成指示。

mod forge;
mod local;
mod stored;
#[cfg(test)]
mod tests;

use std::fmt::{self, Display, Formatter};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::actions::{Context, plugins, session};
use crate::model::session::claude;
use am_chat::quote::fenced;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 代號裡把內容與「在哪個資料夾找」分開；命令列不用打，省略就是 session 的資料夾
const AT: char = '\u{1f}';
/// 一段內容最多帶幾個字
const LIMIT: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    Line,
    Change,
    Commit,
    Todo,
    Quick,
    Queue,
    Memory,
    Request,
    Issue,
    Release,
    Session,
    Web,
    /// 市集 extension 的種類：代號是整個 `<種類>:<代號>`
    Extension,
}

impl Kind {
    const ALL: [Self; 14] = [
        Self::File,
        Self::Folder,
        Self::Line,
        Self::Change,
        Self::Commit,
        Self::Todo,
        Self::Quick,
        Self::Queue,
        Self::Memory,
        Self::Request,
        Self::Issue,
        Self::Release,
        Self::Session,
        Self::Web,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Folder => "folder",
            Self::Line => "line",
            Self::Change => "change",
            Self::Commit => "commit",
            Self::Todo => "todo",
            Self::Quick => "quick",
            Self::Queue => "queue",
            Self::Memory => "memory",
            Self::Request => "mr",
            Self::Issue => "issue",
            Self::Release => "release",
            Self::Session => "session",
            Self::Web => "web",
            Self::Extension => "extension",
        }
    }
}

/// `<種類>:<代號>`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub kind: Kind,
    pub code: String,
}

impl Display for Reference {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if self.kind == Kind::Extension {
            return f.write_str(&self.code);
        }
        write!(f, "{}:{}", self.kind.name(), self.code)
    }
}

impl Reference {
    /// 不認得的種類或沒有代號是 `None`
    pub fn parse(text: &str) -> Option<Self> {
        let (name, code) = text.split_once(':')?;
        let kind = Kind::ALL.into_iter().find(|one| one.name() == name)?;
        (!code.is_empty()).then(|| Self { kind, code: code.to_owned() })
    }

    /// 本程式不認得的種類，但 `kinds`（extension 宣告的）裡有
    pub fn declared(text: &str, kinds: &[String]) -> Option<Self> {
        if let Some(found) = Self::parse(text) {
            return Some(found);
        }
        let (name, code) = text.split_once(':')?;
        let known = !code.is_empty() && !code.contains(AT) && kinds.iter().any(|one| one == name);
        known.then(|| Self { kind: Kind::Extension, code: text.to_owned() })
    }

    /// 分頁的列給的引用：相對路徑以分頁的資料夾 `base` 為準，commit、MR 這類記下在那裡找。
    /// `trusted` 是內建的分頁；市集的 extension 只能指到 `base` 裡面
    pub fn from_row(text: &str, base: &Path, trusted: bool, kinds: &[String]) -> Option<Self> {
        let mut found = Self::declared(text, kinds)?;
        if !trusted && found.code.contains(AT) {
            return None;
        }
        match found.kind {
            Kind::File | Kind::Folder | Kind::Line | Kind::Change => {
                let (area, path) =
                    if found.kind == Kind::Change { local::area(&found.code) } else { (None, found.code.as_str()) };
                let (path, line) = if found.kind == Kind::Line {
                    path.rsplit_once(':').map(|(path, line)| (path, Some(line)))?
                } else {
                    (path, None)
                };
                let path = Path::new(path);
                if !trusted && !confined(base, path) {
                    return None;
                }
                let full = base.join(path).display().to_string();
                let full = line.map_or_else(|| full.clone(), |line| format!("{full}:{line}"));
                found.code = area.map_or_else(|| full.clone(), |area| format!("{}:{full}", area.key()));
            }
            Kind::Commit | Kind::Memory | Kind::Request | Kind::Issue | Kind::Release => {
                if !found.code.contains(AT) {
                    found.code = format!("{}{AT}{}", found.code, base.display());
                }
            }
            Kind::Todo | Kind::Quick | Kind::Queue | Kind::Session | Kind::Web | Kind::Extension => {}
        }
        Some(found)
    }
}

/// 相對路徑、沒有 `..`，存在的話連結也沒有指到外面
fn confined(base: &Path, path: &Path) -> bool {
    let plain = path.components().all(|one| matches!(one, Component::Normal(_) | Component::CurDir));
    plain
        && fs::canonicalize(base.join(path))
            .ok()
            .is_none_or(|real| fs::canonicalize(base).is_ok_and(|top| real.starts_with(top)))
}

/// 一個引用現在的樣子
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// 標籤上的名稱
    pub label: String,
    /// `Icons.of` 認得的圖示名稱
    pub icon: &'static str,
    /// 接在訊息後面送出的內容
    pub text: String,
}

/// 讀這個引用需要的東西：`directory` 是收訊息的 session 的資料夾
struct Ask<'ask> {
    context: &'ask Context,
    directory: &'ask Path,
}

impl Ask<'_> {
    /// 寫給 agent 看的路徑：在 session 的資料夾裡用相對路徑
    fn shown(&self, path: &Path) -> String {
        match path.strip_prefix(self.directory) {
            Ok(inside) if inside.as_os_str().is_empty() => ".".to_owned(),
            Ok(inside) => inside.display().to_string(),
            Err(_outside) => path.display().to_string(),
        }
    }

    /// `代號` 與「在哪個資料夾找」
    fn placed<'code>(&self, code: &'code str) -> (&'code str, PathBuf) {
        code.split_once(AT)
            .map_or_else(|| (code, self.directory.to_path_buf()), |(code, place)| (code, PathBuf::from(place)))
    }

    /// 給 agent 的命令：每一行是接在命令列後面的參數
    fn commands(&self, lines: &[Vec<&str>]) -> Outcome<String> {
        let program = session::command_line(self.context)?;
        let word = |text: &str| {
            let plain = |one: char| one.is_ascii_alphanumeric() || "-_./".contains(one);
            if !text.is_empty() && text.chars().all(plain) { text.to_owned() } else { claude::quote(text) }
        };
        let program = word(&program.to_string_lossy());
        let line =
            |arguments: &Vec<&str>| arguments.iter().fold(program.clone(), |line, one| format!("{line} {}", word(one)));
        Ok(lines.iter().map(line).collect::<Vec<_>>().join("\n"))
    }

    /// 標題、內容的圍欄，有命令就再一個
    fn write(&self, heading: &str, facts: &[(&str, &str)], commands: &[Vec<&str>]) -> Outcome<String> {
        let facts: Vec<String> = facts
            .iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(key, value)| {
                let value = clipped(value);
                if value.contains('\n') { format!("{key}:\n{value}") } else { format!("{key}: {value}") }
            })
            .collect();
        let mut text = format!("{heading}\n{}\n", fenced(&facts.join("\n")));
        if !commands.is_empty() {
            let commands = fenced(&self.commands(commands)?);
            text = format!("{text}{}\n{commands}\n", tr("Commands for it:"));
        }
        Ok(text)
    }
}

fn clipped(text: &str) -> String {
    let text = text.trim_end();
    match text.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}\n…", text.get(..end).unwrap_or(text)),
        None => text.to_owned(),
    }
}

/// 這些 extension 有一個在用才能引用
fn needs(context: &Context, any: &[&str]) -> Outcome {
    if any.iter().any(|one| context.enabled(one)) {
        return Ok(());
    }
    Err(Problem::Refused(trf!("The {name} extension is removed", name = any.join(", "))))
}

fn gone(reference: &Reference) -> Problem {
    Problem::Refused(trf!("{reference} is no longer there", reference = reference.to_string().replace(AT, " ")))
}

/// 現在讀一次。MR、issue 與 release 要連網，在背景執行緒呼叫
pub fn resolve(context: &Context, directory: &Path, reference: &Reference) -> Outcome<Resolved> {
    let ask = Ask { context, directory };
    match reference.kind {
        Kind::File => local::file(&ask, reference),
        Kind::Folder => local::folder(&ask, reference),
        Kind::Line => local::line(&ask, reference),
        Kind::Change => local::change(&ask, reference),
        Kind::Commit => local::commit(&ask, reference),
        Kind::Todo => stored::todo(&ask, reference),
        Kind::Quick => stored::quick(&ask, reference),
        Kind::Queue => stored::queue(&ask, reference),
        Kind::Memory => stored::memory(&ask, reference),
        Kind::Session => stored::session(&ask, reference),
        Kind::Web => stored::web(&ask, reference),
        Kind::Request => forge::request(&ask, reference),
        Kind::Issue => forge::issue(&ask, reference),
        Kind::Release => forge::release(&ask, reference),
        Kind::Extension => stored::extension(&ask, reference),
    }
}

/// 訊息後面接上引用的內容；另外回傳第一個引用的名稱（沒打字就開 session 時當標題）。
/// 任何一個讀不到就整個失敗，不送出舊的
pub fn compose(
    context: &Context,
    directory: &Path,
    draft: &str,
    references: &[Reference],
) -> Outcome<(String, Option<String>)> {
    let mut text = draft.to_owned();
    let mut first = None;
    for one in references {
        let found = resolve(context, directory, one)?;
        first.get_or_insert(found.label);
        text = if text.is_empty() { found.text } else { format!("{}\n\n{}", text.trim_end_matches('\n'), found.text) };
    }
    Ok((text, first))
}

/// 命令列給的 `<種類>:<代號>`
pub fn parse_all(context: &Context, given: &[String]) -> Outcome<Vec<Reference>> {
    let added = plugins::refer_kinds(context);
    let parse = |text: &String| {
        Reference::declared(text, &added).ok_or_else(|| {
            if text.starts_with("bookmark:") {
                return Problem::Refused(plugins::moved_hint().to_owned());
            }
            let own = Kind::ALL.into_iter().map(|one| one.name().to_owned());
            let kinds: Vec<String> = own.chain(added.iter().cloned()).collect();
            let kinds = kinds.join(", ");
            Problem::Refused(trf!("Not a reference: {text}. Write <kind>:<id>, with one of: {kinds}", text, kinds))
        })
    };
    given.iter().map(parse).collect()
}
