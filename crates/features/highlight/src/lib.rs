//! 語法上色。語言是一份宣告式的定義（TOML）：副檔名加上規則；沒寫規則的用引擎內建的。
//! 定義檔不執行任何東西，語言 plugin 就只是這一個檔；App 不帶任何語言，從市集裝（`agent-management-syntax` 的 `lang-*`）。

pub mod embed;
pub mod files;
mod rules;

pub use rules::Rule;

use std::collections::BTreeMap;

use am_core::locale::tr;
use am_core::trf;
use regex::RegexBuilder;
use serde::Deserialize;
use synoptic::{Highlighter, TokOpt};

/// 比這長的行不上色
const LINE_CHARS: usize = 2000;
/// 定義檔最多幾條規則、一條多長
const RULES: usize = 200;
const PATTERN_BYTES: usize = 2000;
/// 一條規則編譯後最多佔多少
const COMPILED_BYTES: usize = 256 * 1024;

/// 片段的種類；畫面決定顏色
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Keyword,
    Text,
    Comment,
    Number,
    Boolean,
    Type,
    Namespace,
    Function,
    Macro,
    Attribute,
    Key,
    Link,
    Tag,
    Heading,
    Operator,
    Reference,
}

/// 單一符合的規則
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Word {
    pub kind: String,
    pub pattern: String,
}

/// 有頭有尾、可以跨行的規則
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delimited {
    pub kind: String,
    pub start: String,
    pub end: String,
    /// `\` 可以跳脫結尾
    #[serde(default)]
    pub escapable: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Definition {
    /// markdown 程式碼區塊標的語言名稱
    pub names: Vec<String>,
    pub extensions: Vec<String>,
    /// 沒有自己規則時，這些副檔名借用引擎內建的哪一種（例：`svg` 用 `xml`）
    pub like: BTreeMap<String, String>,
    pub keywords: Vec<Word>,
    pub blocks: Vec<Delimited>,
    /// 照順序登記的規則；跟 `keywords`、`blocks` 擇一
    pub rules: Vec<Rule>,
    #[serde(skip)]
    compiled: rules::Compiled,
}

fn kind(name: &str) -> Kind {
    match name {
        "comment" | "quote" => Kind::Comment,
        "string" | "character" => Kind::Text,
        "digit" | "number" => Kind::Number,
        "boolean" => Kind::Boolean,
        "keyword" => Kind::Keyword,
        "tag" => Kind::Tag,
        "header" | "heading" => Kind::Heading,
        "struct" | "type" => Kind::Type,
        "namespace" | "table" => Kind::Namespace,
        "function" => Kind::Function,
        "macro" => Kind::Macro,
        "attribute" => Kind::Attribute,
        "key" => Kind::Key,
        "link" => Kind::Link,
        "operator" => Kind::Operator,
        "reference" => Kind::Reference,
        _ => Kind::Plain,
    }
}

/// 引擎遇到不合法的規則會中止，所以先在這裡擋下
fn check(pattern: &str) -> Result<(), String> {
    if pattern.len() > PATTERN_BYTES {
        return Err(tr("The rule is too long").to_owned());
    }
    let built = RegexBuilder::new(pattern).size_limit(COMPILED_BYTES).build();
    let expression = built.map_err(|error| trf!("Invalid rule: {error}", error))?;
    if expression.is_match("") {
        return Err(trf!("A rule must not match an empty string: {pattern}", pattern));
    }
    Ok(())
}

impl Definition {
    /// 安裝前用：[`Self::load`] 再把每條規則編譯檢查過
    ///
    /// # Errors
    ///
    /// 不是合法的定義檔、規則太多，或某條規則不能用。
    pub fn parse(text: &str) -> Result<Self, String> {
        let definition = Self::load(text)?;
        rules::check_patterns(&definition)?;
        Ok(definition)
    }

    /// 載入裝好的定義：只看格式，不編譯規則（裝很多語言時才不會卡住畫面）。
    /// 規則到第一次用到才檢查，不能用的那個語言不上色
    ///
    /// # Errors
    ///
    /// 不是合法的定義檔、沒有副檔名、規則太多，或 `[[rules]]` 的欄位湊不起來。
    pub fn load(text: &str) -> Result<Self, String> {
        let definition: Self = toml::from_str(text)
            .map_err(|error| trf!("Could not understand the language definition: {error}", error))?;
        if definition.extensions.is_empty() {
            return Err(tr("A language definition needs extensions").to_owned());
        }
        let count = [definition.keywords.len(), definition.blocks.len(), definition.rules.len()];
        if count.into_iter().fold(0, usize::saturating_add) > RULES {
            return Err(trf!("More than {rules} rules", rules = RULES));
        }
        rules::check_shapes(&definition)?;
        Ok(definition)
    }

    /// 這份定義認得的副檔名；`name` 是語言名稱時回傳它代表的副檔名
    #[must_use]
    pub fn extension_for(&self, name: &str) -> Option<&str> {
        let name = name.to_lowercase();
        let own = self.extensions.iter().find(|one| **one == name);
        let named = self.names.contains(&name).then(|| self.extensions.first()).flatten();
        own.or(named).map(String::as_str)
    }

    fn engine(&self, extension: &str) -> Option<Highlighter> {
        if rules::has_rules(self) {
            return rules::own_engine(self, extension);
        }
        synoptic::from_extension(self.like.get(extension).map_or(extension, String::as_str), 4)
    }

    /// 每一行切成（文字, 種類）；接起來一定等於原本那一行。`lines` 裡的 tab 要先換成空白
    #[must_use]
    pub fn highlight(&self, extension: &str, lines: &[&str]) -> Vec<Vec<(String, Kind)>> {
        let plain = |line: &str| vec![(line.to_owned(), Kind::Plain)];
        let short = |line: &str| line.chars().take(LINE_CHARS.saturating_add(1)).count() <= LINE_CHARS;
        let document: Vec<String> =
            lines.iter().map(|&line| if short(line) { line.to_owned() } else { String::new() }).collect();
        let Some(mut engine) = self.engine(extension) else {
            return lines.iter().map(|line| plain(line)).collect();
        };
        engine.run(&document);
        let rows = lines.iter().zip(&document).enumerate().map(|(row, (&line, kept))| {
            let spans: Vec<(String, Kind)> = engine
                .line(row, kept)
                .into_iter()
                .map(|token| match token {
                    TokOpt::Some(text, name) => (text, kind(&name)),
                    TokOpt::None(text) => (text, Kind::Plain),
                })
                .collect();
            let whole: String = spans.iter().map(|(text, _)| text.as_str()).collect();
            if whole == line { spans } else { plain(line) }
        });
        rows.collect()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use std::{env, fs};

    use super::{Definition, Kind};

    /// 每種檔案的一小段範例：一定要有至少一段上了色（引擎遇到不認得的副檔名只會回傳空的，不報錯）
    const SAMPLES: [(&str, &str); 28] = [
        ("rs", "fn main() { let x = \"a\"; } // c"),
        ("py", "def f(x):  # c\n    return \"s\""),
        ("js", "const x = \"a\"; // c"),
        ("ts", "const x: number = 1; // c"),
        ("c", "int main() { return 0; } // c"),
        ("go", "func main() { x := \"a\" } // c"),
        ("swift", "let x = \"a\" // c"),
        ("sh", "echo \"a\" # c"),
        ("pre-commit", "echo \"a\" # c"),
        ("html", "<a href=\"x\">y</a>"),
        ("css", "a { color: red; } /* c */"),
        ("svg", "<svg width=\"1\"><path d=\"M0\"/></svg>"),
        ("json", "{\"a\": 1, \"b\": \"c\"}"),
        ("jsonl", "{\"a\": 1}"),
        ("tfstate", "{\"a\": 1}"),
        ("toml", "a = \"b\" # c"),
        ("lock", "name = \"b\" # c"),
        ("yml", "a: \"b\" # c"),
        ("tf", "resource \"a\" \"b\" {} # c"),
        ("md", "# 標題\n**粗**"),
        ("sql", "SELECT 1 -- c"),
        ("lean", "theorem foo : Nat := by simp -- c"),
        ("slint", "export component A inherits Rectangle { width: 10px; } // c"),
        ("gitignore", "# c"),
        ("gitattributes", "# c"),
        ("rb", "def f; \"a\"; end # c"),
        ("java", "class A { int x = 1; } // c"),
        ("lua", "local x = \"a\" -- c"),
    ];

    /// 語言定義在 plugin repo（`AM_LANGUAGE_PLUGINS` 指到它的 `plugins/` 資料夾）；沒設就跳過
    fn published() -> Option<Vec<Definition>> {
        let root = PathBuf::from(env::var_os("AM_LANGUAGE_PLUGINS")?);
        let mut found = Vec::new();
        for entry in fs::read_dir(root).unwrap() {
            let file = entry.unwrap().path().join("language.toml");
            if let Ok(text) = fs::read_to_string(file) {
                found.push(Definition::parse(&text).unwrap());
            }
        }
        Some(found)
    }

    #[test]
    fn every_listed_file_type_really_gets_colored() {
        let Some(definitions) = published() else {
            return;
        };
        for (name, sample) in SAMPLES {
            let found = definitions.iter().find_map(|one| one.extension_for(name).map(|extension| (one, extension)));
            let (definition, extension) = found.unwrap_or_else(|| panic!("沒有語言認得 {name}"));
            let lines: Vec<&str> = sample.lines().collect();
            let colored =
                definition.highlight(extension, &lines).iter().flatten().any(|(_, kind)| *kind != Kind::Plain);
            assert!(colored, "{name} 沒有上到任何顏色");
        }
    }

    /// 一種語言一個 plugin：沒有兩個搶同一個副檔名，列出來的副檔名也都真的有規則
    #[test]
    fn languages_do_not_overlap_and_have_no_dead_extensions() {
        let mut owned = BTreeSet::new();
        for definition in published().unwrap_or_default() {
            for extension in &definition.extensions {
                assert!(owned.insert(extension.clone()), "兩個語言都認 {extension}");
                let sample = [
                    "\"a\" 'b' 12 # c",
                    "# c",
                    "// c",
                    "-- c",
                    "% c",
                    "; c",
                    "! c",
                    "/* c */",
                    "<a b=\"c\">",
                    "@@ -1 +1 @@",
                ];
                let rows = definition.highlight(extension, &sample);
                assert!(rows.iter().flatten().any(|(_, kind)| *kind != Kind::Plain), "{extension} 沒有規則");
            }
        }
    }

    fn kinds(definition: &Definition, extension: &str, line: &str) -> Vec<(String, Kind)> {
        let spans = definition.highlight(extension, &[line]).remove(0);
        spans.into_iter().filter(|(_, kind)| *kind != Kind::Plain).collect()
    }

    #[test]
    fn built_in_rules_color_keywords_strings_and_comments() {
        let rust = Definition::parse("extensions = [\"rs\"]\nnames = [\"rust\"]").unwrap();
        assert_eq!(rust.extension_for("Rust"), Some("rs"));
        assert_eq!(rust.extension_for("py"), None);
        let found = kinds(&rust, "rs", "let x = \"中文\"; // 註解");
        for expected in [("let", Kind::Keyword), ("\"中文\"", Kind::Text), ("// 註解", Kind::Comment)] {
            assert!(found.contains(&(expected.0.to_owned(), expected.1)), "{expected:?} {found:?}");
        }
        // 跨行的註解
        let rows = rust.highlight("rs", &["/* a", "b */ let"]);
        assert_eq!(rows[1].first(), Some(&("b */".to_owned(), Kind::Comment)));
    }

    #[test]
    fn declared_rules_and_their_limits() {
        let own = Definition::parse(
            "extensions = [\"x\"]\n[[keywords]]\nkind = \"keyword\"\npattern = \"go\"\n[[blocks]]\nkind = \"comment\"\nstart = \"<<\"\nend = \">>\"",
        )
        .unwrap();
        assert_eq!(
            kinds(&own, "x", "go <<a>>"),
            [("go".to_owned(), Kind::Keyword), ("<<a>>".to_owned(), Kind::Comment)]
        );
        for (pattern, reason) in [("(", "Invalid rule"), ("a*", "empty"), ("a{1000}{1000}", "Invalid rule")] {
            let text = format!("extensions = [\"x\"]\n[[keywords]]\nkind = \"keyword\"\npattern = \"{pattern}\"");
            let problem = Definition::parse(&text).unwrap_err();
            assert!(problem.contains(reason), "{pattern} {problem}");
        }
        assert!(Definition::parse("names = [\"x\"]").unwrap_err().contains("extensions"));
    }

    /// 別人寫的規則：過得了 `parse` 的，上色時都不能讓程式中止
    #[test]
    fn odd_but_accepted_rules_never_crash() {
        let odd = [r"\b", r"\b\w*?", r"x*\b", r"\\", r"\p{Han}", r"(?m)$a?.", r"(?i)\b(?:a|中)", r".", r"\s+", r"é|́"];
        let lines = ["", "a", "中文 é a\\", "\\\\", "xx  ", "/* a */ \"b\\\"", "  ", "é́"];
        let quoted = |text: &str| format!("'''{text}'''");
        let mut accepted = 0;
        for start in odd {
            for end in odd {
                for escapable in [false, true] {
                    let (first, last) = (quoted(start), quoted(end));
                    let text = format!(
                        "extensions = [\"x\"]\n[[keywords]]\nkind = \"keyword\"\npattern = {last}\n\
                         [[blocks]]\nkind = \"string\"\nstart = {first}\nend = {last}\nescapable = {escapable}"
                    );
                    let Ok(definition) = Definition::parse(&text) else { continue };
                    accepted += 1;
                    let rows = definition.highlight("x", &lines);
                    for (row, line) in rows.iter().zip(lines) {
                        let joined: String = row.iter().map(|(part, _)| part.as_str()).collect();
                        assert_eq!(joined, line, "{start} {end}");
                    }
                }
            }
        }
        assert!(accepted > 50, "{accepted}");
    }
}
