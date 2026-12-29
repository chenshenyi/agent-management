//! 重新啟動視窗：關掉自己，等行程結束（鎖才會放掉）再開一次。背景的 agent 是各自的行程，不受影響。

use std::env;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};

use slint::ComponentHandle as _;

use super::dialogs::{Confirm, ask_confirm};
use super::ui::Settings;
use super::{Gui, terminal};
use crate::actions::plugins;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};

/// 等舊的行程結束再開新的；`$0` 是舊行程，其餘是要執行的指令
const WAIT: &str = r#"while kill -0 "$0" 2>/dev/null; do sleep 0.1; done; exec "$@""#;

/// 重新開視窗的指令：在 `.app` 裡就照平常的方式開它，否則直接執行
fn relaunch(program: &Path) -> Vec<PathBuf> {
    paths::application(program).map_or_else(
        || vec![program.to_path_buf()],
        |app| vec![PathBuf::from("/usr/bin/open"), PathBuf::from("-n"), app],
    )
}

/// 按「重新啟動」：先說會丟掉什麼
pub fn ask(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let body = tr(
        "The window closes and opens again. Agents in the background keep running; text you have typed but not sent is lost.",
    );
    let warning = terminal::warning(gui);
    ask_confirm(gui, &window, [tr("Restart"), body, &warning, tr("Restart")], Confirm::Restart);
}

/// 命令列要求的：會停掉終端機裡的程式時先問，其他的直接做
pub fn request(gui: &Gui) {
    if terminal::busy(gui) == 0 { start(gui) } else { ask(gui) }
}

/// 關掉視窗；關好之後 [`spawn`] 再開
pub fn start(gui: &Gui) {
    if gui.working.get() || gui.addons.working.get() {
        return gui.say(tr("The previous action is still running; wait for it to finish"));
    }
    gui.restart.set(true);
    if slint::quit_event_loop().is_err() {
        gui.restart.set(false);
    }
}

/// 視窗關了之後叫：留一個小行程等自己結束再開
pub fn spawn() -> Outcome {
    let program = env::current_exe().map_err(|error| Problem::io(tr("find"), Path::new("agent-management"), &error))?;
    let waiting = Command::new("/bin/sh")
        .args(["-c", WAIT, &process::id().to_string()])
        .args(relaunch(&program))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    waiting.map(drop).map_err(|error| Problem::io(tr("start"), &program, &error))
}

/// 有哪些 plugin 要重新啟動才會生效；設定頁上面顯示
pub fn show(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        let waiting = plugins::waiting(&gui.context.borrow()).join(tr(", "));
        window.global::<Settings<'_>>().set_waiting(waiting.into());
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::{WAIT, relaunch};

    #[test]
    fn an_app_bundle_is_opened_and_a_plain_program_is_run() {
        let inside = relaunch(Path::new("/x/Agent Management.app/Contents/MacOS/agent-management"));
        assert_eq!(inside, ["/usr/bin/open", "-n", "/x/Agent Management.app"].map(PathBuf::from));
        assert_eq!(relaunch(Path::new("/x/bin/agent-management")), [Path::new("/x/bin/agent-management")]);
    }

    #[test]
    fn the_new_window_waits_for_the_old_one_to_end() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join("two words");
        let mut old = Command::new("sleep").arg("0.6").spawn().unwrap();
        let started = Instant::now();
        let mut next =
            Command::new("/bin/sh").args(["-c", WAIT, &old.id().to_string(), "touch"]).arg(&marker).spawn().unwrap();
        old.wait().unwrap();
        assert!(!fs::exists(&marker).unwrap(), "started before the old one ended");
        assert!(next.wait().unwrap().success());
        assert!(fs::exists(&marker).unwrap() && started.elapsed() >= Duration::from_millis(600));
    }
}
