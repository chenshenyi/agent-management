//! 側欄上開著的終端機：每一個屬於一個資料夾。視窗與命令列都呼叫這裡；shell 與畫面在 `gui/terminal`。
//! 命令列只能開、換到與關，不能替使用者打字：agent 能那樣做的話，就能在自己的權限外執行指令。

use std::collections::BTreeSet;
use std::path::Path;

use uuid::Uuid;

use crate::actions::Context;
use crate::actions::config::config_for;
use crate::model::panel::{Command, Panel, Terminal as Request};
use crate::model::web::terminal::Terminal;
use crate::system::config::IN_WINDOW;
use am_core::problem::Outcome;

pub const PLUGIN: &str = "terminal";
/// 裡面的程式設的標題最多留幾個字
const TITLE: usize = 80;

/// 全部開著的；移除了「終端機」就一個都不列（檔案留著，加回來還在）
pub fn list(context: &Context) -> Outcome<Vec<Terminal>> {
    if context.enabled(PLUGIN) { Ok(context.terminals.load()?.terminals) } else { Ok(Vec::new()) }
}

pub fn get(context: &Context, id: &str) -> Outcome<Terminal> {
    let mut all = context.terminals.load()?;
    let at = all.position(id)?;
    Ok(all.terminals.swap_remove(at))
}

/// 在 `directory` 加一個；號碼用那裡沒在用的最小的。`session` 是在裡面接手的
pub fn open(context: &Context, directory: &Path, session: Option<String>) -> Outcome<Terminal> {
    let taken_over = session.as_deref().map(|id| context.store.get(id)).transpose()?.flatten();
    let mut made = Terminal {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        directory: directory.to_path_buf(),
        title: taken_over.map_or_default(|one| title(&one.title)),
        session,
        ..Terminal::default()
    };
    context.terminals.update(|all| {
        let taken: BTreeSet<u32> =
            all.terminals.iter().filter(|one| one.directory == directory).map(|one| one.number).collect();
        made.number = (1..=u32::MAX).find(|number| !taken.contains(number)).unwrap_or(1);
        all.terminals.push(made.clone());
        Ok(())
    })?;
    Ok(made)
}

/// 整理成一行、不太長的標題；裡面的程式什麼都可能送來
pub fn title(text: &str) -> String {
    let clean: String = text.chars().filter(|one| !one.is_control()).take(TITLE).collect();
    clean.trim().to_owned()
}

/// 記下裡面的程式設的標題；已經關掉的不管
pub fn rename(context: &Context, id: &str, text: &str) -> Outcome {
    context.terminals.update(|all| {
        if let Some(one) = all.terminals.iter_mut().find(|one| one.id == id) {
            one.title = title(text);
        }
        Ok(())
    })
}

pub fn close(context: &Context, id: &str) -> Outcome {
    context.terminals.update(|all| {
        let at = all.position(id)?;
        all.terminals.remove(at);
        Ok(())
    })
}

/// 視窗剛打開：上次在裡面接手的 session 已經跟著結束，那幾列不留
pub fn forget_sessions(context: &Context) -> Outcome {
    if context.terminals.load()?.terminals.iter().all(|one| one.session.is_none()) {
        return Ok(());
    }
    context.terminals.update(|all| {
        all.terminals.retain(|one| one.session.is_none());
        Ok(())
    })
}

/// 請視窗換到接手這個 session 的那一個；沒有就是 `false`
pub fn show_session(context: &Context, session: &str) -> bool {
    let found = list(context).unwrap_or_default().into_iter().find(|one| one.session.as_deref() == Some(session));
    found.is_some_and(|one| send(context, Request::Show { id: Some(one.id) }).is_ok())
}

/// 設定要在這個視窗裡接手 session、登入
pub fn wanted(context: &Context, directory: &Path) -> bool {
    config_for(context, directory).terminal.open_in == IN_WINDOW
}

/// 在視窗裡執行一支本程式寫好的腳本；沒有視窗或移除了「終端機」時是 `false`
pub fn run(context: &Context, directory: &Path, script: &Path, session: Option<&str>) -> bool {
    let request = Request::Run {
        directory: directory.to_path_buf(),
        script: script.to_path_buf(),
        session: session.map(str::to_owned),
    };
    context.enabled(PLUGIN) && send(context, request).is_ok()
}

/// 請開著的視窗做一件事
pub fn send(context: &Context, action: Request) -> Outcome {
    Panel::new(&context.local.state()).send(&Command::Terminal(action))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{PLUGIN, close, forget_sessions, get, list, open, rename, run, show_session, title};
    use crate::actions::{Context, plugins};
    use crate::model::panel::Panel;

    #[test]
    fn each_folder_counts_its_own_and_reuses_free_numbers() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let (shop, other) = (Path::new("/shop"), Path::new("/other"));
        let first = open(&context, shop, None).unwrap();
        let second = open(&context, shop, None).unwrap();
        assert_eq!((first.label().as_str(), second.label().as_str()), ("Terminal 1", "Terminal 2"));
        assert_eq!(open(&context, other, None).unwrap().number, 1);
        close(&context, &first.id).unwrap();
        assert_eq!(open(&context, shop, None).unwrap().number, 1);

        rename(&context, &second.id, "vim a.txt").unwrap();
        assert_eq!(get(&context, &second.id).unwrap().label(), "vim a.txt");
        // 程式把標題清掉就回到原本的名稱；關掉之後才來的不會讓它復活
        rename(&context, &second.id, "").unwrap();
        assert_eq!(get(&context, &second.id).unwrap().label(), "Terminal 2");
        rename(&context, &first.id, "late").unwrap();
        assert!(get(&context, &first.id).is_err() && list(&context).unwrap().len() == 3);
    }

    #[test]
    fn terminals_that_took_over_a_session_do_not_come_back_with_the_window() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let plain = open(&context, Path::new("/shop"), None).unwrap();
        open(&context, Path::new("/shop"), Some("one".to_owned())).unwrap();
        // 沒有視窗可以換過去，也沒有視窗可以執行
        assert!(!show_session(&context, "one") && !run(&context, root.path(), Path::new("/x"), None));
        // 有視窗才可以；移除了「終端機」就不行
        let held = Panel::new(&context.local.state()).claim().unwrap();
        assert!(held.is_some() && run(&context, root.path(), Path::new("/x"), None));
        plugins::set_enabled(&context, &[PLUGIN.to_owned()], false).unwrap();
        let mut without = Context::at(root.path());
        without.refresh();
        assert!(!run(&without, root.path(), Path::new("/x"), None));
        plugins::set_enabled(&context, &[PLUGIN.to_owned()], true).unwrap();
        forget_sessions(&context).unwrap();
        assert_eq!(list(&context).unwrap(), [plain]);
    }

    #[test]
    fn titles_are_one_short_line() {
        assert_eq!(title(" make\r\n\u{1b}test "), "maketest");
        assert_eq!(title(&"字".repeat(200)).chars().count(), 80);
    }
}
