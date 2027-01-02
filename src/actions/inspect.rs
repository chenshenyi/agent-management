//! 右側欄的動作：檔案樹、git 狀態與 diff、暫存、commit、開檔案。命令列與視窗共用。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::worktree::jj;
use super::{Context, config, plugins, session};
use crate::system::claude;
use crate::system::config::Config;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::files::{self, Compact, Entry};
use am_explorer::git::changes::{self, Change, Status};
use am_explorer::git::history::{self, Commit};
use am_explorer::git::prompt;
use am_explorer::outline::{Line, outline};
use am_explorer::picture;
use am_explorer::replace::{self, Replacement, Scope};
use am_explorer::search::Query;
use am_git::{changes as worktree, history as commits, remote};

/// 要看的資料夾與它所在的 repo
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub directory: PathBuf,
    /// 不在 git repo 裡是 `None`
    pub top: Option<PathBuf>,
}

impl Target {
    pub fn open(directory: &Path) -> Outcome<Self> {
        let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
        let top = am_git::toplevel(&directory);
        Ok(Self { directory, top })
    }

    /// repo 的根目錄
    pub fn repository(&self) -> Outcome<&Path> {
        self.top.as_deref().ok_or_else(|| Problem::Refused(tr("This is not a git repo").to_owned()))
    }

    /// 資料夾相對 repo 根目錄的前綴（結尾帶 `/`，在根目錄時是空字串）
    fn prefix(&self) -> String {
        let relative = self.top.as_deref().and_then(|top| self.directory.strip_prefix(top).ok());
        let text = relative.map_or_default(|path| path.to_string_lossy().into_owned());
        if text.is_empty() { text } else { format!("{text}/") }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Overview {
    pub branch: String,
    pub changes: Vec<Change>,
}

pub fn status(target: &Target) -> Outcome<Overview> {
    let top = target.repository()?;
    Ok(Overview { branch: worktree::branch(top), changes: changes::parse(&worktree::status(top)?) })
}

/// 看什麼樣的檔案樹
#[derive(Debug, Clone, Default)]
pub struct View {
    pub expanded: BTreeSet<String>,
    pub changed_only: bool,
    pub filter: String,
    /// 只有一個子資料夾的併成 `a/b` 一列（視窗用；命令列一層一列）
    pub compact: bool,
}

/// 檔案樹；路徑相對 `target.directory`。布林值代表清單被上限截掉
pub fn files(target: &Target, view: &View) -> Outcome<(Vec<Entry>, bool)> {
    let prefix = target.prefix();
    let changed: Vec<(String, Status)> = match &target.top {
        Some(_) => status(target)?
            .changes
            .iter()
            .filter_map(|change| Some((change.path.strip_prefix(&prefix)?.to_owned(), change.overall())))
            .collect(),
        None => Vec::new(),
    };
    let statuses = files::statuses(changed.iter().map(|(path, status)| (path.as_str(), *status)));
    let filter = view.filter.trim().to_lowercase();
    if view.changed_only {
        let paths = changed.iter().map(|(path, _)| path.as_str()).filter(|path| path.to_lowercase().contains(&filter));
        return Ok((listed(paths, &statuses, view.compact), false));
    }
    if !filter.is_empty() {
        let (found, truncated) = files::find(&target.directory, &filter);
        return Ok((listed(found.iter().map(String::as_str), &statuses, view.compact), truncated));
    }
    let ignored = |relative: &[String]| {
        let Some(top) = &target.top else {
            return Vec::new();
        };
        let full: Vec<String> = relative.iter().map(|path| format!("{prefix}{path}")).collect();
        let found = worktree::ignored(top, &full);
        found.iter().filter_map(|path| path.strip_prefix(&prefix)).map(str::to_owned).collect()
    };
    let compact = match (view.compact, &target.top) {
        (false, _) => Compact::Never,
        (true, Some(_)) => Compact::Peek,
        (true, None) => Compact::Expanded,
    };
    Ok((files::tree(&target.directory, &view.expanded, &statuses, &ignored, compact), false))
}

/// 只看改動、依名稱找：從路徑清單組出全部展開的樹
fn listed<'path>(
    paths: impl Iterator<Item = &'path str>,
    statuses: &BTreeMap<String, Status>,
    compact: bool,
) -> Vec<Entry> {
    if !compact {
        return files::from_paths(paths, statuses);
    }
    let row = |line: Line| Entry {
        status: statuses.get(&line.path).copied(),
        directory: line.open.is_some(),
        expanded: line.open.is_some(),
        name: line.name,
        depth: line.depth,
        path: line.path,
    };
    outline(paths, |_| false).into_iter().map(row).collect()
}

/// `path` 相對 repo 根目錄，可以是資料夾。改名的檔案要連原路徑一起給，git 才認得出改名
fn with_original(changes: &[Change], path: &str) -> Vec<String> {
    let inside =
        |change: &&Change| change.path.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    let originals = changes.iter().filter(inside).filter_map(|change| change.original.clone());
    originals.chain([path.to_owned()]).collect()
}

/// git 的 diff 原文：畫面上的行與切段用同一份
pub fn diff_bytes(target: &Target, path: &str, staged: bool) -> Outcome<Vec<u8>> {
    let top = target.repository()?;
    let found = status(target)?.changes;
    let untracked = found.iter().any(|change| change.path == path && change.unstaged == Some(Status::Untracked));
    if untracked && !staged {
        return Ok(worktree::diff_untracked(top, path)?.into_bytes());
    }
    worktree::diff(top, &with_original(&found, path), staged)
}

pub fn diff(target: &Target, path: &str, staged: bool) -> Outcome<Vec<am_diff::Line>> {
    Ok(am_diff::parse(&String::from_utf8_lossy(&diff_bytes(target, path, staged)?)))
}

/// `paths` 相對 repo 根目錄；空的代表全部
pub fn stage(target: &Target, paths: &[String]) -> Outcome {
    let top = target.repository()?;
    let paths = if paths.is_empty() { vec![".".to_owned()] } else { paths.to_vec() };
    worktree::stage(top, &paths)
}

pub fn unstage(target: &Target, paths: &[String]) -> Outcome {
    let top = target.repository()?;
    let found = status(target)?.changes;
    let paths = if paths.is_empty() {
        vec![".".to_owned()]
    } else {
        paths.iter().flat_map(|path| with_original(&found, path)).collect()
    };
    worktree::unstage(top, &paths)
}

pub fn commit(target: &Target, message: &str) -> Outcome<String> {
    let top = target.repository()?;
    if message.trim().is_empty() {
        return Err(Problem::Refused(tr("The commit message cannot be empty").to_owned()));
    }
    if !status(target)?.changes.iter().any(|change| change.staged.is_some()) {
        return Err(Problem::Refused(tr("There are no staged changes").to_owned()));
    }
    jj::refuse(top, "jj commit -m <message>")?;
    worktree::commit(top, message)
}

/// 用設定的 App 開檔案：依副檔名；沒指定的純文字檔用 `open.text`，其他照系統預設
pub fn open_file(context: &Context, file: &Path) -> Outcome {
    let extension = file.extension().map_or_default(|one| one.to_string_lossy().to_lowercase());
    let open = &config::config_for(context, file.parent().unwrap_or(file)).open;
    let app =
        open.files.get(&extension).or_else(|| Some(&open.text).filter(|app| !app.is_empty() && is_plain_text(file)));
    let mut command = paths::command("open");
    if let Some(app) = app {
        command.args(["-a", app]);
    }
    let status = command.arg(file).status().map_err(|error| Problem::io(tr("open"), file, &error))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(trf!("Could not open {file}", file = file.display()))) }
}

/// 在 Finder 裡選取這個檔案，確認它在哪裡
pub fn reveal(file: &Path) -> Outcome {
    // `open -R` 對不存在的檔案也可能不報錯
    if !file.exists() {
        return Err(Problem::Refused(trf!("{file} is not there any more", file = file.display())));
    }
    let status = paths::command("open").arg("-R").arg(file).status();
    let status = status.map_err(|error| Problem::io(tr("open"), file, &error))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(trf!("Could not open {file}", file = file.display()))) }
}

/// 中間區看得了：文字、圖片、PDF 或表格
pub fn readable(file: &Path) -> bool {
    file.is_file() && (picture::kind(file).is_some() || am_table::kind(file).is_some() || is_plain_text(file))
}

/// 前 8 KB 沒有 NUL 就當純文字
fn is_plain_text(file: &Path) -> bool {
    let mut head = Vec::new();
    File::open(file).and_then(|opened| opened.take(8192).read_to_end(&mut head)).is_ok_and(|_| !head.contains(&0))
}

/// 這個 repo 的 remote 網頁位址（視窗的按鈕與 `git remote` 共用）；沒有 remote 是錯誤
pub fn remote(target: &Target) -> Outcome<String> {
    remote::web_url(target.repository()?)?
        .ok_or_else(|| Problem::Refused(tr("This repo has no remote that can be opened on the web").to_owned()))
}

/// 用瀏覽器開網址。只收 `http(s)://`：值常來自網站的回答，`open` 也會開檔案與別的 App
pub fn open_url(url: &str) -> Outcome {
    let web = ["https://", "http://"].iter().any(|scheme| url.starts_with(scheme));
    if !web {
        return Err(Problem::Refused(trf!("“{text}” is not a web address", text = url)));
    }
    open_known(url)
}

/// `url` 是檢查過的或寫在程式裡的
pub(super) fn open_known(url: &str) -> Outcome {
    let status =
        paths::command("open").arg(url).status().map_err(|error| Problem::io(tr("open"), Path::new(url), &error))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(trf!("Could not open {url}", url))) }
}

/// 最近的 commit
pub fn log(target: &Target, limit: usize) -> Outcome<Vec<Commit>> {
    Ok(history::parse(&commits::log(target.repository()?, limit)?))
}

/// 一個 commit 的作者、時間與完整訊息
pub fn commit_info(target: &Target, hash: &str) -> Outcome<history::Info> {
    let top = target.repository()?;
    let output = commits::message(top, checked_hash(hash)?)?;
    history::parse_info(&output)
        .ok_or_else(|| Problem::Fatal(tr("Could not understand the output of git show").to_owned()))
}

/// 一個 commit 的改動（不含訊息；merge 跟第一個父節點比）
pub fn commit_patch(target: &Target, hash: &str) -> Outcome<Vec<am_diff::Line>> {
    let top = target.repository()?;
    Ok(am_diff::parse_files(&commits::patch(top, checked_hash(hash)?)?))
}

/// 一個 commit 的訊息與改動
pub fn show(target: &Target, hash: &str) -> Outcome<Vec<am_diff::Line>> {
    let mut lines: Vec<am_diff::Line> =
        commit_info(target, hash)?.lines().iter().map(|line| am_diff::note(line)).collect();
    lines.extend(commit_patch(target, hash)?);
    Ok(lines)
}

fn checked_hash(hash: &str) -> Outcome<&str> {
    if history::is_hash(hash) { Ok(hash) } else { Err(Problem::Refused(trf!("Not a commit hash: {hash}", hash))) }
}

/// 一個 commit 動到的檔案
pub fn commit_files(target: &Target, hash: &str) -> Outcome<Vec<history::FileChange>> {
    let top = target.repository()?;
    Ok(history::parse_files(&commits::files(top, checked_hash(hash)?)?))
}

/// 一個 commit 裡單一檔案的改動；`path` 也可以是在這個 commit 被改掉的舊名稱
pub fn show_file(target: &Target, hash: &str, path: &str) -> Outcome<Vec<am_diff::Line>> {
    let top = target.repository()?;
    let found = commit_files(target, hash)?;
    let paths: Vec<String> = found
        .iter()
        .find(|one| one.path == path)
        .or_else(|| found.iter().find(|one| one.original.as_deref() == Some(path)))
        .map(|one| one.original.iter().cloned().chain([one.path.clone()]).collect())
        .ok_or_else(|| Problem::Refused(trf!("This commit does not touch {path}", path)))?;
    Ok(am_diff::parse(&commits::patch_of(top, checked_hash(hash)?, &paths)?))
}

/// 搜尋資料夾裡取代；`write` 為假時只算。`expected` 是預覽時的總數，不一樣就不改
pub fn replace(
    target: &Target,
    query: &Query,
    scope: Scope<'_>,
    expected: Option<usize>,
    write: bool,
) -> Outcome<Replacement> {
    let preview = replace::replace(&target.directory, query, scope, false).map_err(Problem::Refused)?;
    if !write {
        return Ok(preview);
    }
    if expected.is_some_and(|count| count != preview.total()) {
        return Err(Problem::Refused(tr("A file changed after the preview; please preview again").to_owned()));
    }
    replace::replace(&target.directory, query, scope, true).map_err(Problem::Fatal)
}

/// 產生訊息最久等多久
const MESSAGE_TIMEOUT: Duration = Duration::from_secs(120);
/// 給模型參考寫法的最近標題數
const SUBJECTS: usize = 10;

/// 用 claude 依改動寫一則 commit message。有暫存就只看暫存的，否則看全部
pub fn message(context: &Context, target: &Target) -> Outcome<String> {
    plugins::require(context, "ai-commit")?;
    let top = target.repository()?;
    let found = status(target)?.changes;
    let staged = found.iter().any(|change| change.staged.is_some());
    let files: Vec<String> = found
        .iter()
        .filter(|change| !staged || change.staged.is_some())
        .map(|change| format!("{} {}", change.overall().letter(), change.path))
        .collect();
    if files.is_empty() {
        return Err(Problem::Refused(tr("No changes").to_owned()));
    }
    let mut text = String::from_utf8_lossy(&worktree::diff(top, &[], staged)?).into_owned();
    if !staged {
        for change in found.iter().filter(|change| change.unstaged == Some(Status::Untracked)) {
            text.push_str(&worktree::diff_untracked(top, &change.path)?);
        }
    }
    let input = prompt::input(&commits::subjects(top, SUBJECTS), &files, &text);
    let config = config::config_for(context, top);
    Ok(prompt::clean(&ask(context, &config, config.commit.prompt(), &input)?))
}

/// 用寫 commit 訊息的模型跑一次不帶工具、不存對話、不載入任何自訂設定的 claude
pub fn ask(context: &Context, config: &Config, system: &str, input: &str) -> Outcome<String> {
    let directory = context.local.cache();
    fs::create_dir_all(&directory).map_err(|error| Problem::io(tr("create"), &directory, &error))?;
    let mut command = paths::command(&config.claude.program);
    session::identify(&mut command, &config.claude);
    command
        .args(["--print", "--tools", "", "--no-session-persistence", "--safe-mode", "--strict-mcp-config"])
        .args(["--model", &config.commit.model, "--system-prompt", system])
        // 不在 repo 裡跑：那裡的設定與 CLAUDE.md 跟寫訊息無關
        .current_dir(&directory)
        .env_remove("CLAUDECODE");
    let answer = claude::ask(command, &directory, MESSAGE_TIMEOUT, Some(input)).map_err(Problem::Fatal)?;
    if answer.success {
        return Ok(answer.text);
    }
    let detail = [&answer.problem, &answer.text].map(|said| said.trim()).join("\n");
    Err(Problem::Fatal(trf!("claude could not write the message: {detail}", detail = detail.trim())))
}

#[cfg(test)]
mod tests {
    use super::open_url;

    #[test]
    fn only_web_addresses_are_opened() {
        for bad in ["", "-a", "/etc/hosts", "file:///etc/hosts", "x-apple.systempreferences:a", "javascript:1"] {
            assert!(open_url(bad).unwrap_err().to_string().contains("web address"), "{bad}");
        }
    }
}
