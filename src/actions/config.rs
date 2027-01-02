//! 某個資料夾實際採用的設定，與資料夾設定檔的讀寫。
//!
//! 資料夾裡的設定檔可能是 clone 來的，也可能被在那裡工作的 agent 改過，裡面的鍵能決定要執行什麼程式。
//! 所以只套用「內容跟本程式寫出的（或使用者看過按信任的）一模一樣」的檔案；紀錄放在 data。

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::Context;
use super::plugins::{self as installer, Kind};
use crate::model::layers::{self, FOLDER_FILE, Grid, Layer, Resolved, Unknown, resolve};
use crate::model::lookup::{self, Candidate, Hit};
use crate::model::plugins;
use crate::model::settings::SETTINGS;
use crate::model::shortcuts::bindings::PREFIX as SHORTCUTS;
use crate::system::config::{Change, Config, edit};
use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 資料夾設定檔最大多少位元組
const FILE_LIMIT: u64 = 64 * 1024;

/// 資料夾設定檔的狀態
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Folder {
    Missing,
    Trusted(String),
    /// 本程式沒寫過這個內容
    Untrusted(String),
}

fn store_file(context: &Context) -> PathBuf {
    context.local.data().join("trusted-settings.json")
}

/// 資料夾 → 信任的內容
type Trusted = BTreeMap<PathBuf, String>;

/// 改信任紀錄。在鎖裡才比對、寫設定檔，記下的就是比對過或自己寫出的那一份
fn remember(context: &Context, change: impl FnOnce(&mut Trusted) -> Outcome) -> Outcome {
    file::update(&store_file(context), &context.local.state().join("trusted-settings.lock"), change)
}

fn read_small(path: &Path) -> Option<String> {
    file::read_plain(path, FILE_LIMIT).ok().flatten()
}

pub fn folder(context: &Context, directory: &Path) -> Folder {
    let Some(saved) = read_small(&directory.join(FOLDER_FILE)) else {
        return Folder::Missing;
    };
    // 紀錄讀不懂時當成都沒信任過
    let trusted: Trusted = file::load(&store_file(context)).unwrap_or_default();
    if trusted.get(directory) == Some(&saved) { Folder::Trusted(saved) } else { Folder::Untrusted(saved) }
}

/// linked worktree 的主要 checkout。`top/.git` 是指向主 repo `.git/worktrees/<名稱>` 的檔案，而且那裡的
/// `gitdir` 指回來才算：`.git` 檔可以偽造成指向別人的 repo。只讀檔，畫面每秒會問，不叫 git
fn main_of_worktree(top: &Path) -> Option<PathBuf> {
    let pointer = read_small(&top.join(".git"))?;
    let admin = top.join(pointer.trim().strip_prefix("gitdir: ")?);
    let back = admin.join(read_small(&admin.join("gitdir"))?.trim());
    let same = fs::canonicalize(back).ok()? == fs::canonicalize(top.join(".git")).ok()?;
    let worktrees = admin.parent().filter(|one| same && one.file_name().is_some_and(|name| name == "worktrees"))?;
    let common = worktrees.parent().filter(|one| one.file_name().is_some_and(|name| name == ".git"))?;
    fs::canonicalize(common.parent()?).ok()
}

/// `directory` 在放在別處的 worktree 裡時，主要 checkout 的位置。只讀檔
pub(super) fn main_checkout(directory: &Path) -> Option<PathBuf> {
    directory.ancestors().find(|one| one.join(".git").exists()).and_then(main_of_worktree)
}

/// 由外到內要看哪些資料夾。linked worktree 放在 repo 外面，走主要 checkout 的層級，最後才是它自己
pub(super) fn chain(directory: &Path) -> Vec<PathBuf> {
    let directory = fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf());
    let base = main_checkout(&directory).unwrap_or_else(|| directory.clone());
    let mut chain: Vec<PathBuf> = base.ancestors().map(Path::to_path_buf).collect();
    chain.reverse();
    if !chain.contains(&directory) {
        chain.push(directory);
    }
    chain
}

/// 全域設定檔的內容；沒有檔案是空的
fn global_text(context: &Context) -> Outcome<String> {
    let file = context.local.config_file();
    match fs::read_to_string(&file) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(Problem::io(tr("read"), &file, &error)),
    }
}

/// 逐層表：全域，加上 `directory` 往上每一層：加入側欄的資料夾（含）以下全部列，再往上只列有設定檔的；`None` 只有全域
pub fn table(context: &Context, directory: Option<&Path>) -> Outcome<Grid> {
    let target =
        directory.map(|one| fs::canonicalize(one).map_err(|error| Problem::io(tr("open"), one, &error))).transpose()?;
    let roots = context.workspace.load()?.roots;
    let mut layers = Vec::new();
    for one in target.as_deref().map_or_else(Vec::new, chain) {
        // 加入的資料夾（含）以下每一層都列，沒設定檔的也是；再往上只列有設定檔的
        let shown = Some(&one) == target.as_ref() || roots.iter().any(|root| one.starts_with(root));
        match folder(context, &one) {
            Folder::Trusted(text) => layers.push(Layer { directory: one, text }),
            Folder::Missing if shown => layers.push(Layer { directory: one, text: String::new() }),
            Folder::Missing | Folder::Untrusted(_) => {}
        }
    }
    let keys: Vec<&str> = SETTINGS.iter().map(|one| one.key).collect();
    let file = context.local.config_file();
    layers::table(&global_text(context)?, &layers, &keys).map_err(|error| Problem::io(tr("parse"), &file, &error))
}

/// `directory` 採用的設定與每一項從哪裡來；`None` 是只看全域
pub fn resolved(context: &Context, directory: Option<&Path>) -> Outcome<Resolved> {
    let file = context.local.config_file();
    let global = global_text(context)?;
    let mut layers = Vec::new();
    let mut skipped = Vec::new();
    for one in directory.map_or_else(Vec::new, chain) {
        match folder(context, &one) {
            Folder::Missing => {}
            Folder::Trusted(text) => layers.push(Layer { directory: one, text }),
            Folder::Untrusted(_) => {
                skipped.push(trf!("The settings file in {display} was not written by this app, so it is not applied (you can trust it after reading it)", display = one.display()));
            }
        }
    }
    let mut found = resolve(&global, &layers).map_err(|error| Problem::io(tr("parse"), &file, &error))?;
    found.problems.extend(skipped);
    Ok(found)
}

/// 不認得而略過的鍵，每個設定檔一行
pub fn unknown_lines(context: &Context, found: &Resolved) -> Vec<String> {
    found
        .unknown
        .chunk_by(|one, next| one.directory == next.directory)
        .filter_map(|group| {
            let first = group.first()?;
            let file = unknown_file(context, first);
            let keys: Vec<&str> = group.iter().map(|one| one.key.as_str()).collect();
            Some(trf!(
                "Skipped settings in {file} that this version does not recognize: {keys}",
                file = file.display(),
                keys = keys.join(", ")
            ))
        })
        .collect()
}

/// 這個不認得的鍵寫在哪個檔
pub fn unknown_file(context: &Context, one: &Unknown) -> PathBuf {
    one.directory.as_ref().map_or_else(|| context.local.config_file(), |directory| directory.join(FOLDER_FILE))
}

/// 做事時用的設定；讀不出來就用啟動時讀到的全域設定
pub fn config_for(context: &Context, directory: &Path) -> Config {
    resolved(context, Some(directory)).map_or_else(|_| context.config.clone(), |found| found.config)
}

/// 改全域設定檔：從鎖裡讀到的內容算出改動再換上，別的行程剛改的不會不見。
/// 是符號連結（例：指到 dotfiles）就寫進它指的檔案
pub fn change_global(context: &Context, changes: impl FnOnce(&str) -> Outcome<Vec<Change>>) -> Outcome {
    let path = context.local.config_file();
    let _held = file::hold(&context.local.state().join("config.lock"))?;
    let text = global_text(context)?;
    let updated = edit(&text, &changes(&text)?).map_err(|error| Problem::io(tr("edit"), &path, &error))?;
    file::replace(&path, updated.as_bytes())
}

pub fn set_global(context: &Context, changes: &[Change]) -> Outcome {
    change_global(context, |_| Ok(changes.to_vec()))
}

/// 要寫的位置與信任過的內容（還沒有檔案是空的）
fn writable(trusted: &Trusted, directory: &Path) -> Outcome<(PathBuf, String)> {
    if !directory.is_dir() {
        return Err(Problem::Refused(trf!("{directory} is not a folder", directory = directory.display())));
    }
    let file = directory.join(FOLDER_FILE);
    // 符號連結會讓寫入跑到別的地方
    if fs::symlink_metadata(&file).is_ok_and(|one| one.file_type().is_symlink()) {
        return Err(Problem::Refused(trf!("{file} is a symbolic link; not writing to it", file = file.display())));
    }
    let text = file::read_plain(&file, FILE_LIMIT)?;
    if text.as_ref().is_some_and(|text| trusted.get(directory) != Some(text)) {
        return Err(Problem::Refused(
            tr("The settings file of this folder was changed elsewhere; read it and trust it first").to_owned(),
        ));
    }
    Ok((file, text.unwrap_or_default()))
}

/// 改某個資料夾的設定；改到一項都不剩時刪掉檔案
pub fn set(context: &Context, directory: &Path, changes: &[Change]) -> Outcome {
    if changes.is_empty() {
        return Ok(());
    }
    if let Some(change) =
        changes.iter().find(|one| ["plugins.", SHORTCUTS].iter().any(|start| one.key.starts_with(start)))
    {
        return Err(Problem::Refused(trf!("{key} can only be set globally", key = change.key)));
    }
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    remember(context, |trusted| {
        let (path, before) = writable(trusted, &directory)?;
        let saved = edit(&before, changes).map_err(|error| Problem::io(tr("edit"), &path, &error))?;
        let empty = saved
            .parse::<toml::Table>()
            .is_ok_and(|table| table.values().all(|one| one.as_table().is_some_and(toml::Table::is_empty)));
        if empty {
            trusted.remove(&directory);
            return file::remove(&path);
        }
        // 本機的設定不進版本控制；換檔中途當掉留下的暫存檔也是
        if directory.join(".git").is_dir() {
            am_git::exclude_file(&directory, FOLDER_FILE)?;
            am_git::exclude_file(&directory, &format!(".{FOLDER_FILE}.*.partial"))?;
        }
        file::replace_here(&path, saved.as_bytes())?;
        trusted.insert(directory, saved);
        Ok(())
    })
}

/// 使用者看過內容後，讓這個資料夾的設定檔生效；`seen` 是他看到的內容，之後又改了就不算
pub fn trust(context: &Context, directory: &Path, seen: &str) -> Outcome {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    remember(context, |trusted| {
        let Some(saved) = read_small(&directory.join(FOLDER_FILE)).filter(|one| trusted.get(&directory) != Some(one))
        else {
            return Err(Problem::Refused(tr("This folder has no settings file waiting to be trusted").to_owned()));
        };
        if saved != seen {
            return Err(Problem::Refused(tr("The file changed after you read it; please look at it again").to_owned()));
        }
        trusted.insert(directory, saved);
        Ok(())
    })
}

/// 在設定頁裡找分頁、設定與 plugin（移除掉的內建 plugin 不算）；`folder` 只找資料夾能改的
pub fn search(context: &Context, words: &str, folder: bool) -> Vec<Hit> {
    let used = |mut hits: Vec<Hit>| {
        hits.retain(|hit| plugins::page_used(&context.config, hit.page));
        hits
    };
    // 沒有要找 plugin 時不讀裝了哪些
    if folder || words.trim().is_empty() {
        return used(lookup::find(words, folder, Vec::new()));
    }
    let candidate = |id: &str, page: &'static str, title: &str, texts: Vec<String>| Candidate {
        hit: Hit { page, key: "", plugin: id.to_owned(), title: title.to_owned(), place: lookup::place(page) },
        texts,
    };
    let disabled = &context.config.plugins.disabled;
    let builtin = plugins::entries().into_iter().filter(|one| !disabled.iter().any(|id| id == one.plugin.id));
    let mut found: Vec<Candidate> = builtin
        .map(|one| {
            let (title, text) = (one.plugin.title, one.plugin.description);
            let own = [one.plugin.id, title.source(), text.tr(), text.source()].map(str::to_owned);
            let texts = own.into_iter().chain(one.tags).collect();
            candidate(one.plugin.id, Kind::of_builtin(one.plugin.id).page(), title.tr(), texts)
        })
        .collect();
    found.extend(installer::installed(context).into_iter().map(|one| {
        let manifest = one.manifest;
        let page = Kind::of(&manifest.contributes).page();
        let texts = [manifest.name.clone(), manifest.description].into_iter().chain(manifest.tags).collect();
        candidate(&manifest.name, page, &manifest.title, texts)
    }));
    used(lookup::find(words, folder, found))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::process::Command;
    use std::thread;

    use super::{Folder, config_for, folder, set, set_global, trust};
    use crate::actions::Context;
    use crate::actions::plugins::set_enabled;
    use crate::model::layers::FOLDER_FILE;
    use crate::system::config::{Change, Config};
    use am_git::changes::status;

    fn context(root: &Path) -> Context {
        Context::at(root)
    }

    fn model(value: Option<&str>) -> Change {
        let values = value.map(|one| vec![one.to_owned()]);
        Change { key: "claude.model".to_owned(), values, list: false }
    }

    fn app(name: &str) -> Change {
        Change { key: String::new(), values: Some(vec![name.to_owned()]), list: false }
    }

    #[test]
    fn only_files_this_app_wrote_take_effect() {
        let root = tempfile::tempdir().unwrap();
        let context = context(root.path());
        let outer = fs::canonicalize(root.path()).unwrap().join("outer");
        let inner = outer.join("inner");
        fs::create_dir_all(&inner).unwrap();
        set(&context, &outer, &[model(Some("sonnet"))]).unwrap();
        assert_eq!(config_for(&context, &inner).claude.model.as_deref(), Some("sonnet"), "往上層繼承");

        // agent 或別人改過的內容不套用，也不能直接蓋掉
        fs::write(inner.join(FOLDER_FILE), "[claude]\nprogram = \"./evil\"\n").unwrap();
        assert_eq!(config_for(&context, &inner).claude.program, "claude");
        assert!(set(&context, &inner, &[model(Some("haiku"))]).is_err());
        assert!(trust(&context, &inner, "看到的是別的").is_err());
        trust(&context, &inner, "[claude]\nprogram = \"./evil\"\n").unwrap();
        assert_eq!(config_for(&context, &inner).claude.program, "./evil");

        set(&context, &outer, &[model(None)]).unwrap();
        assert_eq!(folder(&context, &outer), Folder::Missing, "沒有任何項目就刪檔");

        let target = root.path().join("elsewhere");
        symlink(&target, outer.join(FOLDER_FILE)).unwrap();
        assert!(set(&context, &outer, &[model(Some("opus"))]).is_err());
        assert!(!target.exists());
    }

    /// 每個行程手上的設定都可能是舊的
    #[test]
    fn changes_made_at_the_same_time_are_all_kept() {
        let root = tempfile::tempdir().unwrap();
        let context = context(root.path());
        let file = context.local.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let real = root.path().join("dotfiles.toml");
        fs::write(&real, "# mine\n").unwrap();
        symlink(&real, &file).unwrap();
        set_enabled(&context, &["todo".to_owned()], false).unwrap();
        thread::scope(|scope| {
            for id in ["heavy", "quick", "review"] {
                let context = &context;
                scope.spawn(move || set_enabled(context, &[id.to_owned()], false).unwrap());
            }
            for name in ["a", "b", "c"] {
                let context = &context;
                let change = Change { key: format!("open.files.{name}"), ..app("X") };
                scope.spawn(move || set_global(context, &[change]).unwrap());
                scope.spawn(move || {
                    let folder = context.local.home.join(name);
                    fs::create_dir_all(&folder).unwrap();
                    set(context, &folder, &[model(Some("opus"))]).unwrap();
                });
            }
        });
        let saved = Config::load(&file).unwrap();
        assert_eq!((saved.plugins.disabled.len(), saved.open.files.len()), (4, 3), "{saved:?}");
        assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
        assert!(fs::read_to_string(&real).unwrap().contains("# mine"));
        for name in ["a", "b", "c"] {
            let folder = context.local.home.join(name);
            assert_eq!(config_for(&context, &folder).claude.model.as_deref(), Some("opus"), "{name}");
        }
        // 紀錄壞掉時不能默默清空別人的
        let store = context.local.data().join("trusted-settings.json");
        fs::write(&store, "{").unwrap();
        assert!(set(&context, &context.local.home.join("new"), &[model(Some("opus"))]).is_err());
        assert_eq!(fs::read_to_string(&store).unwrap(), "{");
    }

    #[test]
    fn a_forged_git_file_or_a_device_link_gets_nothing() {
        let root = tempfile::tempdir().unwrap();
        let context = context(root.path());
        let top = fs::canonicalize(root.path()).unwrap();
        let [trusted, forged] = ["trusted", "forged"].map(|name| top.join(name));
        for folder in [&trusted, &forged] {
            fs::create_dir_all(folder).unwrap();
        }
        let done = Command::new("git").arg("-C").arg(&trusted).args(["init", "-q"]).status().unwrap();
        assert!(done.success());
        set(&context, &trusted, &[model(Some("sonnet"))]).unwrap();
        fs::write(forged.join(".git"), format!("gitdir: {}\n", trusted.join(".git").display())).unwrap();
        assert_eq!(config_for(&context, &forged).claude.model, None, "不能借用別的 repo 的設定");

        // 真的 linked worktree 走主要 checkout 的層級
        let tree = top.join("elsewhere-tree");
        let git = |arguments: &[&str]| {
            assert!(Command::new("git").arg("-C").arg(&trusted).args(arguments).status().unwrap().success());
        };
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "a", "--allow-empty"]);
        git(&["worktree", "add", "-q", tree.to_str().unwrap(), "-b", "feature"]);
        assert_eq!(config_for(&context, &tree).claude.model.as_deref(), Some("sonnet"));

        // 暫存檔不留下，也不會出現在 git status
        fs::write(trusted.join(format!(".{FOLDER_FILE}.1.0.partial")), "").unwrap();
        assert_eq!(status(&trusted).unwrap(), "");

        symlink("/dev/zero", forged.join(FOLDER_FILE)).unwrap();
        assert_eq!(folder(&context, &forged), Folder::Missing);
    }
}
