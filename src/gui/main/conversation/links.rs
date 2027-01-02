//! 對話裡點得開的東西：回覆裡寫的本機位置（資料夾裡外都算），與自己送出的訊息附的引用。
//! 看得了的檔案在中間區開，其他的與資料夾在 Finder 裡選起來；不執行、也不用別的 App 打開。

use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use slint::ComponentHandle as _;

use crate::actions::inspect;
use crate::gui::addons::tab;
use crate::gui::main::events::report;
use crate::gui::main::view::sync;
use crate::gui::ui::{AppWindow, Conversation, RefEntry};
use crate::gui::{Gui, inspector};
use crate::model::plugins;
use crate::model::workspace::tree::PAGE_PREFIX;
use am_chat::refs::{ATTACHMENT, Item};

/// 在這些地方查檔案可能要等網路磁碟，畫面執行緒不查；當作有，點了才在背景看
const REMOTE: [&str; 2] = ["/Volumes", "/Network"];

/// `text` 寫的是哪個位置；相對路徑從 `directory` 找。不存在的不是連結
pub fn find(directory: &Path, text: &str) -> Option<PathBuf> {
    let text = text.strip_prefix("file://").map_or_else(|| text.to_owned(), |rest| rest.replace("%20", " "));
    let path = if let Some(rest) = text.strip_prefix("~/") {
        PathBuf::from(env::var_os("HOME")?).join(rest)
    } else if text.starts_with('/') {
        PathBuf::from(&text)
    } else if directory.as_os_str().is_empty() {
        return None;
    } else {
        directory.join(&text)
    };
    if !Path::new(&text).components().any(|one| matches!(one, Component::Normal(_))) {
        return None;
    }
    if REMOTE.iter().any(|one| path.starts_with(one)) && !path.starts_with(directory) {
        return Some(path);
    }
    let found = fs::metadata(&path).ok()?;
    // 只有一個字的資料夾名稱（`docs`、`src`）多半只是提到它
    (found.is_file() || (found.is_dir() && text.contains('/'))).then_some(path)
}

/// 打開一個位置：要讀檔案才知道看不看得了，在背景做
pub fn open(gui: &Gui, path: PathBuf, line: u32) {
    let looked = path.clone();
    gui.background(
        move |_context| if inspect::readable(&looked) { Ok(true) } else { inspect::reveal(&looked).map(|()| false) },
        move |done, outcome| {
            if report(done, outcome) == Some(true) {
                inspector::show_file(done, &path, line);
            }
        },
    );
}

fn icon(one: &Item) -> &str {
    match one.kind.as_str() {
        "folder" => match one.fact("git") {
            Some("repo") => "repository",
            Some(_) => "worktree",
            None => "folder",
        },
        "line" | "file" => "file",
        ATTACHMENT => "paperclip",
        "change" | "commit" => "git",
        "mr" => "pull-request",
        "release" => "tag",
        "web" => "globe",
        "queue" => plugins::icon("heavy"),
        "todo" | "memory" | "issue" | "session" => one.kind.as_str(),
        "quick" => plugins::icon("quick"),
        _ => "plugin",
    }
}

fn address(one: &Item) -> Option<&str> {
    let web = |text: &&str| text.starts_with("https://") || text.starts_with("http://");
    Some(one.code.as_str()).filter(web).or_else(|| one.fact("address").filter(web))
}

fn entry(one: &Item) -> RefEntry {
    let detail =
        one.place().map_or_else(|| one.fact("folder").or_else(|| address(one)).unwrap_or_default(), |(path, _)| path);
    let named = matches!(one.kind.as_str(), "commit" | "session" | "web" | "todo" | "quick" | "queue");
    RefEntry {
        icon: icon(one).into(),
        label: one.label().into(),
        detail: if detail == one.label() { "" } else { detail }.into(),
        opens: one.place().is_some() || named || address(one).is_some(),
    }
}

pub fn show(window: &AppWindow, refs: &[Item]) {
    let conversation = window.global::<Conversation<'_>>();
    let entries = refs.iter().map(entry).collect();
    sync(&conversation.get_refs(), entries, PartialEq::eq, |model| conversation.set_refs(model));
}

/// 打開訊息附的一項：位置在中間區或 Finder，記在本程式裡的換到它那裡，其他的用瀏覽器
fn open_ref(gui: &Gui, directory: &Path, one: &Item) {
    if let Some((path, line)) = one.place() {
        return open(gui, directory.join(path), line);
    }
    match one.kind.as_str() {
        "commit" => inspector::show_commit(gui, one.code.clone()),
        "session" => gui.select_now(&format!("session:{}", one.code)),
        "web" => gui.select_now(&format!("{PAGE_PREFIX}{}", one.code)),
        "todo" | "quick" => tab::choose(gui, &one.kind),
        "queue" => tab::choose(gui, "heavy"),
        _ => {
            if let Some(address) = address(one) {
                report(gui, inspect::open_url(address));
            }
        }
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let opening = Rc::clone(gui);
    window.global::<Conversation<'_>>().on_open_ref(move |index| {
        let found = opening.reply.attached(index);
        if let Some((directory, one)) = found {
            open_ref(&opening, &directory, &one);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::fs;

    use am_chat::refs::Item;

    use super::{entry, find};

    #[test]
    fn places_in_and_outside_the_folder_are_found_when_they_exist() {
        let root = tempfile::tempdir().unwrap();
        let shop = root.path().join("my shop");
        fs::create_dir_all(shop.join("src")).unwrap();
        fs::write(shop.join("src/a.rs"), "").unwrap();
        fs::write(root.path().join("note.txt"), "").unwrap();
        let outside = root.path().join("note.txt").display().to_string();
        assert_eq!(find(&shop, "src/a.rs"), Some(shop.join("src/a.rs")));
        assert_eq!(find(&shop, "src/"), Some(shop.join("src/")));
        assert!(find(&shop, &outside).is_some() && find(&shop, &format!("file://{outside}")).is_some());
        let spaced = format!("file://{}", shop.join("src/a.rs").display()).replace(' ', "%20");
        assert_eq!(find(&shop, &spaced), Some(shop.join("src/a.rs")));
        assert!(find(&shop, "/Volumes/gone/x.txt").is_some(), "點了才看在不在");
        for none in ["src", "/", "..", "./", "src/b.rs", "/no/such", "and/or"] {
            assert_eq!(find(&shop, none), None, "{none}");
        }
        assert_eq!(find("".as_ref(), "src/a.rs"), None);
    }

    #[test]
    fn a_row_says_what_it_is_and_whether_it_opens() {
        let item = |kind: &str, code: &str, title: &str| Item {
            kind: kind.to_owned(),
            code: code.to_owned(),
            title: title.to_owned(),
            ..Item::default()
        };
        let line = entry(&item("line", "src/a.rs:3", ""));
        assert_eq!((line.label.as_str(), line.detail.as_str(), line.opens), ("a.rs:3", "src/a.rs", true));
        let issue = entry(&item("issue", "https://e.com/3", "#3 Bug"));
        assert_eq!((issue.label.as_str(), issue.icon.as_str(), issue.opens), ("#3 Bug", "issue", true));
        let note = entry(&item("note", "1", "First"));
        assert_eq!((note.icon.as_str(), note.opens), ("plugin", false));
    }
}
