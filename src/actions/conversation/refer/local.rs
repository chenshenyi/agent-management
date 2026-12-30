//! 檔案系統與 git 裡的東西：檔案、資料夾、某一行、改動、commit。

use am_explorer::git::changes::Status;
use am_git::changes;
use std::fs;
use std::path::{Path, PathBuf};

use super::{Ask, Reference, Resolved, gone, needs};
use crate::actions::inspect::{self, Target};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_explorer::git::staging::Area;

/// 找某一行時最多讀多大的檔案
const READABLE: u64 = 4 * 1024 * 1024;

/// 改動代號開頭的區塊（`staged:`…）與後面的路徑
pub(super) fn area(code: &str) -> (Option<Area>, &str) {
    let found = [Area::Conflicts, Area::Staged, Area::Unstaged]
        .into_iter()
        .find_map(|area| Some((Some(area), code.strip_prefix(area.key())?.strip_prefix(':')?)));
    found.unwrap_or((None, code))
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |one| one.to_string_lossy().into_owned())
}

/// 正規化上層資料夾；最後一段照原樣，刪掉的檔案與連結本身才指得到
fn locate(ask: &Ask<'_>, path: &str) -> PathBuf {
    let full = ask.directory.join(path);
    let real = full
        .parent()
        .zip(full.file_name())
        .and_then(|(parent, name)| fs::canonicalize(parent).ok().map(|parent| parent.join(name)));
    real.unwrap_or(full)
}

pub(super) fn file(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let path = locate(ask, &reference.code);
    if !path.is_file() {
        return Err(gone(reference));
    }
    let text = ask.write(tr("Referenced file"), &[("path", &ask.shown(&path))], &[])?;
    Ok(Resolved { label: name(&path), icon: "file", text })
}

/// 資料夾；是 git 的工作目錄就帶分支
pub(super) fn folder(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let path = fs::canonicalize(ask.directory.join(&reference.code)).map_err(|_error| gone(reference))?;
    if !path.is_dir() {
        return Err(gone(reference));
    }
    let shown = ask.shown(&path);
    let checkout = am_git::toplevel(&path).is_some_and(|top| top == path);
    let (heading, icon) = match (checkout, path.join(".git").is_file()) {
        (false, _) => (tr("Referenced folder"), "folder"),
        (true, false) => (tr("Referenced repo"), "repository"),
        (true, true) => (tr("Referenced worktree"), "worktree"),
    };
    let branch = if checkout { changes::branch(&path) } else { String::new() };
    let full = path.display().to_string();
    let status = vec!["git", "status", "--dir", &full];
    let commands = if checkout && ask.context.enabled("git") { vec![status] } else { Vec::new() };
    let text = ask.write(heading, &[("path", &shown), ("branch", &branch)], &commands)?;
    Ok(Resolved { label: name(&path), icon, text })
}

/// `路徑:行號`
pub(super) fn line(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &["search"])?;
    let (path, number) = reference.code.rsplit_once(':').ok_or_else(|| gone(reference))?;
    let path = locate(ask, path);
    let size = fs::metadata(&path).map_err(|_error| gone(reference))?.len();
    if size > READABLE {
        return Err(Problem::Refused(tr("The file is too large to quote a line from").to_owned()));
    }
    let bytes = fs::read(&path).map_err(|_error| gone(reference))?;
    let content = String::from_utf8_lossy(&bytes);
    let index = number.parse::<usize>().ok().and_then(|one| one.checked_sub(1));
    let found = index.and_then(|index| content.lines().nth(index)).ok_or_else(|| gone(reference))?;
    let facts = [("path", ask.shown(&path)), ("line", number.to_owned()), ("text", found.to_owned())];
    let facts = facts.each_ref().map(|(key, value)| (*key, value.as_str()));
    let text = ask.write(tr("Referenced line"), &facts, &[])?;
    Ok(Resolved { label: format!("{}:{number}", name(&path)), icon: "search", text })
}

/// `[區塊:]路徑`
pub(super) fn change(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &["git"])?;
    let (wanted, path) = area(&reference.code);
    let full = ask.directory.join(path);
    // 檔案（連同資料夾）刪掉了，從還在的上層找 repo
    let inside = full.ancestors().skip(1).find(|one| one.is_dir()).ok_or_else(|| gone(reference))?;
    let below = full.strip_prefix(inside).map_err(|_error| gone(reference))?;
    let target = Target::open(inside)?;
    let top = target.repository()?.to_path_buf();
    let resolved = target.directory.join(below);
    let relative = resolved.strip_prefix(&top).map_err(|_error| gone(reference))?.display().to_string();
    let found = inspect::status(&target)?.changes.into_iter().find(|one| one.path == relative);
    let found = found.ok_or_else(|| gone(reference))?;
    let staged = found.staged.filter(|_| wanted != Some(Area::Unstaged));
    let unstaged = found.unstaged.filter(|_| wanted != Some(Area::Staged));
    if staged.is_none() && unstaged.is_none() {
        return Err(gone(reference));
    }
    let letter = |one: Option<Status>| one.map_or("", |one| one.letter());
    let place = top.display().to_string();
    let plain = vec!["git", "diff", &relative, "--dir", &place];
    let indexed = vec!["git", "diff", &relative, "--staged", "--dir", &place];
    let commands: Vec<Vec<&str>> = [unstaged.map(|_| plain), staged.map(|_| indexed)].into_iter().flatten().collect();
    let shown = ask.shown(&full);
    let facts = [("path", shown.as_str()), ("staged", letter(staged)), ("unstaged", letter(unstaged))];
    let text = ask.write(tr("Referenced change"), &facts, &commands)?;
    Ok(Resolved { label: name(&full), icon: "git", text })
}

/// 最多列幾個改到的檔案
const LISTED: usize = 100;

pub(super) fn commit(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &["git", "blame"])?;
    let (hash, place) = ask.placed(&reference.code);
    let target = Target::open(&place)?;
    let info = inspect::commit_info(&target, hash)?;
    let mut files: Vec<String> = inspect::commit_files(&target, hash)?
        .iter()
        .map(|one| format!("{} {}", one.status.letter(), one.path))
        .collect();
    if files.len() > LISTED {
        files.truncate(LISTED);
        files.push("…".to_owned());
    }
    let author = format!("{} {}", info.author, info.date);
    let top = target.repository()?.display().to_string();
    let facts = [
        ("repo", top.clone()),
        ("hash", info.hash.clone()),
        ("author", author),
        ("message", info.message.clone()),
        ("files", files.join("\n")),
    ];
    let facts = facts.each_ref().map(|(key, value)| (*key, value.as_str()));
    let text = ask.write(tr("Referenced commit"), &facts, &[vec!["git", "show", &info.hash, "--dir", &top]])?;
    let short: String = info.hash.chars().take(7).collect();
    let subject = info.message.lines().next().unwrap_or_default();
    Ok(Resolved { label: format!("{short} {subject}"), icon: "git", text })
}
