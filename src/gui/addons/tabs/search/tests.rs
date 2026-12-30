//! 搜尋分頁 plugin 的測試。

use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

use am_plugin::{Method, Plugin, Query, Response};

use super::Search;
use crate::actions::Context;

fn ask(
    plugin: &mut Search,
    directory: &Path,
    action: Option<&str>,
    item: Option<&str>,
    input: Option<&str>,
) -> Response {
    let query = Query {
        directory: Some(directory.to_path_buf()),
        action: action.map(str::to_owned),
        item: item.map(str::to_owned),
        input: input.map(str::to_owned),
        ..Query::default()
    };
    plugin.call(Method::Tab, &query).unwrap()
}

/// 等搜尋做完（回答的 `pending` 變成假）
fn settle(plugin: &mut Search, directory: &Path) -> Response {
    for _ in 0..200 {
        let found = ask(plugin, directory, None, None, None);
        if !found.pending {
            return found;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("search never finished");
}

fn ids(response: &Response) -> Vec<&str> {
    response.rows.iter().map(|row| row.id.as_str()).collect()
}

/// 舊的搜尋分頁會做的事，通用分頁也都要做得到
#[test]
fn everything_the_old_search_tab_did_still_works() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(directory.join("src")).unwrap();
    fs::write(directory.join("src/a.rs"), "let needle = 1;\nlet other = 2;\n").unwrap();
    fs::write(directory.join("b.txt"), "a Needle here\n").unwrap();
    let mut plugin = Search::new(Context::at(root.path()));

    // 沒有條件：只有欄位與開關
    let first = ask(&mut plugin, &directory, None, None, None);
    assert_eq!(first.fields.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["query"]);
    assert!(first.fields[0].inner.iter().any(|one| one.id == "regex") && first.rows.is_empty());
    assert_eq!(first.corner, []);

    // 打字不搜，Enter 才搜；大小寫不分，結果平行列出
    ask(&mut plugin, &directory, Some("set:query"), None, Some("needle"));
    assert_eq!(ask(&mut plugin, &directory, None, None, None).rows.len(), 0);
    ask(&mut plugin, &directory, Some("submit:query"), None, Some("needle"));
    let found = settle(&mut plugin, &directory);
    assert_eq!(ids(&found), ["f:b.txt", "m:b.txt:1", "f:src/a.rs", "m:src/a.rs:1"]);
    assert_eq!(found.lines, ["Matches: 2 · files: 2"]);
    let referred: Vec<&str> = found.rows.iter().map(|row| row.refer.as_str()).collect();
    assert_eq!(referred, ["file:b.txt", "line:b.txt:1", "file:src/a.rs", "line:src/a.rs:1"]);
    assert_eq!(found.corner.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["tree"]);
    assert_eq!(found.rows[0].expanded, Some(true));
    assert!(found.rows[1].segments.iter().any(|part| part.style == "match" && part.text == "Needle"));

    // 大小寫要分：只剩一個；regex
    ask(&mut plugin, &directory, Some("case"), None, None);
    assert_eq!(ids(&settle(&mut plugin, &directory)), ["f:src/a.rs", "m:src/a.rs:1"]);
    ask(&mut plugin, &directory, Some("regex"), None, Some(""));
    ask(&mut plugin, &directory, Some("set:query"), None, Some("ne+dle"));
    ask(&mut plugin, &directory, Some("run"), None, None);
    assert_eq!(settle(&mut plugin, &directory).rows.len(), 2);

    // 樹狀顯示：多一層資料夾；點檔案收合，點命中的行開檔案
    ask(&mut plugin, &directory, Some("view:tree"), None, None);
    let tree = ask(&mut plugin, &directory, None, None, None);
    assert_eq!(ids(&tree), ["d:src", "f:src/a.rs", "m:src/a.rs:1"]);
    assert_eq!(tree.rows[0].refer, "folder:src");
    let collapsed = ask(&mut plugin, &directory, None, Some("f:src/a.rs"), None);
    assert_eq!(ids(&collapsed), ["d:src", "f:src/a.rs"]);
    assert_eq!(collapsed.rows[1].expanded, Some(false));
    let opened = ask(&mut plugin, &directory, None, Some("m:src/a.rs:1"), None);
    assert_eq!(opened.open.map(|one| (one.path, one.line)), Some(("src/a.rs".to_owned(), 1)));

    // 其他欄位只在打開時出現；裡面有字就一直露著，也不能收
    let unfolded = ask(&mut plugin, &directory, Some("advanced"), None, None);
    assert_eq!(unfolded.fields.len(), 4);
    assert!(unfolded.toggles[0].checked && !unfolded.toggles[0].disabled);
    ask(&mut plugin, &directory, Some("advanced"), None, None);
    let filled = ask(&mut plugin, &directory, Some("set:exclude"), None, Some("docs/"));
    assert!(filled.fields.len() == 4 && filled.toggles[0].disabled);
    assert_eq!(ask(&mut plugin, &directory, Some("set:exclude"), None, Some("")).fields.len(), 1);

    // 取代：預覽要使用者確認，確認才寫；預覽的文字有數量
    ask(&mut plugin, &directory, Some("set:replacement"), None, Some("thread"));
    settle(&mut plugin, &directory);
    let preview = ask(&mut plugin, &directory, Some("replace-all"), None, None);
    let confirm = preview.confirm.unwrap();
    assert!(confirm.text.contains("Matches: 1 · files: 1 · to be replaced with “thread”"), "{}", confirm.text);
    assert_eq!(fs::read_to_string(directory.join("src/a.rs")).unwrap(), "let needle = 1;\nlet other = 2;\n");
    let done = ask(&mut plugin, &directory, Some(&confirm.action), Some(&confirm.item), None);
    assert!(done.reload && done.message.is_empty(), "{}", done.message);
    assert_eq!(fs::read_to_string(directory.join("src/a.rs")).unwrap(), "let thread = 1;\nlet other = 2;\n");
    // 沒有等確認的取代時不能直接確認
    assert_ne!(ask(&mut plugin, &directory, Some("confirm-replace"), None, None).message, "");

    // 條件記下來：重開（新的 plugin）還在
    let again = Search::new(Context::at(root.path()));
    assert!(again.options.regex && again.options.case_sensitive && again.options.tree);
    assert_eq!(again.options.replacement, "thread");
    // 不認得的動作是警告
    assert_ne!(ask(&mut plugin, &directory, Some("nonsense"), None, None).message, "");
}

/// 「取代」只換列出的第一個檔案的第一處；樹狀時資料夾全收著也一樣
#[test]
fn replacing_one_takes_the_first_listed_match() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(directory.join("src")).unwrap();
    fs::write(directory.join("src/c.rs"), "needle needle\n").unwrap();
    fs::write(directory.join("src/d.rs"), "needle\n").unwrap();
    let mut plugin = Search::new(Context::at(root.path()));
    ask(&mut plugin, &directory, Some("set:replacement"), None, Some("thread"));
    ask(&mut plugin, &directory, Some("view:tree"), None, None);
    ask(&mut plugin, &directory, Some("submit:query"), None, Some("needle"));
    settle(&mut plugin, &directory);
    ask(&mut plugin, &directory, None, Some("d:src"), None);
    let found = ask(&mut plugin, &directory, Some("replace-first"), None, None);
    let confirm = found.confirm.unwrap();
    assert_eq!(confirm.item, "src/c.rs");
    assert!(confirm.text.contains("Matches: 1 · files: 1"), "{}", confirm.text);
    ask(&mut plugin, &directory, Some(&confirm.action), Some(&confirm.item), None);
    assert_eq!(fs::read_to_string(directory.join("src/c.rs")).unwrap(), "thread needle\n");
    assert_eq!(fs::read_to_string(directory.join("src/d.rs")).unwrap(), "needle\n");
}

/// 搜尋會列不是 UTF-8 的檔案，但不能改寫：「取代」找下一個能改的，不能說沒有符合的
#[test]
fn replacing_one_skips_files_that_cannot_be_rewritten() {
    for tree in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("project");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("a"), b"x \xff\n").unwrap();
        let mut plugin = Search::new(Context::at(root.path()));
        plugin.options.tree = tree;
        ask(&mut plugin, &directory, Some("set:replacement"), None, Some("y"));
        ask(&mut plugin, &directory, Some("submit:query"), None, Some("x"));
        settle(&mut plugin, &directory);
        let refused = ask(&mut plugin, &directory, Some("replace-first"), None, None);
        assert!(refused.confirm.is_none() && refused.message.contains("UTF-8"), "{}", refused.message);

        fs::write(directory.join("b"), "x x\n").unwrap();
        ask(&mut plugin, &directory, Some("run"), None, None);
        assert_eq!(ids(&settle(&mut plugin, &directory))[0], "f:a");
        let asked = ask(&mut plugin, &directory, Some("replace-first"), None, None);
        assert_eq!(asked.confirm.unwrap().item, "b");
        ask(&mut plugin, &directory, Some("confirm-replace"), None, None);
        assert_eq!(fs::read(directory.join("a")).unwrap(), b"x \xff\n");
        assert_eq!(fs::read_to_string(directory.join("b")).unwrap(), "y x\n");
    }
}

/// 開 regex 時結果列出帶入原文之後的樣子；沒開時提醒 `$1` 只是普通的字
#[test]
fn captured_text_shows_in_the_preview_only_with_regex() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("project");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("a.rs"), "get_user()\n").unwrap();
    let mut plugin = Search::new(Context::at(root.path()));
    ask(&mut plugin, &directory, Some("set:replacement"), None, Some("load_$1"));
    ask(&mut plugin, &directory, Some("submit:query"), None, Some(r"get_(\w+)"));
    settle(&mut plugin, &directory);
    let plain = ask(&mut plugin, &directory, None, None, None);
    assert!(plain.lines.iter().any(|line| line.contains("as they are")), "{:?}", plain.lines);
    ask(&mut plugin, &directory, Some("regex"), None, None);
    settle(&mut plugin, &directory);
    let found = ask(&mut plugin, &directory, None, None, None);
    assert!(!found.lines.iter().any(|line| line.contains("as they are")), "{:?}", found.lines);
    let added: Vec<_> = found.rows.iter().flat_map(|row| &row.segments).filter(|one| one.style == "added").collect();
    assert_eq!(added.iter().map(|one| one.text.as_str()).collect::<Vec<_>>(), ["load_user"]);
    assert!(found.fields.iter().any(|field| field.placeholder.contains("$1")));
}
