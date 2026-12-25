//! 文件分頁 plugin 的測試。

use std::fs;
use std::path::Path;
use std::process::Command;

use am_plugin::{Method, Plugin, Query, Response};

use super::files::Files;
use crate::actions::Context;

fn ask(
    plugin: &mut Files,
    directory: &Path,
    action: Option<&str>,
    item: Option<&str>,
    input: Option<&str>,
    target: Option<&str>,
) -> Response {
    let query = Query {
        directory: Some(directory.to_path_buf()),
        action: action.map(str::to_owned),
        item: item.map(str::to_owned),
        input: input.map(str::to_owned),
        target: target.map(str::to_owned),
        ..Query::default()
    };
    plugin.call(Method::Tab, &query).unwrap()
}

fn ids(response: &Response) -> Vec<&str> {
    response.rows.iter().map(|row| row.id.as_str()).collect()
}

/// 舊的文件分頁會做的事，通用分頁也都要做得到
#[test]
#[expect(clippy::too_many_lines, reason = "一個測試走完舊分頁的每項功能")]
fn everything_the_old_files_tab_did_still_works() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(directory.join("src")).unwrap();
    fs::write(directory.join("src/a.rs"), "fn main() {}").unwrap();
    fs::write(directory.join("b.txt"), "b").unwrap();
    let git = |arguments: &[&str]| {
        let done = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@e.com"])
            .args(arguments)
            .current_dir(&directory)
            .status()
            .unwrap();
        assert!(done.success());
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "start"]);
    let mut plugin = Files::new(Context::at(root.path()));
    let go = |tab: &mut Files, action: Option<&str>, item: Option<&str>, input: Option<&str>, target: Option<&str>| {
        ask(tab, &directory, action, item, input, target)
    };

    // 樹：資料夾在前，收著；有圖示、拖曳、右鍵選單
    let first = go(&mut plugin, None, None, None, None);
    assert_eq!(ids(&first), ["d:src", "f:b.txt"]);
    assert_eq!(
        (first.rows[0].icon.as_str(), first.rows[0].expanded, first.rows[0].drag),
        ("folder", Some(false), true)
    );
    assert_eq!(
        first.rows[0].menu.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(),
        ["reveal", "new-file", "new-folder", "rename", "trash"]
    );
    // 檔案的圖示照檔名分類
    assert_eq!(first.rows[1].icon, "file-text");
    // 檔案才能用編輯器打開；刪掉的什麼都打不開
    assert_eq!(first.rows[1].menu[0].id, "open-editor");
    fs::remove_file(directory.join("b.txt")).unwrap();
    let gone = go(&mut plugin, Some("changed-only"), None, None, None);
    assert_eq!((ids(&gone), gone.rows[0].menu[0].id.as_str()), (vec!["f:b.txt"], "new-file"));
    go(&mut plugin, Some("changed-only"), None, None, None);
    fs::write(directory.join("b.txt"), "b").unwrap();
    assert_eq!(first.menu.len(), 2);

    // 點資料夾展開；點檔案請主程式打開它；點已刪的檔案看它刪了什麼
    let opened = go(&mut plugin, None, Some("d:src"), None, None);
    assert_eq!(ids(&opened), ["d:src", "f:src/a.rs", "f:b.txt"]);
    assert!(opened.rows[0].selected);
    let file = go(&mut plugin, None, Some("f:src/a.rs"), None, None);
    assert_eq!(file.open.map(|one| one.path), Some("src/a.rs".to_owned()));
    // 定時重讀不會把選取清掉，也不會再打開什麼
    let again = go(&mut plugin, None, None, None, None);
    assert!(again.open.is_none() && again.rows[1].selected);

    // 改動：只看改動、狀態色
    fs::write(directory.join("b.txt"), "changed").unwrap();
    let changed = go(&mut plugin, Some("changed-only"), None, None, None);
    assert_eq!(ids(&changed), ["f:b.txt"]);
    assert_eq!(changed.rows[0].tone, "git-modified");
    go(&mut plugin, Some("changed-only"), None, None, None);

    // 依名稱找
    assert_eq!(ids(&go(&mut plugin, Some("set:filter"), None, Some("a.rs"), None)), ["d:src", "f:src/a.rs"]);
    go(&mut plugin, Some("set:filter"), None, Some(""), None);

    // 新增：先問名稱（在資料夾上放進去，在檔案上放旁邊）；建好後上層展開、新檔案請主程式打開
    let ask_name = go(&mut plugin, Some("new-file"), Some("f:src/a.rs"), None, None);
    let prompt = ask_name.prompt.unwrap();
    assert_eq!((prompt.action.as_str(), prompt.item.as_str()), ("create-file", "src"));
    let created = go(&mut plugin, Some("create-file"), Some("src"), Some("new.rs"), None);
    assert!(directory.join("src/new.rs").is_file());
    assert_eq!(created.open.map(|one| one.path), Some("src/new.rs".to_owned()));
    let folder = go(&mut plugin, Some("create-folder"), Some(""), Some("docs"), None);
    assert!(directory.join("docs").is_dir() && ids(&folder).contains(&"d:docs"));

    // 改名：預設值是舊名稱；展開跟著改，中間欄跟過去
    let rename = go(&mut plugin, Some("rename"), Some("d:src"), None, None).prompt.unwrap();
    assert_eq!(rename.value, "src");
    let renamed = go(&mut plugin, Some("do-rename"), Some("d:src"), Some("lib"), None);
    assert_eq!(
        renamed.moved.iter().map(|one| (one.from.as_str(), one.to.as_str())).collect::<Vec<_>>(),
        [("src", "lib")]
    );
    assert!(ids(&renamed).contains(&"f:lib/a.rs"), "{:?}", ids(&renamed));

    // 拖曳：落在資料夾上放進去、落在檔案上放旁邊、沒有落點是根目錄
    let moved = go(&mut plugin, Some("move"), Some("f:b.txt"), None, Some("d:docs"));
    assert!(directory.join("docs/b.txt").is_file());
    assert_eq!(moved.moved[0].to, "docs/b.txt");
    go(&mut plugin, Some("move"), Some("f:docs/b.txt"), None, Some("f:lib/a.rs"));
    assert!(directory.join("lib/b.txt").is_file());
    go(&mut plugin, Some("move"), Some("f:lib/b.txt"), None, Some(""));
    assert!(directory.join("b.txt").is_file());

    // 移到垃圾桶：先確認；做完中間欄關掉
    let confirm = go(&mut plugin, Some("trash"), Some("f:b.txt"), None, None).confirm.unwrap();
    assert!(confirm.text.contains("b.txt") && confirm.action == "do-trash");
    assert!(directory.join("b.txt").is_file(), "confirming first, nothing is deleted yet");

    // 不認得的動作是警告
    assert_ne!(go(&mut plugin, Some("nonsense"), None, None, None).message, "");
}
