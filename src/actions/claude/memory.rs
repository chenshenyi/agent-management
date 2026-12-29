//! agent 會讀到的說明檔（`CLAUDE.md` 與 rules）與 Claude Code 存下的記憶：列出、讀、改、移到垃圾桶。
//! 只碰 [`list`] 列得出來的檔案；它們不在本程式的 XDG 位置，是使用者自己要改的。

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::iter;
use std::path::{Path, PathBuf};

use crate::actions::session::{self, Launch};
use crate::actions::{Context, fileops, main_folder};
use crate::model::session::Session;
use crate::model::session::claude::config_directory;
use am_chat::transcripts::folder_name;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::files;

/// 功能目錄裡的代號
pub const PLUGIN: &str = "memory";

const NAMES: [&str; 2] = ["CLAUDE.md", "CLAUDE.local.md"];
/// rules 裡最多往下找幾層
const DEPTH: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// 每個資料夾都會讀到的
    Everywhere,
    /// 上層資料夾的
    Above,
    /// 這個資料夾自己的
    Here,
    /// 裡面的資料夾的：agent 讀那個資料夾的檔案時才會讀到
    Inside,
    /// Claude Code 自己存下的
    Memory,
}

impl Kind {
    /// `--json` 裡的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Everywhere => "everywhere",
            Self::Above => "above",
            Self::Here => "here",
            Self::Inside => "inside",
            Self::Memory => "memory",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Everywhere => tr("For every folder"),
            Self::Above => tr("From the folders above"),
            Self::Here => tr("This folder"),
            Self::Inside => tr("Folders inside (read when the agent works there)"),
            Self::Memory => tr("Remembered by Claude Code"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Note {
    pub kind: Kind,
    pub path: PathBuf,
    /// 從哪個資料夾找到的；上層的每一層、每份記憶各是一個
    pub base: PathBuf,
    /// 顯示用的：在這個資料夾裡的是相對路徑，其他的是檔名或帶資料夾名稱
    pub label: String,
}

/// `folder` 裡全部的 `.md`，往下找
fn markdown(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for path in fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            if depth > 0 {
                found.extend(markdown(&path, depth.saturating_sub(1)));
            }
        } else if path.extension().is_some_and(|one| one == "md") {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// 一個資料夾自己帶的說明檔
fn own(folder: &Path) -> Vec<PathBuf> {
    let claude = folder.join(".claude");
    let mut found: Vec<PathBuf> = NAMES.iter().map(|name| folder.join(name)).collect();
    found.push(claude.join("CLAUDE.md"));
    found.retain(|path| path.is_file());
    found.extend(markdown(&claude.join("rules"), DEPTH));
    found
}

fn relative(path: &Path, folder: &Path) -> String {
    path.strip_prefix(folder).unwrap_or(path).display().to_string()
}

/// 記憶跟著對話的工作目錄；worktree 用主要 checkout 的。每個是（放記憶的資料夾、檔案）
fn memories(context: &Context, directory: &Path) -> Vec<(PathBuf, PathBuf)> {
    let projects = config_directory(&context.local.home).join("projects");
    let folders = BTreeSet::from([directory.to_path_buf(), main_folder(directory)]);
    let bases = folders.iter().map(|one| projects.join(folder_name(one)).join("memory"));
    bases.flat_map(|base| markdown(&base, DEPTH).into_iter().map(move |path| (base.clone(), path))).collect()
}

/// 在 `directory` 開的 agent 會讀到的；照讀的範圍由大到小
pub fn list(context: &Context, directory: &Path) -> Outcome<Vec<Note>> {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let global = config_directory(&context.local.home);
    let mut found = Vec::new();
    let everywhere = iter::once(global.join("CLAUDE.md")).filter(|path| path.is_file());
    for path in everywhere.chain(markdown(&global.join("rules"), DEPTH)) {
        found.push(Note { kind: Kind::Everywhere, base: global.clone(), label: relative(&path, &global), path });
    }
    let above: Vec<&Path> = directory.ancestors().skip(1).collect();
    for folder in above.into_iter().rev() {
        let paths = own(folder).into_iter().filter(|path| !path.starts_with(&global));
        let name = folder.file_name().map_or_default(|name| name.to_string_lossy().into_owned());
        found.extend(paths.map(|path| {
            let label = Path::new(&name).join(relative(&path, folder)).display().to_string();
            Note { kind: Kind::Above, path, base: folder.to_path_buf(), label }
        }));
    }
    let here = own(&directory);
    let (all, _) = files::all(&directory);
    let inside =
        all.iter().filter(|path| Path::new(path).file_name().is_some_and(|name| NAMES.iter().any(|one| name == *one)));
    let inside: Vec<PathBuf> = inside.map(|path| directory.join(path)).filter(|path| !here.contains(path)).collect();
    for (kind, paths) in [(Kind::Here, here), (Kind::Inside, inside)] {
        found.extend(paths.into_iter().map(|path| Note {
            kind,
            base: directory.clone(),
            label: relative(&path, &directory),
            path,
        }));
    }
    for (base, path) in memories(context, &directory) {
        let label = path.file_name().map_or_default(|name| name.to_string_lossy().into_owned());
        found.push(Note { kind: Kind::Memory, path, base, label });
    }
    Ok(found)
}

/// 照完整路徑或清單上的名稱找
pub fn find(context: &Context, directory: &Path, wanted: &str) -> Outcome<Note> {
    let mut all = list(context, directory)?;
    let index = all.iter().position(|one| one.path == Path::new(wanted) || one.label == wanted);
    index.map(|index| all.swap_remove(index)).ok_or_else(|| {
        Problem::Refused(trf!("{wanted} is not one of the files Claude Code reads for this folder", wanted))
    })
}

impl Note {
    /// 在 [`Self::base`] 裡的相對路徑
    pub fn relative(&self) -> String {
        relative(&self.path, &self.base)
    }
}

pub fn remove(note: &Note) -> Outcome {
    fileops::move_to_trash(&note.path)
}

/// 開一個空的 `CLAUDE.md`，回傳它；已經有就拒絕
pub fn create(directory: &Path) -> Outcome<Note> {
    let folder = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let label = fileops::create_file(&folder, "", "CLAUDE.md")?;
    Ok(Note { kind: Kind::Here, path: folder.join(&label), base: folder, label })
}

/// 這個資料夾還沒有自己的 `CLAUDE.md`
pub fn missing(notes: &[Note]) -> bool {
    !notes.iter().any(|one| one.kind == Kind::Here && one.path.ends_with("CLAUDE.md"))
}

/// 開一個 session 請 agent 讀整個資料夾、寫一份 `CLAUDE.md`（Claude Code 的 `/init`，用額度）
pub fn generate(context: &Context, directory: &Path) -> Outcome<(Session, Launch)> {
    match fs::symlink_metadata(directory.join("CLAUDE.md")) {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        _ => return Err(Problem::Refused(tr("This folder already has a CLAUDE.md").to_owned())),
    }
    let made = session::create(context, directory, tr("Write CLAUDE.md"), "")?;
    let launch = session::dispatch(context, &made, "/init", &[])?;
    Ok((made, launch))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::{Kind, create, find, list, missing};
    use crate::actions::Context;
    use crate::model::session::claude::config_directory;
    use am_chat::transcripts::folder_name;

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn files_are_listed_from_the_widest_to_the_closest() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let context = Context::at(&top);
        let shop = top.join("work/shop");
        put(&top.join("work/CLAUDE.md"), "above");
        put(&shop.join(".claude/rules/code/style.md"), "rule");
        put(&shop.join(".claude/rules/notes.txt"), "not read");
        put(&shop.join("web/CLAUDE.md"), "inside");
        let all = list(&context, &shop).unwrap();
        assert!(missing(&all));
        let shown: Vec<_> = all.into_iter().map(|one| (one.kind, one.label)).collect();
        assert_eq!(
            shown,
            [
                (Kind::Above, "work/CLAUDE.md".to_owned()),
                (Kind::Here, ".claude/rules/code/style.md".to_owned()),
                (Kind::Inside, "web/CLAUDE.md".to_owned()),
            ]
        );
        let made = create(&shop).unwrap();
        assert!(!missing(&list(&context, &shop).unwrap()) && create(&shop).is_err());
        assert_eq!(find(&context, &shop, "CLAUDE.md").unwrap(), made);
        // 清單以外的檔案碰不到
        assert!(find(&context, &shop, shop.join(".claude/rules/notes.txt").to_str().unwrap()).is_err());
        assert!(!folder_name(&shop).contains('/'));
    }

    #[test]
    fn files_with_the_same_name_are_told_apart() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let context = Context::at(&top);
        let shop = top.join("a/a/shop");
        let memory = config_directory(&context.local.home).join("projects").join(folder_name(&shop)).join("memory");
        for file in [top.join("a/CLAUDE.md"), top.join("a/a/CLAUDE.md"), memory.join("one.md"), memory.join("x/one.md")]
        {
            put(&file, "text");
        }
        fs::create_dir_all(&shop).unwrap();
        let all = list(&context, &shop).unwrap();
        let shown: Vec<_> = all.iter().map(|one| (one.base.clone(), one.relative())).collect();
        let file = |base: &Path, name: &str| (base.to_path_buf(), name.to_owned());
        assert_eq!(
            shown,
            [
                file(&top.join("a"), "CLAUDE.md"),
                file(&top.join("a/a"), "CLAUDE.md"),
                file(&memory, "one.md"),
                file(&memory, "x/one.md"),
            ]
        );
    }
}
