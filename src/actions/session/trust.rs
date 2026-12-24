//! Claude Code 信不信任一個資料夾，以及使用者在這裡確認之後替他記下來。
//!
//! 寫的是 Claude Code 自己的 `~/.claude.json`，只動 `projects.<路徑>.hasTrustDialogAccepted`；裡面有帳號與密鑰，
//! 內容不寫進任何訊息。跟本程式的資料夾設定檔（`actions/config.rs`）的信任是兩回事。

use std::env;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use uuid::Uuid;

use crate::actions::Context;
use crate::model::session::Session;
use am_chat::trust;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 專案的檔案超過這個大小就不讀，列成讀不出來
const FILE_LIMIT: u64 = 1024 * 1024;
/// 沒有這個檔案；其他的失敗都列成讀不出來
const MISSING: [ErrorKind; 2] = [ErrorKind::NotFound, ErrorKind::NotADirectory];
/// 最多列出幾項會執行的東西
const ROWS: usize = 40;
const LOCK_STEP: Duration = Duration::from_millis(50);
const LOCK_ATTEMPTS: u32 = 60;

/// 要使用者看過才能信任的內容
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// 會寫進紀錄的資料夾：repo（含它的 worktree）是主要的 checkout，其他就是資料夾自己
    pub folder: PathBuf,
    pub repository: bool,
    /// 資料夾裡會執行東西的設定，一項一行，前面是檔案
    pub runs: Vec<String>,
    /// 那些設定檔的全文；`runs` 會切短，比對有沒有改過要看這個
    contents: Vec<String>,
}

impl Question {
    /// 信任之後會怎樣
    pub fn about(&self) -> String {
        let reach = if self.repository {
            tr("This covers the whole repo and all its worktrees.")
        } else {
            tr("This covers every folder inside it that is not a git repo of its own.")
        };
        format!(
            "{} {reach}",
            tr(
                "Claude Code will follow the settings in this folder, and its hooks and MCP servers can run programs on this computer. Trust it only if you know where its files come from."
            )
        )
    }
}

fn state_file(context: &Context) -> PathBuf {
    let base = env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| context.local.home.clone(), PathBuf::from);
    base.join(".claude.json")
}

/// `directory` 所在的 checkout 與它的主要 checkout；不在 repo 裡時都是 `None`
fn checkouts(directory: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let Some(toplevel) = am_git::toplevel(directory) else {
        return (None, None);
    };
    let listed = am_git::worktrees(directory).unwrap_or_default();
    // submodule 列出來的是主 repo `.git/modules` 裡的位置，Claude Code 認的是 submodule 自己（2026-12-24 實測）
    let known = listed.iter().any(|one| one.path == toplevel);
    let main = listed.into_iter().next().filter(|_| known).map_or_else(|| toplevel.clone(), |one| one.path);
    (Some(toplevel), Some(main))
}

fn accepted(state: &Value, directory: &Path) -> bool {
    let (toplevel, main) = checkouts(directory);
    trust::is_trusted(state, directory, toplevel.as_deref(), main.as_deref())
}

/// Claude Code 信任這個資料夾；讀不到紀錄時當作信任（照常無頭執行）
pub fn trusted(context: &Context, directory: &Path) -> bool {
    let Ok(bytes) = fs::read(state_file(context)) else {
        return true;
    };
    accepted(&serde_json::from_slice(&bytes).unwrap_or_default(), directory)
}

/// 不帶解析的錯誤：它會引用檔案內容
fn unreadable(file: &Path) -> Problem {
    Problem::Refused(trf!(
        "Could not make sense of {file}, so nothing was changed; confirm in a terminal instead",
        file = file.display()
    ))
}

/// 要改之前讀的紀錄：讀不懂就拒絕，不當作信任。還沒有任何專案的是空的
fn records(file: &Path) -> Outcome<Value> {
    let bytes = fs::read(file).map_err(|error| Problem::io(tr("read"), file, &error))?;
    let state: Value = serde_json::from_slice(&bytes).ok().ok_or_else(|| unreadable(file))?;
    match state.as_object().map(|all| all.get("projects")) {
        Some(None) => Ok(json!({ "projects": {} })),
        Some(Some(Value::Object(_))) => Ok(state),
        _ => Err(unreadable(file)),
    }
}

/// 小的一般檔案的內容；太大或不是一般檔案也算讀不出來
fn read_project(file: &Path) -> io::Result<String> {
    let found = fs::metadata(file)?;
    if found.is_file() && found.len() <= FILE_LIMIT {
        return fs::read_to_string(file);
    }
    Err(ErrorKind::InvalidData.into())
}

/// 這些資料夾裡會執行東西的設定；`folder` 底下的檔案寫相對路徑
fn runs(folder: &Path, places: &[&Path]) -> (Vec<String>, Vec<String>) {
    let (mut found, mut contents) = (Vec::new(), Vec::new());
    for place in places {
        for name in [".claude/settings.json", ".claude/settings.local.json", ".mcp.json"] {
            let file = place.join(name);
            let content = read_project(&file);
            if content.as_ref().is_err_and(|error| MISSING.contains(&error.kind())) {
                continue;
            }
            let parse = if name == ".mcp.json" { trust::servers } else { trust::settings };
            let content = content.ok();
            let lines = content.as_deref().and_then(parse);
            contents.extend(content);
            let lines = lines.unwrap_or_else(|| vec![tr("could not be read; look at it yourself").to_owned()]);
            let shown = file.strip_prefix(folder).unwrap_or(&file).display();
            found.extend(lines.iter().map(|line| format!("{shown} — {line}")));
        }
    }
    let more = found.len().saturating_sub(ROWS);
    if more > 0 {
        found.truncate(ROWS);
        found.push(trf!("… and {more} more; look at the files yourself", more));
    }
    (found, contents)
}

/// 信任這個資料夾之前要給使用者看的；已經信任是 `None`。讀不懂紀錄、Claude Code 不會記住的（家目錄）都拒絕
pub fn question(context: &Context, directory: &Path) -> Outcome<Option<Question>> {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    if accepted(&records(&state_file(context))?, &directory) {
        return Ok(None);
    }
    let (toplevel, main) = checkouts(&directory);
    let repository = main.is_some();
    let folder = main.unwrap_or_else(|| directory.clone());
    let home = fs::canonicalize(&context.local.home).unwrap_or_else(|_| context.local.home.clone());
    if home.starts_with(&folder) {
        return Err(Problem::Refused(
            tr("Claude Code does not remember trust for the home folder; confirm it in a terminal each time")
                .to_owned(),
        ));
    }
    // Claude Code 也讀上層資料夾的設定；家目錄（含）以上是使用者自己的
    let limit = toplevel.as_deref().unwrap_or_else(|| Path::new("/"));
    let mut places: Vec<&Path> =
        directory.ancestors().take_while(|one| one.starts_with(limit) && !home.starts_with(one)).collect();
    if !places.contains(&folder.as_path()) {
        places.push(&folder);
    }
    let (runs, contents) = runs(&folder, &places);
    Ok(Some(Question { folder, repository, runs, contents }))
}

/// 在這個資料夾開始之前要不要先問。不能在這裡信任的不問，照原本的在終端機開；讀不懂紀錄的當作信任過
pub fn before_starting(context: &Context, directory: &Path) -> Option<Question> {
    if trusted(context, directory) { None } else { question(context, directory).ok()? }
}

/// 送進這個 session 之前要不要先問。有人在用的不問：背景執行中的會排隊，終端機裡的 Claude Code 自己問過了
pub fn before_sending(context: &Context, session: &Session) -> Option<Question> {
    if context.store.holder(&session.id).ok()?.is_some() {
        return None;
    }
    before_starting(context, &session.directory)
}

/// agent 也能跑命令列，資料夾只能由人信任
pub fn refuse_agents() -> Outcome {
    if env::var_os("CLAUDECODE").is_none() {
        return Ok(());
    }
    Err(Problem::Refused(
        tr("A folder cannot be trusted from inside Claude Code; do it yourself in a terminal or in the window")
            .to_owned(),
    ))
}

/// 使用者看過 `seen` 並確認了：記下信任。之後內容變了就不算，要再看一次
pub fn accept(context: &Context, directory: &Path, seen: &Question) -> Outcome {
    refuse_agents()?;
    match question(context, directory)? {
        None => Ok(()),
        Some(now) if now == *seen => record(&state_file(context), &seen.folder),
        Some(_) => Err(Problem::Refused(
            tr("The settings in this folder changed after you read them; please look at them again").to_owned(),
        )),
    }
}

/// Claude Code 寫這個檔時的鎖：旁邊的 `.claude.json.lock` 資料夾（檔案是連結時，鎖在連結旁邊），10 秒沒更新算過期
/// （2026-12-24，claude 2.1.356 實測）。拿著的時間遠少於 10 秒，所以不用更新
struct Lock(PathBuf);

impl Lock {
    /// 等一下還拿不到就放棄；別人留下的鎖不動，過期的由 Claude Code 下次寫的時候清
    fn wait(file: &Path, attempts: u32) -> Outcome<Self> {
        let mut name: OsString = file.into();
        name.push(".lock");
        let path = PathBuf::from(name);
        for _ in 0..attempts {
            match DirBuilder::new().create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => thread::sleep(LOCK_STEP),
                Err(error) => return Err(Problem::io(tr("lock"), &path, &error)),
            }
        }
        Err(Problem::Refused(trf!(
            "Claude Code is writing its own file ({file}); nothing was changed. Try again, or confirm in a terminal",
            file = file.display()
        )))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        drop(fs::remove_dir(&self.0));
    }
}

fn record(file: &Path, folder: &Path) -> Outcome {
    let _lock = Lock::wait(file, LOCK_ATTEMPTS)?;
    // 是連結就寫它指到的檔案
    let real = fs::canonicalize(file).map_err(|error| Problem::io(tr("open"), file, &error))?;
    let before = fs::read(&real).map_err(|error| Problem::io(tr("read"), &real, &error))?;
    let after = str::from_utf8(&before).ok().zip(folder.to_str()).and_then(|(text, key)| trust::accept(text, key));
    let after = after.ok_or_else(|| unreadable(file))?;
    replace(&real, &before, after.as_bytes())
}

/// 用暫存檔換上；現在的內容不是 `before` 就不換（Claude Code 等不到鎖時會直接寫）
fn replace(file: &Path, before: &[u8], after: &[u8]) -> Outcome {
    let failed = |error| Problem::io(tr("write"), file, &error);
    let mode = fs::metadata(file).map_err(failed)?.permissions();
    let temporary = file.with_file_name(format!(".claude.json.tmp.{}", Uuid::new_v4()));
    let write = || {
        // 內容有密鑰：從一開始就只有自己能讀
        let mut target = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        target.write_all(after)?;
        target.set_permissions(mode)?;
        target.sync_all()?;
        let same = fs::read(file)? == before;
        if same {
            fs::rename(&temporary, file)?;
        }
        Ok(same)
    };
    let outcome = write();
    if !matches!(outcome, Ok(true)) {
        drop(fs::remove_file(&temporary));
    }
    if outcome.map_err(failed)? {
        return Ok(());
    }
    Err(Problem::Refused(trf!(
        "{file} was changed by something else at the same moment, so nothing was written; try again, or confirm in a terminal",
        file = file.display()
    )))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::{Lock, checkouts, question, record, replace};
    use crate::actions::Context;

    const STATE: &str = "{\n  \"id\": 12345678901234567890,\n  \"projects\": {},\n  \"key\": \"top-secret\"\n}";
    const TRUSTED: &str = "{\n  \"id\": 12345678901234567890,\n  \"projects\": {\"/a\": {\"hasTrustDialogAccepted\": true}},\n  \"key\": \"top-secret\"\n}";

    fn left(directory: &Path) -> Vec<String> {
        let names = fs::read_dir(directory).unwrap().map(|one| one.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<String> = names.collect();
        names.sort();
        names
    }

    #[test]
    fn a_linked_file_keeps_its_link_and_mode() {
        let root = tempfile::tempdir().unwrap();
        let (file, real) = (root.path().join(".claude.json"), root.path().join("real/state.json"));
        fs::create_dir_all(root.path().join("real")).unwrap();
        fs::write(&real, STATE).unwrap();
        fs::set_permissions(&real, Permissions::from_mode(0o640)).unwrap();
        symlink("real/state.json", &file).unwrap();
        record(&file, Path::new("/a")).unwrap();
        assert_eq!(fs::read_to_string(&real).unwrap(), TRUSTED);
        assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
        assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
        assert_eq!((left(root.path()).len(), left(&root.path().join("real")).len()), (2, 1));
    }

    #[test]
    fn nothing_is_written_when_it_is_not_safe() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join(".claude.json");
        // 讀完之後被別人改過
        fs::write(&file, STATE).unwrap();
        let raced = replace(&file, b"{}", TRUSTED.as_bytes()).unwrap_err().to_string();
        assert!(raced.contains("changed by something else"), "{raced}");
        assert_eq!(fs::read_to_string(&file).unwrap(), STATE);
        // 讀不懂；訊息裡沒有檔案內容
        for broken in ["{\"key\": \"top-secret\"", "[\"top-secret\"]", "{\"projects\": \"top-secret\"}"] {
            fs::write(&file, broken).unwrap();
            let said = record(&file, Path::new("/a")).unwrap_err().to_string();
            assert!(said.contains("make sense") && !said.contains("top-secret"), "{said}");
            assert_eq!(fs::read_to_string(&file).unwrap(), broken);
        }
        assert_eq!(left(root.path()), [".claude.json"]);
        // Claude Code 正在寫：不寫，也不拿掉它的鎖
        fs::create_dir_all(root.path().join(".claude.json.lock")).unwrap();
        assert!(Lock::wait(&file, 2).is_err_and(|error| error.to_string().contains("writing its own file")));
        assert_eq!(left(root.path()).len(), 2);
    }

    fn git(directory: &Path, arguments: &[&str]) {
        let settings = ["user.name=t", "user.email=t@t", "commit.gpgsign=false", "protocol.file.allow=always"];
        let mut command = Command::new("git");
        command.current_dir(directory).args(settings.iter().flat_map(|one| ["-c", one]));
        assert!(command.args(arguments).output().unwrap().status.success(), "{arguments:?}");
    }

    /// 跟 claude 2.1.356 對同樣的排法說的路徑一致（2026-12-24）
    #[test]
    fn the_folder_is_the_one_claude_code_looks_up() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        for name in ["main", "other", "plain/inner"] {
            fs::create_dir_all(top.join(name)).unwrap();
        }
        for name in ["main", "other"] {
            git(&top.join(name), &["init", "-q", "-b", "main"]);
            git(&top.join(name), &["commit", "-q", "--allow-empty", "-m", "x"]);
        }
        git(&top.join("main"), &["submodule", "add", "-q", top.join("other").to_str().unwrap(), "sub"]);
        git(&top.join("main"), &["worktree", "add", "-q", "../linked"]);
        git(&top, &["clone", "-q", "--bare", "main", "bare.git"]);
        git(&top.join("bare.git"), &["worktree", "add", "-q", "../of-bare"]);
        fs::create_dir_all(top.join("main/deep")).unwrap();
        let cases = [
            ("main", Some("main")),
            ("main/deep", Some("main")),
            ("linked", Some("main")),
            ("main/sub", Some("main/sub")),
            ("of-bare", Some("bare.git")),
            ("plain/inner", None),
        ];
        for (directory, expected) in cases {
            assert_eq!(checkouts(&top.join(directory)).1, expected.map(|one| top.join(one)), "{directory}");
        }
    }

    #[test]
    fn the_question_lists_what_runs_in_both_checkouts() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        fs::create_dir_all(&context.local.home).unwrap();
        fs::write(context.local.home.join(".claude.json"), STATE).unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let write = |file: PathBuf, text: &str| {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        write(top.join("main/.mcp.json"), r#"{"mcpServers": {"db": {"command": "db"}}}"#);
        git(&top.join("main"), &["init", "-q", "-b", "main"]);
        git(&top.join("main"), &["commit", "-q", "--allow-empty", "-m", "x"]);
        git(&top.join("main"), &["worktree", "add", "-q", "../linked"]);
        write(top.join("linked/.claude/settings.json"), r#"{"statusLine": {"command": "./x"}}"#);
        write(top.join("linked/deep/.claude/settings.local.json"), "broken");
        let asked = question(&context, &top.join("linked/deep")).unwrap().unwrap();
        assert_eq!((asked.folder, asked.repository), (top.join("main"), true));
        let linked = top.join("linked").display().to_string();
        let expected = [
            format!("{linked}/deep/.claude/settings.local.json — could not be read; look at it yourself"),
            format!("{linked}/.claude/settings.json — statusLine: ./x"),
            ".mcp.json — MCP db: db".to_owned(),
        ];
        assert_eq!(asked.runs, expected);
        // 家目錄與它的上層不能信任：Claude Code 不記，記了也會連帶信任底下所有的資料夾
        for folder in [context.local.home.as_path(), &top] {
            assert!(question(&context, folder).unwrap_err().to_string().contains("home folder"), "{folder:?}");
        }
    }
}
