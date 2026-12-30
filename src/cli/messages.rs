//! 掃原始碼裡全部要翻的句子：擋寫死的中文（畫面與命令列的字一律寫英文，翻譯在語系 plugin）。
//!
//! - `AM_LOCALES` 指到語系 repo（`agent-management-locales`）的 `plugins/`：每個語系檔都要翻到全部的句子、沒有用不到的。
//! - `AM_MESSAGES` 是一個檔案路徑：把全部的句子寫成語系檔的樣子，新增語系時從它開始。

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Command, CommandFactory as _};

use super::Cli;
use am_core::locale::placeholders;
use am_market::locale::AppLocale;

/// 原始碼的一小塊：一個字串，或字串以外的一段（識別字、一個符號）
#[derive(Debug, PartialEq, Eq)]
enum Token {
    Text(String),
    Other(String),
}

/// 句子 → 第一次出現的檔案
type Found = BTreeMap<String, String>;

/// 切成 [`Token`]，註解丟掉；Rust 與 `.slint` 都夠用
fn tokens(source: &str) -> Vec<Token> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        if rest.starts_with("//") {
            rest = rest.find('\n').map_or("", |at| rest.split_at(at).1);
        } else if rest.starts_with("/*") {
            rest = rest.split_once("*/").map_or("", |(_, after)| after);
        } else if let Some((text, after)) = raw(rest) {
            found.push(Token::Text(text));
            rest = after;
        } else if let Some(inside) = rest.strip_prefix('"') {
            let (text, after) = quoted(inside);
            found.push(Token::Text(text));
            rest = after;
        } else if let Some(after) = character(rest) {
            rest = after;
        } else if first.is_alphanumeric() || first == '_' {
            let end = rest.find(|one: char| !one.is_alphanumeric() && one != '_').unwrap_or(rest.len());
            let (word, after) = rest.split_at(end);
            found.push(Token::Other(word.to_owned()));
            rest = after;
        } else {
            if !first.is_whitespace() {
                found.push(Token::Other(first.to_string()));
            }
            rest = rest.split_at(first.len_utf8()).1;
        }
    }
    found
}

/// `r"…"`、`r#"…"#`
fn raw(rest: &str) -> Option<(String, &str)> {
    let marked = rest.strip_prefix('r')?;
    let start = marked.trim_start_matches('#');
    let inside = start.strip_prefix('"')?;
    let end = format!("\"{}", "#".repeat(marked.len() - start.len()));
    inside.split_once(&end).map(|(text, after)| (text.to_owned(), after))
}

/// 引號之後到結尾的引號，還原跳脫
fn quoted(inside: &str) -> (String, &str) {
    let mut text = String::new();
    let mut chars = inside.char_indices();
    while let Some((at, one)) = chars.next() {
        match one {
            '"' => return (text, inside.split_at(at + 1).1),
            '\\' => match chars.next().map(|(_, escaped)| escaped) {
                Some('n') => text.push('\n'),
                Some('t') => text.push('\t'),
                // 換行接續：下一行開頭的空白不算
                Some('\n') => {
                    let left = chars.as_str().trim_start();
                    let (more, after) = quoted(left);
                    text.push_str(&more);
                    return (text, after);
                }
                Some(other) => text.push(other),
                None => break,
            },
            other => text.push(other),
        }
    }
    (text, "")
}

/// 字元（`'"'`）整個跳過，才不會把引號當成字串開頭；生命週期（`'a`）不算
fn character(rest: &str) -> Option<&str> {
    let inside = rest.strip_prefix('\'')?;
    if inside.starts_with('\\') {
        return inside.split_at(2).1.split_once('\'').map(|(_, after)| after);
    }
    let mut chars = inside.chars();
    chars.next()?;
    chars.as_str().strip_prefix('\'')
}

/// 一個檔案裡要翻的句子（`原文` 或 `原文##情境`）
fn messages(all: &[Token]) -> Vec<String> {
    let mut found = Vec::new();
    for (at, token) in all.iter().enumerate() {
        let Token::Other(name) = token else {
            continue;
        };
        let mut next = all[at + 1..].iter().filter(|one| !matches!(one, Token::Other(bang) if bang == "!"));
        if next.next() != Some(&Token::Other("(".to_owned())) {
            continue;
        }
        let texts: Vec<&Token> = next.collect();
        let text = |index: usize| match texts.get(index) {
            Some(Token::Text(text)) => Some(text.clone()),
            _ => None,
        };
        let is = |index: usize, symbol: &str| matches!(texts.get(index), Some(Token::Other(one)) if one == symbol);
        match name.as_str() {
            // `.slint` 的 `@tr("情境" => "原文")`
            "tr" if is(1, "=") && is(2, ">") => found.extend(joined(text(3), text(0))),
            // `.slint` 的 `@tr("一個" | "好幾個" % n)`：複數那一句是鍵
            "tr" if is(1, "|") => found.extend(text(2)),
            "tr" | "trf" | "msg" => found.extend(text(0)),
            "tr_in" | "msg_in" => found.extend(joined(text(2), text(0))),
            // 複數那一句是鍵
            "trn" => {
                let bar = (0..texts.len()).find(|&index| is(index, "|") && text(index + 1).is_some());
                found.extend(bar.and_then(|index| text(index + 1)));
            }
            _ => {}
        }
    }
    found
}

fn joined(source: Option<String>, context: Option<String>) -> Option<String> {
    Some(format!("{}##{}", source?, context?))
}

fn is_chinese(text: &str) -> bool {
    text.chars().any(|one| matches!(one, '\u{3000}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}'))
}

/// 寫死的中文；lint 例外的理由（`reason = "…"`）是給開發者看的
fn hard_coded(all: &[Token]) -> Vec<&str> {
    let reason = |at: usize| {
        let before = at.checked_sub(2).and_then(|start| all.get(start));
        matches!(before, Some(Token::Other(name)) if name == "reason")
    };
    let chinese = all.iter().enumerate().filter_map(|(at, one)| match one {
        Token::Text(text) if is_chinese(text) && !reason(at) => Some(text.as_str()),
        Token::Text(_) | Token::Other(_) => None,
    });
    chinese.collect()
}

fn walk(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            // 示範程式不是 App 的一部分
            if !["layout_tests", "tests", "e2e", "lines-demo"].contains(&name.as_str()) {
                walk(&path, files);
            }
            continue;
        }
        let test = ["test", "tests", "e2e", "messages"].iter().any(|end| name.ends_with(end));
        if path.extension().is_some_and(|end| end == "slint" || (end == "rs" && !test)) {
            files.push(path);
        }
    }
}

/// 每個檔案去掉測試之後的內容
fn sources() -> Vec<(String, Vec<Token>)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for folder in ["src", "crates", "ui"] {
        walk(&root.join(folder), &mut files);
    }
    files.sort();
    let shipped = |path: PathBuf| {
        let text = fs::read_to_string(&path).unwrap();
        // 測試模組都放在檔案最後
        let end = text.find("#[cfg(test)]\nmod tests {").unwrap_or(text.len());
        (path.strip_prefix(root).unwrap().display().to_string(), tokens(text.split_at(end).0))
    };
    files.into_iter().map(shipped).collect()
}

/// 命令列說明：不顯示的命令不算
fn help(command: &Command, found: &mut Found) {
    let mut add = |text: Option<String>| {
        if let Some(text) = text {
            found.entry(text).or_insert_with(|| format!("--help {}", command.get_name()));
        }
    };
    add(command.get_about().map(ToString::to_string));
    add(command.get_long_about().map(ToString::to_string));
    for arg in command.get_arguments() {
        add(arg.get_help().map(ToString::to_string));
        add(arg.get_long_help().map(ToString::to_string));
    }
    for inside in command.get_subcommands().filter(|one| !one.is_hide_set()) {
        help(inside, found);
    }
}

fn every_message() -> Found {
    let mut found = Found::new();
    for (file, all) in sources() {
        for text in messages(&all) {
            found.entry(text).or_insert_with(|| file.clone());
        }
    }
    help(&Cli::command(), &mut found);
    found
}

#[test]
fn text_is_written_in_english_and_translated_by_a_language_plugin() {
    let all = sources();
    let wrong: Vec<String> = all
        .iter()
        .flat_map(|(file, all)| hard_coded(all).into_iter().map(move |text| format!("{file}: {text}")))
        .collect();
    assert!(wrong.is_empty(), "use tr(\"English\") or @tr(\"English\"):\n{}", wrong.join("\n"));
    let found = every_message();
    assert!(found.len() > 1000, "only {} messages found: the scanner is broken", found.len());
    let chinese: Vec<_> = found.iter().filter(|(text, _)| is_chinese(text)).collect();
    assert!(chinese.is_empty(), "{chinese:?}");
    if let Some(file) = env::var_os("AM_MESSAGES") {
        let lines =
            found.iter().map(|(text, from)| format!("# {from}\n{0} = {0}\n", serde_json::to_string(text).unwrap()));
        fs::write(file, format!("code = \"xx\"\nname = \"\"\n\n[messages]\n{}", lines.collect::<String>())).unwrap();
    }
}

#[test]
fn every_language_plugin_translates_everything() {
    let Some(root) = env::var_os("AM_LOCALES").map(PathBuf::from) else {
        return;
    };
    let wanted = every_message();
    let mut checked = 0;
    for entry in fs::read_dir(root).unwrap() {
        let folder = entry.unwrap().path();
        if !folder.file_name().unwrap().to_string_lossy().starts_with("locale-") {
            continue;
        }
        let found = AppLocale::parse(&fs::read_to_string(folder.join("messages.toml")).unwrap()).unwrap();
        let mut wrong = Vec::new();
        for (text, from) in &wanted {
            let source = text.split("##").next().unwrap();
            match found.messages.get(text) {
                None => wrong.push(format!("missing ({from}): {text}")),
                Some(new) if placeholders(new) != placeholders(source) => {
                    wrong.push(format!("placeholders ({from}): {text} -> {new}"));
                }
                Some(_) => {}
            }
        }
        wrong
            .extend(found.messages.keys().filter(|one| !wanted.contains_key(*one)).map(|one| format!("unused: {one}")));
        assert!(wrong.is_empty(), "{}: {}\n{}", folder.display(), wrong.len(), wrong.join("\n"));
        checked += 1;
    }
    assert!(checked > 0, "no locale-* folder there");
}

#[test]
fn the_scanner_reads_every_way_to_write_a_message() {
    let source = r#"
        // tr("comment")
        let a = tr("plain \"x\" \
                    joined"); let c = '"'; fn f<'a>() {}
        trf!("with {name}", name = 1); trn!(n = 2, "{n} file" | "{n} files");
        tr_in("menu", "Open"); msg(r"raw q"); other("no");
        @tr("state" => "Open")  @tr("one {n}" | "many {n}" % 2)
    "#;
    let found = messages(&tokens(source));
    let wanted = ["plain \"x\" joined", "with {name}", "{n} files", "Open##menu", "raw q", "Open##state", "many {n}"];
    assert_eq!(found, wanted);
    assert_eq!(hard_coded(&tokens(r#"reason = "理由" x("寫死")"#)), ["寫死"]);
}
