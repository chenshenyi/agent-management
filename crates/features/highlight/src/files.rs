//! 資料夾裡有哪些類型的文字檔。類型的認法跟上色時一樣：先看完整的檔名，再看副檔名，沒有副檔名的用檔名，再沒有看第一行的 `#!`。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use ignore::{DirEntry, WalkBuilder};

use crate::Definition;

/// 最多走訪幾個項目；到了就停，結果標成不完整
const VISIT_LIMIT: usize = 1_000_000;
/// 判斷是不是文字檔時讀多少
const HEAD_BYTES: u64 = 8192;
/// 一種副檔名看過幾個檔都不是文字，就當成不是文字類型
const TRIES: usize = 20;

/// 一種檔案最多記住幾個位置
pub const KEPT: usize = 200;

/// 副檔名會認錯語言的檔名（不分大小寫）→ 語言名稱。對到名稱而不是要語言定義列出檔名，裝好的定義不必更新
const WHOLE: [(&str, &str); 5] = [
    ("cmakelists.txt", "cmake"),
    ("meson.build", "meson"),
    ("meson.options", "meson"),
    ("meson_options.txt", "meson"),
    ("nginx.conf", "nginx"),
];

fn whole(file: &str) -> Option<&'static str> {
    WHOLE.iter().find(|(one, _)| one.eq_ignore_ascii_case(file)).map(|&(_, language)| language)
}

/// 檔案路徑的語言名稱：完整檔名認得的（`CMakeLists.txt`）、副檔名，沒有的用檔名（`Makefile`）
#[must_use]
pub fn name(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    whole(file).unwrap_or_else(|| file.rsplit_once('.').map_or(file, |(_, extension)| extension))
}

/// 腳本第一行 `#!` 指的程式，去掉版本號
#[must_use]
pub fn shebang(first: &str) -> Option<String> {
    let mut words = first.strip_prefix("#!")?.split_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    let name = if program == "env" { words.next()? } else { program };
    Some(name.trim_end_matches(|letter: char| letter.is_ascii_digit() || letter == '.').to_owned())
}

/// 一種文字檔
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileType {
    /// 給人看的：`.rs`；沒有副檔名的、照完整檔名認的是檔名
    pub label: String,
    /// 查語言用的名稱（見 [`name`]），小寫
    pub name: String,
    pub files: usize,
    /// 其中一個檔案
    pub example: PathBuf,
    /// 檔案的位置，照路徑排；最多 [`KEPT`] 個
    pub paths: Vec<PathBuf>,
    /// 這些檔案第一行 `#!` 指的程式
    scripts: BTreeSet<String>,
}

impl FileType {
    /// 這個語言會替這種檔案上色
    #[must_use]
    pub fn matches(&self, language: &Definition) -> bool {
        let mut names = self.scripts.iter().chain([&self.name]);
        names.any(|one| language.extension_for(one).is_some())
    }
}

/// 掃描的結果
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// 多的在前面
    pub types: Vec<FileType>,
    /// 沒看完的資料夾（讀不到，或到了上限）：不能說「沒有」某種檔案
    pub incomplete: Vec<PathBuf>,
}

/// 文字檔不會有的控制字元：壓縮檔的開頭不一定有 NUL。換行、Tab、換頁與終端機的跳脫字元可以
const fn binary(byte: u8) -> bool {
    byte.is_ascii_control() && !matches!(byte, b'\t' | b'\n' | b'\r' | 0x08 | 0x0c | 0x1b)
}

/// 開頭沒有二進位的字元就當文字；空的檔案看不出來，不算
fn head(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(HEAD_BYTES).read_to_end(&mut bytes).ok()?;
    (!bytes.is_empty() && !bytes.iter().any(|one| binary(*one))).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

#[derive(Debug, Default)]
struct Tally {
    kind: FileType,
    text: bool,
    tried: usize,
}

impl Tally {
    fn add(&mut self, path: &Path, dotted: bool) {
        self.kind.files = self.kind.files.saturating_add(1);
        if self.kind.paths.len() < KEPT {
            self.kind.paths.push(path.to_path_buf());
        }
        // 沒有副檔名的每個都可能是不同語言的腳本，全部要看；有副檔名的確認是文字就夠了
        if dotted && (self.text || self.tried >= TRIES) {
            return;
        }
        self.tried = self.tried.saturating_add(1);
        let Some(text) = head(path) else {
            return;
        };
        self.kind.scripts.extend(text.lines().next().and_then(shebang));
        if !self.text {
            self.text = true;
            path.clone_into(&mut self.kind.example);
        }
    }
}

type Tallies = BTreeMap<(bool, String), Tally>;

fn record(found: &mut Tallies, entry: &DirEntry) {
    let file = entry.file_name().to_string_lossy();
    let dotted = file.contains('.');
    let kind = name(&file).to_lowercase();
    if kind.is_empty() {
        return;
    }
    // 照完整檔名認的自成一類，才不會標成 `.cmake`
    let (key, label) = match whole(&file) {
        Some(_) => (file.to_lowercase(), file.into_owned()),
        None => (kind.clone(), if dotted { format!(".{kind}") } else { file.into_owned() }),
    };
    let tally = found
        .entry((dotted, key))
        .or_insert_with(|| Tally { kind: FileType { label, name: kind, ..FileType::default() }, ..Tally::default() });
    tally.add(entry.path(), dotted);
}

/// 走訪這些資料夾，照 `.gitignore` 略過；不跟隨符號連結。包在別的裡面的資料夾只算一次
#[must_use]
pub fn scan(roots: &BTreeSet<PathBuf>) -> Found {
    scan_up_to(roots, VISIT_LIMIT)
}

#[expect(clippy::filetype_is_file, reason = "只讀一般檔案：打開 FIFO 會卡住")]
fn scan_up_to(roots: &BTreeSet<PathBuf>, limit: usize) -> Found {
    let outer = roots.iter().filter(|root| !roots.iter().any(|other| other != *root && root.starts_with(other)));
    let mut found = Tallies::new();
    let mut incomplete = Vec::new();
    let mut visited: usize = 0;
    for root in outer {
        let walk = WalkBuilder::new(root)
            .hidden(false)
            .require_git(false)
            .filter_entry(|entry| entry.file_name() != ".git" && entry.file_name() != ".DS_Store")
            .build();
        let mut whole = true;
        for entry in walk {
            visited = visited.saturating_add(1);
            if visited > limit {
                whole = false;
                break;
            }
            match entry {
                Ok(one) if one.file_type().is_some_and(|kind| kind.is_file()) => record(&mut found, &one),
                Ok(_) => {}
                Err(_) => whole = false,
            }
        }
        if !whole {
            incomplete.push(root.clone());
        }
    }
    let mut types: Vec<FileType> = found.into_values().filter(|one| one.text).map(|one| one.kind).collect();
    for one in &mut types {
        one.paths.sort();
    }
    types.sort_by(|left, right| right.files.cmp(&left.files).then_with(|| left.label.cmp(&right.label)));
    Found { types, incomplete }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use super::{Definition, KEPT, name, scan, scan_up_to, shebang};
    use std::path::PathBuf;

    #[test]
    fn scripts_without_an_extension_are_recognised_by_their_first_line() {
        assert_eq!(shebang("#!/bin/sh").as_deref(), Some("sh"));
        assert_eq!(shebang("#!/usr/bin/env python3").as_deref(), Some("python"));
        assert_eq!(shebang("#!/usr/bin/env -S bash").as_deref(), Some("-S"));
        assert_eq!(shebang("echo"), None);
    }

    #[test]
    fn whole_file_names_are_checked_before_extensions() {
        let cases = [
            ("CMakeLists.txt", "cmake"),
            ("a.b/cmakelists.TXT", "cmake"),
            ("MyCMakeLists.txt", "txt"),
            ("sub/meson.build", "meson"),
            ("meson_options.txt", "meson"),
            ("meson.options", "meson"),
            ("/etc/nginx/nginx.conf", "nginx"),
            ("other.conf", "conf"),
            ("requirements.txt", "txt"),
            ("/a/go.mod", "mod"),
            (".gitignore", "gitignore"),
            ("src/Makefile", "Makefile"),
        ];
        for (path, expected) in cases {
            assert_eq!(name(path), expected, "{path}");
        }
    }

    #[test]
    fn files_recognised_by_their_whole_name_are_their_own_type() {
        let directory = tempfile::tempdir().unwrap();
        for file in ["CMakeLists.txt", "notes.txt", "toolchain.cmake"] {
            fs::write(directory.path().join(file), "x").unwrap();
        }
        let found = scan(&BTreeSet::from([directory.path().to_path_buf()]));
        let cmake = Definition::parse("extensions = [\"cmake\"]").unwrap();
        let shown: Vec<(&str, bool)> =
            found.types.iter().map(|one| (one.label.as_str(), one.matches(&cmake))).collect();
        assert_eq!(shown, [(".cmake", true), (".txt", false), ("CMakeLists.txt", true)]);
    }

    #[test]
    fn counts_text_files_by_type_and_skips_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let files: [(&str, &[u8]); 12] = [
            ("a/one.RS", b"fn main() {}"),
            ("a/two.rs", b"//"),
            ("a/picture.png", b"\x89PNG\0"),
            ("a/pack.gz", b"\x1f\x8b\x08"),
            ("a/big5.txt", b"\xa4\xa4\xa4\xe5\n"),
            ("a/empty.nothing", b""),
            (".gitignore", b"/build\n"),
            ("build/out.js", b"x"),
            (".git/hooks/x.py", b"x"),
            ("LICENSE", b"MIT"),
            ("bin/run", b"#!/usr/bin/env python3\n"),
            ("bin/deep/run", b"#!/bin/sh\n"),
        ];
        for (name, bytes) in files {
            let file = root.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, bytes).unwrap();
        }
        // 裡面那一層也匯入了：不重複算
        let found = scan(&BTreeSet::from([root.join("a"), root.to_path_buf()]));
        let shown: Vec<(&str, usize)> = found.types.iter().map(|one| (one.label.as_str(), one.files)).collect();
        assert_eq!(shown, [(".rs", 2), ("run", 2), (".gitignore", 1), (".txt", 1), ("LICENSE", 1)]);
        assert_eq!(found.incomplete, Vec::<PathBuf>::new());
        assert_eq!(found.types[0].paths, [root.join("a/one.RS"), root.join("a/two.rs")]);
        assert_eq!(found.types[1].paths, [root.join("bin/deep/run"), root.join("bin/run")]);
        let language = |text: &str| Definition::parse(text).unwrap();
        let used = |text: &str| found.types.iter().filter(|one| one.matches(&language(text))).count();
        assert_eq!(used("extensions = [\"rs\"]"), 1);
        assert_eq!(used("extensions = [\"js\"]"), 0);
        // 同名的腳本各是不同語言，兩種都算用到
        assert_eq!((used("extensions = [\"sh\"]"), used("extensions = [\"py\"]\nnames = [\"python\"]")), (1, 1));
    }

    #[test]
    fn only_so_many_places_are_kept_but_every_file_is_counted() {
        let directory = tempfile::tempdir().unwrap();
        for index in 0..=KEPT {
            fs::write(directory.path().join(format!("{index}.rs")), "x").unwrap();
        }
        let found = scan(&BTreeSet::from([directory.path().to_path_buf()]));
        assert_eq!((found.types[0].files, found.types[0].paths.len()), (KEPT + 1, KEPT));
    }

    #[test]
    fn folders_that_were_not_read_to_the_end_are_reported() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a.rs", "b.rs", "c.rs"] {
            fs::write(directory.path().join(name), "x").unwrap();
        }
        let root = directory.path().to_path_buf();
        assert_eq!(scan_up_to(&BTreeSet::from([root.clone()]), 2).incomplete, [root]);
        let gone = directory.path().with_file_name("not-there");
        assert_eq!(scan(&BTreeSet::from([gone.clone()])).incomplete, [gone]);
    }
}
