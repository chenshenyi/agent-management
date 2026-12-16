//! 搜尋資料夾裡的檔案內容。照 `.gitignore` 略過，可以指定或排除路徑 pattern。

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use ignore::WalkBuilder;
use ignore::overrides::{Override, OverrideBuilder};
use regex::{Regex, RegexBuilder};

/// 最多列幾個符合
pub const MATCH_LIMIT: usize = 2000;
/// 比這大的檔案不找
const FILE_LIMIT: u64 = 2 * 1024 * 1024;
/// 一行在符合處前後各留幾個字
const BEFORE: usize = 40;
const AFTER: usize = 120;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    /// 只找符合其中一個的路徑（gitignore 的寫法）
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// 從 1 起算
    pub line: usize,
    pub before: String,
    pub found: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMatches {
    pub path: String,
    pub matches: Vec<Match>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub files: usize,
    pub matches: usize,
    /// 到上限就停了
    pub truncated: bool,
}

fn expression(query: &Query) -> Result<Regex, String> {
    let pattern = if query.regex { query.pattern.clone() } else { regex::escape(&query.pattern) };
    RegexBuilder::new(&pattern)
        .case_insensitive(!query.case_sensitive)
        .build()
        .map_err(|error| format!("regex 寫法有錯：{error}"))
}

fn overrides(root: &Path, query: &Query) -> Result<Override, String> {
    let mut builder = OverrideBuilder::new(root);
    let excluded = query.exclude.iter().map(|one| format!("!{one}"));
    for pattern in query.include.iter().cloned().chain(excluded) {
        builder.add(&pattern).map_err(|error| format!("路徑 pattern 寫法有錯：{error}"))?;
    }
    builder.build().map_err(|error| format!("路徑 pattern 寫法有錯：{error}"))
}

/// 符合處與前後文；太長的行兩端截掉
fn excerpt(line: &str, start: usize, end: usize, number: usize) -> Match {
    let before = line.get(..start).unwrap_or_default().trim_start();
    let skipped = before.chars().count().saturating_sub(BEFORE);
    Match {
        line: number,
        before: before.chars().skip(skipped).collect(),
        found: line.get(start..end).unwrap_or_default().chars().take(AFTER).collect(),
        after: line.get(end..).unwrap_or_default().chars().take(AFTER).collect(),
    }
}

fn in_file(expression: &Regex, path: &Path, limit: usize) -> Vec<Match> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    if bytes.iter().take(8192).any(|&byte| byte == 0) {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let found = expression.find(line)?;
            Some(excerpt(line, found.start(), found.end(), index.saturating_add(1)))
        })
        .take(limit)
        .collect()
}

/// 找到一個檔案就交給 `emit`。`cancel` 變成真就停
pub fn search(
    root: &Path,
    query: &Query,
    cancel: &AtomicBool,
    mut emit: impl FnMut(FileMatches),
) -> Result<Summary, String> {
    let mut summary = Summary::default();
    if query.pattern.is_empty() {
        return Ok(summary);
    }
    let expression = expression(query)?;
    let walk = WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .max_filesize(Some(FILE_LIMIT))
        .overrides(overrides(root, query)?)
        .filter_entry(|entry| entry.file_name() != ".git")
        .sort_by_file_name(Ord::cmp)
        .build();
    for entry in walk.filter_map(Result::ok) {
        if cancel.load(Ordering::Relaxed) || summary.matches >= MATCH_LIMIT {
            summary.truncated = true;
            break;
        }
        if !entry.file_type().is_some_and(|kind| !kind.is_dir() && !kind.is_symlink()) {
            continue;
        }
        let matches = in_file(&expression, entry.path(), MATCH_LIMIT.saturating_sub(summary.matches));
        if matches.is_empty() {
            continue;
        }
        summary.files = summary.files.saturating_add(1);
        summary.matches = summary.matches.saturating_add(matches.len());
        let relative = entry.path().strip_prefix(root).unwrap_or_else(|_| entry.path());
        emit(FileMatches { path: relative.to_string_lossy().into_owned(), matches });
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    use super::{Query, search};

    fn run(root: &Path, query: &Query) -> Result<Vec<String>, String> {
        let mut found = Vec::new();
        search(root, query, &AtomicBool::new(false), |file| {
            found.extend(file.matches.iter().map(|one| format!("{}:{}:{}", file.path, one.line, one.found)));
        })?;
        Ok(found)
    }

    #[test]
    fn honours_case_regex_and_path_patterns() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for (file, content) in
            [("src/a.rs", "Foo\nfoo.bar\n"), ("docs/b.md", "foo\n"), (".gitignore", "skip\n"), ("skip", "foo")]
        {
            fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            fs::write(root.join(file), content).unwrap();
        }
        fs::write(root.join("binary"), b"foo\0").unwrap();
        let query = |pattern: &str| Query { pattern: pattern.to_owned(), ..Query::default() };

        assert_eq!(run(root, &query("foo")).unwrap(), ["docs/b.md:1:foo", "src/a.rs:1:Foo", "src/a.rs:2:foo"]);
        let cased = Query { case_sensitive: true, ..query("Foo") };
        assert_eq!(run(root, &cased).unwrap(), ["src/a.rs:1:Foo"]);
        assert_eq!(
            run(root, &query("o.b")).unwrap(),
            Vec::<String>::new().into_iter().chain(["src/a.rs:2:o.b".to_owned()]).collect::<Vec<_>>()
        );
        let pattern = Query { regex: true, include: vec!["*.rs".to_owned()], ..query("f.o$") };
        assert_eq!(run(root, &pattern).unwrap(), ["src/a.rs:1:Foo"]);
        let excluded = Query { exclude: vec!["src/".to_owned()], ..query("foo") };
        assert_eq!(run(root, &excluded).unwrap(), ["docs/b.md:1:foo"]);
        assert!(run(root, &Query { regex: true, ..query("(") }).unwrap_err().contains("regex"));
    }
}
