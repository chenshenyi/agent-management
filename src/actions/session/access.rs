//! macOS 的「檔案與檔案夾」授權：開始之前先真的打開要用的資料夾，被擋住時請 macOS 再問使用者一次。
//! 授權記在開啟這個行程的 App 名下（本程式，或使用者的終端機 App），兩邊各問各的。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::actions::{Context, inside_claude};
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

const STEP: Duration = Duration::from_millis(50);
/// macOS 不准：沒有取用這個資料夾的授權（一般的檔案權限不足是 `EACCES`）
const EPERM: i32 = 1;
/// 開啟這個行程的 App，由 macOS 設定
const APP_ENV: &str = "__CFBundleIdentifier";
const OWN: &str = "io.github.agent-management";
/// 從視窗或命令列送出時，最多等使用者回答多久
const ANSWER: Duration = Duration::from_secs(90);
/// 要授權的資料夾（家目錄底下）與它在 `tccutil` 的名稱
const PROTECTED: [(&str, &str); 3] = [
    ("Documents", "SystemPolicyDocumentsFolder"),
    ("Desktop", "SystemPolicyDesktopFolder"),
    ("Downloads", "SystemPolicyDownloadsFolder"),
];

#[derive(Debug, PartialEq, Eq)]
pub enum Access {
    Ready,
    /// 不等了
    Stopped,
    /// macOS 不准打開這個資料夾
    Denied(PathBuf),
}

/// 等多久才做什麼
#[derive(Debug, Clone, Copy)]
struct Pace {
    /// 還打不開就說明在等什麼；比這更快被拒絕的，是以前按過不允許
    notice: Duration,
    /// 還沒有回答就請 macOS 再問一次
    again: Duration,
}

const PACE: Pace = Pace { notice: Duration::from_secs(2), again: Duration::from_secs(30) };

/// 打開 session 要用的資料夾。以前按過不允許的，或等很久沒人回答的，請 macOS 再問一次；
/// 這次才按不允許的不追問。`stopped` 說不等了就回來，`tell` 說給使用者聽
pub fn gain(home: &Path, directory: &Path, stopped: impl Fn() -> bool, tell: impl FnMut(&str)) -> Access {
    let target = directory.to_path_buf();
    // 卡住時從這裡看是哪一個；這條執行緒不能自己去讀，會一起卡住
    let trying = Arc::new(Mutex::new(target.clone()));
    let stuck = Arc::clone(&trying);
    let open =
        move || reach(&target, |path| path.clone_into(&mut trying.lock().unwrap_or_else(PoisonError::into_inner)));
    let ask = |denied: Option<&Path>| {
        let path =
            denied.map_or_else(|| stuck.lock().unwrap_or_else(PoisonError::into_inner).clone(), Path::to_path_buf);
        protected(home, &path).is_some_and(ask_again)
    };
    persist(open, PACE, stopped, tell, ask)
}

/// 在背景開始之前先確定打得開；等使用者回答時不能拿著佇列的鎖，所以要在排隊之前叫
pub fn require(context: &Context, session: &Session) -> Outcome {
    let started = Instant::now();
    match gain(&context.local.home, &session.directory, || started.elapsed() >= ANSWER, |_| ()) {
        Access::Ready => Ok(()),
        Access::Denied(folder) => Err(Problem::Refused(denied(&folder))),
        Access::Stopped => Err(Problem::Refused(waiting())),
    }
}

/// `open` 會卡在系統裡，所以放在另一條執行緒做；`ask` 請 macOS 再問一次，回傳做到了沒
fn persist(
    open: impl Fn() -> Result<(), PathBuf> + Clone + Send + 'static,
    pace: Pace,
    stopped: impl Fn() -> bool,
    mut tell: impl FnMut(&str),
    ask: impl Fn(Option<&Path>) -> bool,
) -> Access {
    let (sender, receiver) = mpsc::channel();
    let attempt = |answer: Sender<_>| {
        let open = open.clone();
        drop(thread::spawn(move || drop(answer.send(open()))));
    };
    attempt(sender.clone());
    let started = Instant::now();
    let (mut told, mut asked) = (false, false);
    loop {
        match receiver.recv_timeout(STEP) {
            Ok(Ok(())) => return Access::Ready,
            Ok(Err(denied)) => {
                if asked || started.elapsed() >= pace.notice || !ask(Some(&denied)) {
                    return Access::Denied(denied);
                }
                (told, asked) = (true, true);
                tell(&trf!(
                    "macOS did not let {app} open this folder before, so it is being asked again: look for the dialog and choose Allow.",
                    app = app()
                ));
                attempt(sender.clone());
            }
            // 自己也拿著一個 `sender`，只會是還沒有結果
            Err(_) => {}
        }
        if stopped() {
            return Access::Stopped;
        }
        if !told && started.elapsed() >= pace.notice {
            told = true;
            tell(&waiting());
        }
        if !asked && started.elapsed() >= pace.again {
            asked = true;
            if ask(None) {
                tell(tr(
                    "There is no answer yet, so macOS is being asked again: look for the dialog and choose Allow.",
                ));
                attempt(sender.clone());
            }
        }
    }
}

/// 授權記在誰名下，給使用者看的名稱
fn app() -> &'static str {
    if env::var(APP_ENV).is_ok_and(|id| id == OWN) { "Agent Management" } else { tr("this terminal app") }
}

/// 還不知道卡在 session 的資料夾還是主 repo，不指名
fn waiting() -> String {
    trf!(
        "Waiting for macOS to open this session's folder or its main repo. It may be asking whether {app} can access your Documents, Desktop or Downloads folder: look for the dialog and choose Allow. If there is no dialog, allow it in System Settings → Privacy & Security → Files & Folders.",
        app = app()
    )
}

pub fn denied(directory: &Path) -> String {
    trf!(
        "macOS does not let {app} open {directory}. Allow it in System Settings → Privacy & Security → Files & Folders, then try again.",
        app = app(),
        directory = directory.display()
    )
}

/// 這個路徑歸哪一項授權管
fn protected(home: &Path, path: &Path) -> Option<&'static str> {
    PROTECTED.iter().find(|(folder, _)| path.starts_with(home.join(folder))).map(|(_, service)| *service)
}

/// 清掉這個 App 對這一類資料夾的決定，下次打開時 macOS 會再問；允不允許仍由使用者按。
/// agent 不能替使用者重問
fn ask_again(service: &str) -> bool {
    let Ok(app) = env::var(APP_ENV) else {
        return false;
    };
    if inside_claude() || app.is_empty() || app.starts_with('-') {
        return false;
    }
    let mut command = paths::command("/usr/bin/tccutil");
    command.args(["reset", service, &app]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.status().is_ok_and(|status| status.success())
}

/// `directory` 是 linked worktree（或 submodule）時，git 資料實際放的地方，多半在主 repo 裡
fn git_data(directory: &Path) -> Option<PathBuf> {
    let top = directory.ancestors().find(|one| one.join(".git").exists())?;
    let pointer = top.join(".git");
    let text = pointer.is_file().then(|| fs::read_to_string(pointer).ok())??;
    // 相對路徑是相對於 `.git` 所在的資料夾
    text.trim().strip_prefix("gitdir: ").map(|path| top.join(path))
}

/// 真的打開要用的資料夾：macOS 第一次打開時才問，回答之前整個卡住。
/// 主 repo 可能在受保護的資料夾裡，所以 git 資料也要打開。錯誤是 macOS 不准（`EPERM`）的那個資料夾，
/// 其他打不開的原因照常讓 claude 自己說
fn reach(directory: &Path, trying: impl Fn(&Path)) -> Result<(), PathBuf> {
    // 資料夾打得開了才讀它的 `.git`
    for find in [|path: &Path| Some(path.to_path_buf()), git_data] {
        let Some(one) = find(directory) else {
            continue;
        };
        trying(&one);
        if fs::read_dir(&one).is_err_and(|error| error.raw_os_error() == Some(EPERM)) {
            return Err(one);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    use super::{Access, Pace, git_data, persist, protected, reach};

    const SOON: Duration = Duration::from_millis(100);
    const NEVER: Duration = Duration::from_secs(600);

    /// 第幾次打開時怎麼回答：等多久、准不准。回傳結果、說了幾句、重問幾次
    fn run(answers: &[(Duration, bool)], pace: Pace, can_ask: bool) -> (Access, usize, usize) {
        let answers = Arc::new(answers.to_vec());
        let opened = Arc::new(AtomicUsize::new(0));
        let open = move || {
            let (delay, allowed) = answers[opened.fetch_add(1, Ordering::Relaxed)];
            thread::sleep(delay);
            if allowed { Ok(()) } else { Err(PathBuf::from("/x")) }
        };
        let (told, asked) = (Cell::new(0), Cell::new(0));
        let ask = |_: Option<&Path>| {
            asked.set(asked.get() + 1);
            can_ask
        };
        let found = persist(open, pace, || false, |_| told.set(told.get() + 1), ask);
        (found, told.get(), asked.get())
    }

    #[test]
    fn macos_is_made_to_ask_once_more_only_when_that_helps() {
        let denied = || Access::Denied(PathBuf::from("/x"));
        let patient = Pace { notice: SOON * 5, again: NEVER };
        let pushy = Pace { notice: SOON, again: SOON * 3 };
        let now = Duration::ZERO;
        assert_eq!(run(&[(now, true)], patient, true), (Access::Ready, 0, 0), "本來就打得開");
        assert_eq!(run(&[(now, false), (SOON, true)], patient, true), (Access::Ready, 1, 1), "以前不允許，這次允許");
        assert_eq!(run(&[(now, false), (SOON, false)], patient, true), (denied(), 1, 1), "重問後還是不允許，不再問");
        assert_eq!(run(&[(now, false)], patient, false), (denied(), 0, 1), "沒辦法重問");
        assert_eq!(run(&[(SOON * 8, false)], patient, true), (denied(), 1, 0), "剛剛才按的不允許，不追問");
        assert_eq!(run(&[(SOON * 8, true)], patient, true), (Access::Ready, 1, 0), "慢慢回答的");
        assert_eq!(run(&[(NEVER, true), (SOON, true)], pushy, true), (Access::Ready, 2, 1), "沒人回答，重問");
    }

    #[test]
    fn stopping_does_not_wait_for_macos() {
        let pace = Pace { notice: NEVER, again: NEVER };
        let open = || {
            thread::sleep(NEVER);
            Ok(())
        };
        assert_eq!(persist(open, pace, || true, |_| (), |_| true), Access::Stopped);
    }

    #[test]
    fn only_the_folders_macos_asks_about_are_asked_again() {
        let home = Path::new("/home");
        for (path, service) in [
            ("/home/Documents/shop", Some("SystemPolicyDocumentsFolder")),
            ("/home/Desktop", Some("SystemPolicyDesktopFolder")),
            ("/home/Downloads/a/b", Some("SystemPolicyDownloadsFolder")),
            ("/home/Documents-old/shop", None),
            ("/home/code", None),
            ("/Documents", None),
        ] {
            assert_eq!(protected(home, Path::new(path)), service, "{path}");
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
        // 卡住時要知道是哪一個
        let tried = Cell::new(0);
        assert_eq!(reach(&tree.join("inner"), |_| tried.set(tried.get() + 1)), Ok(()));
        assert_eq!(tried.get(), 2, "資料夾與主 repo 都開過");
        // 一般的 repo 沒有別的地方；不存在的不是 macOS 不准
        assert_eq!(git_data(&root.path().join("main")), None);
        for one in [tree.join("inner"), root.path().join("missing")] {
            assert_eq!(reach(&one, |_| ()), Ok(()));
        }
    }
}
