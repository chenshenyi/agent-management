//! 側欄上開著的終端機：每一個屬於一個資料夾。視窗與命令列都呼叫這裡；shell 與畫面在 `gui/terminal`。
//! 命令列只能開、換到與關，不能替使用者打字：agent 能那樣做的話，就能在自己的權限外執行指令。

use std::collections::BTreeSet;
use std::path::Path;

use uuid::Uuid;

use crate::actions::Context;
use crate::model::panel::{Command, Panel, Terminal as Request};
use crate::model::web::terminal::Terminal;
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

/// 在 `directory` 加一個；號碼用那裡沒在用的最小的
pub fn open(context: &Context, directory: &Path) -> Outcome<Terminal> {
    let mut made = Terminal {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        directory: directory.to_path_buf(),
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

/// 請開著的視窗做一件事
pub fn send(context: &Context, action: Request) -> Outcome {
    Panel::new(&context.local.state()).send(&Command::Terminal(action))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{close, get, list, open, rename, title};
    use crate::actions::Context;

    #[test]
    fn each_folder_counts_its_own_and_reuses_free_numbers() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let (shop, other) = (Path::new("/shop"), Path::new("/other"));
        let first = open(&context, shop).unwrap();
        let second = open(&context, shop).unwrap();
        assert_eq!((first.label().as_str(), second.label().as_str()), ("Terminal 1", "Terminal 2"));
        assert_eq!(open(&context, other).unwrap().number, 1);
        close(&context, &first.id).unwrap();
        assert_eq!(open(&context, shop).unwrap().number, 1);

        rename(&context, &second.id, "vim a.txt").unwrap();
        assert_eq!(get(&context, &second.id).unwrap().label(), "vim a.txt");
        // 程式把標題清掉就回到原本的名稱；關掉之後才來的不會讓它復活
        rename(&context, &second.id, "").unwrap();
        assert_eq!(get(&context, &second.id).unwrap().label(), "Terminal 2");
        rename(&context, &first.id, "late").unwrap();
        assert!(get(&context, &first.id).is_err() && list(&context).unwrap().len() == 3);
    }

    #[test]
    fn titles_are_one_short_line() {
        assert_eq!(title(" make\r\n\u{1b}test "), "maketest");
        assert_eq!(title(&"字".repeat(200)).chars().count(), 80);
    }
}
