//! `attach` 子命令：在目前的終端機接手對話，直到 claude 結束。
//! 使用者多半直接關掉視窗，這時整組行程都收到 SIGHUP；要撐過它、等 claude 真的結束、記下停在哪裡，
//! 才放開鎖，視窗那邊馬上就能接著用。

use std::env;
use std::fs;
use std::io::{self, Write as _};
use std::iter;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use signal_hook::consts::{SIGHUP, SIGTERM};
use signal_hook::flag;

use crate::actions::Context;
use crate::actions::conversation::modes;
use crate::actions::session::SESSION_ENV;
use crate::model::session::claude;
use crate::model::session::queue::Queued;
use crate::model::session::{Exit, Mode, Session, marks};
use crate::system::claude::supports;
use am_chat::transcripts;
use am_chat::turns::{self, Ending};
use am_core::locale::{Msg, msg, tr};
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::process;
use am_core::trf;

const STEP: Duration = Duration::from_millis(50);
/// 資料夾這麼久還打不開就說明在等什麼
const NOTICE: Duration = Duration::from_secs(2);
/// macOS 不准：沒有取用這個資料夾的授權（一般的檔案權限不足是 `EACCES`）
const EPERM: i32 = 1;
/// 這時還不知道卡在 session 的資料夾還是主 repo，不指名
const WAITING: Msg = msg(
    "Waiting for macOS to open this session's folder or its main repo. It may be asking whether this terminal app can access your Documents, Desktop or Downloads folder: look for the dialog and choose Allow. If there is no dialog, allow it in System Settings → Privacy & Security → Files & Folders.",
);
/// 視窗關掉時 claude 自己也收到通知，先給它這麼久
const GRACE: Duration = Duration::from_secs(1);
/// 要它結束後等多久才強制結束
const PATIENCE: Duration = Duration::from_secs(5);

/// 成功後關掉 macOS「終端機」的那個視窗：腳本結束後它預設留著。視窗裡還有別的分頁就不關
pub(in crate::actions) const CLOSE: &str = r#"on run argv
delay 0.5
tell application "Terminal"
repeat with one in windows
if (count of tabs of one) is 1 and tty of tab 1 of one is item 1 of argv then
close one saving no
return
end if
end repeat
end tell
end run"#;

/// 收到的訊號。用處理函式而不是忽略：忽略會被 claude 繼承，它就不知道視窗關了
struct Signals {
    /// 視窗關了
    closed: Arc<AtomicBool>,
    /// 使用者要在 App 裡接手
    wanted: Arc<AtomicBool>,
}

impl Signals {
    fn listen() -> Outcome<Self> {
        let found = Self { closed: Arc::default(), wanted: Arc::default() };
        for (signal, seen) in [(SIGHUP, &found.closed), (SIGTERM, &found.wanted)] {
            flag::register(signal, Arc::clone(seen))
                .map_err(|error| Problem::Fatal(trf!("Could not listen for signals: {error}", error)))?;
        }
        Ok(found)
    }

    /// 是我們這邊要它結束的，不是它自己結束
    fn asked(&self) -> bool {
        self.wanted.load(Ordering::Relaxed) || self.closed.load(Ordering::Relaxed)
    }

    /// 在另一條執行緒做會卡住的讀取，等它做完；超過 `notice` 還沒好就說明一次再繼續等。
    /// 等的時候視窗關了或要在 App 裡接手就不等了，回傳 `None`：卡在系統裡的讀取收不到訊號
    fn patiently<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        notice: Duration,
        explain: impl FnOnce(),
    ) -> Outcome<Option<T>> {
        let (sender, receiver) = mpsc::channel();
        drop(thread::spawn(move || drop(sender.send(work()))));
        let started = Instant::now();
        let mut explain = Some(explain);
        loop {
            match receiver.recv_timeout(STEP) {
                Ok(found) => return Ok(Some(found)),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Problem::Fatal(tr("Could not read the settings of this folder").to_owned()));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.asked() {
                return Ok(None);
            }
            if started.elapsed() >= notice
                && let Some(explain) = explain.take()
            {
                explain();
            }
        }
    }

    /// 等 claude 結束；要它停時先請它收尾，等太久才強制
    fn wait(&self, child: &mut Child) -> Outcome<ExitStatus> {
        let failed = |error| Problem::Fatal(trf!("Could not wait for claude: {error}", error));
        let mut since = None;
        let mut asked = false;
        loop {
            if let Some(status) = child.try_wait().map_err(failed)? {
                return Ok(status);
            }
            let wanted = self.wanted.load(Ordering::Relaxed);
            if wanted || self.closed.load(Ordering::Relaxed) {
                let elapsed = since.get_or_insert_with(Instant::now).elapsed();
                if !asked && (wanted || elapsed >= GRACE) {
                    process::signal("TERM", &child.id().to_string())?;
                    asked = true;
                }
                if elapsed >= PATIENCE {
                    child.kill().map_err(failed)?;
                }
            }
            thread::sleep(STEP);
        }
    }
}

/// 說給終端機前的人看。終端機可能已經不在了，寫不出去就算了
fn say(text: &str) {
    drop(writeln!(io::stderr(), "\n{text}"));
}

/// `directory` 是 linked worktree（或 submodule）時，git 資料實際放的地方，多半在主 repo 裡
fn git_data(directory: &Path) -> Option<PathBuf> {
    let top = directory.ancestors().find(|one| one.join(".git").exists())?;
    let pointer = top.join(".git");
    let text = pointer.is_file().then(|| fs::read_to_string(pointer).ok())??;
    // 相對路徑是相對於 `.git` 所在的資料夾
    text.trim().strip_prefix("gitdir: ").map(|path| top.join(path))
}

/// 真的打開要用的資料夾：macOS 的「檔案與檔案夾」授權是第一次打開時才問，回答之前整個卡住。
/// 主 repo 可能在受保護的資料夾裡，所以 git 資料也要打開。錯誤是 macOS 不准（`EPERM`）的那個資料夾，
/// 其他打不開的原因照常讓 claude 自己說
fn reach(directory: &Path) -> Result<(), PathBuf> {
    for one in iter::once(directory.to_path_buf()).chain(git_data(directory)) {
        if fs::read_dir(&one).is_err_and(|error| error.raw_os_error() == Some(EPERM)) {
            return Err(one);
        }
    }
    Ok(())
}

fn access_denied(directory: &Path) -> String {
    trf!(
        "macOS does not let this terminal app open {directory}. Allow it in System Settings → Privacy & Security → Files & Folders, then open this session in a terminal again.",
        directory = directory.display()
    )
}

/// 帶給 claude 的第一句話
enum Task {
    Nothing,
    /// 排隊中的那一則與全文
    Queued(Queued, String),
    /// 請它再試一次剛才被拒絕的動作；是程式產生的，不進佇列
    Retry(String),
}

impl Task {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Nothing => None,
            Self::Queued(_, text) | Self::Retry(text) => Some(text),
        }
    }
}

/// 這次要帶什麼。背景執行被拒絕了動作、設定又是到終端機確認（`retrying`）時先處理那個，
/// 提醒留到那句進了對話才消失；其他的接手就是要來確認的，提醒到此為止
fn task(context: &Context, id: &str, retrying: bool, carried: Option<(Queued, String)>) -> Outcome<Task> {
    if let Some(exit) = context.store.exit(id)?.filter(|one| !one.denied.is_empty()) {
        if retrying {
            return Ok(Task::Retry(super::queue::retry(&exit.denied)));
        }
        context.store.save_exit(id, &Exit { denied: Vec::new(), ..exit })?;
    }
    Ok(carried.map_or(Task::Nothing, |(message, text)| Task::Queued(message, text)))
}

/// 對話現在停在哪裡，與使用者說過幾次 `text`
fn progress(context: &Context, id: &str, text: Option<&str>) -> (Ending, usize) {
    let config = claude::config_directory(&context.local.home);
    transcripts::find_file(&config, id)
        .map_or_default(|path| (turns::ending(&path), text.map_or(0, |text| turns::asked(&path, text))))
}

/// 關掉 macOS「終端機」的那個視窗；別的終端機 App 照它自己的設定
fn close_window() {
    if env::var_os("TERM_PROGRAM").is_none_or(|name| name != "Apple_Terminal") {
        return;
    }
    let Ok(terminal) = paths::command("tty").stdin(Stdio::inherit()).output() else {
        return;
    };
    let name = String::from_utf8_lossy(&terminal.stdout).trim().to_owned();
    let mut command = paths::command("osascript");
    // 自成行程群組：等這個行程結束才關視窗，不能跟著一起結束
    command.args(["-e", CLOSE, &name]).process_group(0).stdin(Stdio::null());
    drop(command.stdout(Stdio::null()).stderr(Stdio::null()).spawn());
}

pub fn run(context: &Context, id: &str) -> Outcome {
    let session = context.store.find(id)?;
    let signals = Signals::listen()?;
    let _lease = context.store.acquire(&session.id, Mode::Terminal)?;
    let reading = context.clone();
    let target = session.clone();
    let read = move || reach(&target.directory).map(|()| modes::launch(&reading, &target));
    let Some(config) = signals.patiently(read, NOTICE, || say(WAITING.tr()))? else {
        // 還沒開始就不用了：排著的都照舊
        if signals.wanted.load(Ordering::Relaxed) {
            close_window();
        }
        return Ok(());
    };
    let config = &config.map_err(|denied| Problem::Refused(access_denied(&denied)))?;
    let carried = super::queue::take_over(context, &session)?;
    let task = task(context, &session.id, config.when_denied == "terminal", carried)?;
    let exists = claude::conversation_exists(&context.local.home, &session.id);
    let stable = supports(&config.program, claude::STABLE_PROMPT_FLAG);
    let before = progress(context, &session.id, task.text());
    let mut command = paths::command(&config.program);
    // 外掛旗標要在 `--` 之前
    super::launch_extras(&mut command, context, &config.program);
    command
        .args(claude::terminal_args(
            config,
            &session.id,
            exists,
            session.permission_mode.as_deref(),
            task.text(),
            stable,
        ))
        .current_dir(&session.directory)
        .env_remove("CLAUDECODE")
        .env(SESSION_ENV, &session.id);
    let mut child = command
        .spawn()
        .map_err(|error| Problem::Fatal(trf!("Could not run {program}: {error}", program = config.program, error)))?;
    let ended = signals.wait(&mut child);
    settle(context, &session, &task, before, signals.asked())?;
    if signals.wanted.load(Ordering::Relaxed) {
        close_window();
    }
    ended.map(drop)
}

/// claude 結束之後：帶去的那句進了對話才從佇列拿掉，並記下停在哪裡
fn settle(context: &Context, session: &Session, task: &Task, before: (Ending, usize), asked: bool) -> Outcome {
    let (after, times) = progress(context, &session.id, task.text());
    if let Task::Queued(sent, _) = task {
        if times > before.1 {
            super::queue::delivered(context, session, sent)?;
        } else if !asked {
            // Claude Code 只叫人再跑一次 claude，那樣就離開這個 session 了
            say(tr(
                "The task was not sent, because Claude Code closed before taking it. It is still in the queued messages of this session in Agent Management: send or remove it there, or open this session in a terminal again and it is sent. If you were asked whether to trust the folder, choose Yes; the option selected at first is No.",
            ));
        }
    }
    // 只是打開看看就維持原本的結果；做了事就以終端機裡的為準
    if after.activity != before.0.activity {
        let exit = Exit { code: Some(0), cut: after.unfinished, ..Exit::default() };
        context.store.save_exit(&session.id, &exit)?;
    }
    // 結果是在終端機裡看著出來的
    marks::mark_seen(&context.store, &session.id)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{Signals, git_data, reach};

    const SOON: Duration = Duration::from_millis(100);

    fn signals() -> Signals {
        Signals { closed: Arc::default(), wanted: Arc::default() }
    }

    #[test]
    fn a_folder_macos_holds_back_is_explained_once_and_then_goes_on() {
        let (allow, held) = mpsc::channel();
        let explained = Cell::new(0);
        let waiting = thread::spawn(move || {
            thread::sleep(SOON * 5);
            allow.send(()).unwrap();
        });
        let found = signals().patiently(move || held.recv().is_ok(), SOON, || explained.set(explained.get() + 1));
        assert_eq!((found.unwrap(), explained.get()), (Some(true), 1));
        waiting.join().unwrap();
        // 馬上打得開的不說
        let quick = signals().patiently(|| 1, Duration::from_secs(60), || panic!("nothing to explain"));
        assert_eq!(quick.unwrap(), Some(1));
    }

    #[test]
    fn closing_the_window_or_taking_over_does_not_wait_for_macos() {
        for closing in [true, false] {
            let (_allow, held) = mpsc::channel::<()>();
            let one = signals();
            let flag = Arc::clone(if closing { &one.closed } else { &one.wanted });
            let asking = thread::spawn(move || {
                thread::sleep(SOON);
                flag.store(true, Ordering::Relaxed);
            });
            let started = Instant::now();
            assert_eq!(one.patiently(move || held.recv().is_ok(), SOON * 100, || ()).unwrap(), None);
            assert!(started.elapsed() < SOON * 50);
            asking.join().unwrap();
        }
    }

    #[test]
    fn the_main_repo_is_found_from_a_folder_inside_a_worktree() {
        let root = tempfile::tempdir().unwrap();
        let (tree, data) = (root.path().join("tree"), root.path().join("main/.git/worktrees/tree"));
        for folder in [&tree.join("inner"), &data] {
            fs::create_dir_all(folder).unwrap();
        }
        for pointer in ["../main/.git/worktrees/tree", data.to_str().unwrap()] {
            fs::write(tree.join(".git"), format!("gitdir: {pointer}\n")).unwrap();
            let found = git_data(&tree.join("inner")).unwrap();
            assert_eq!(fs::canonicalize(found).unwrap(), fs::canonicalize(&data).unwrap());
        }
        // 一般的 repo 沒有別的地方；不存在的不是 macOS 不准
        assert_eq!(git_data(&root.path().join("main")), None);
        for one in [tree.join("inner"), root.path().join("missing")] {
            assert_eq!(reach(&one), Ok(()));
        }
    }
}
