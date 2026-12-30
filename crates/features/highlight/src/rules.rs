//! 定義檔自帶的規則：照寫的順序登記到引擎，編好的引擎留著重複使用。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use am_core::trf;
use serde::Deserialize;
use synoptic::Highlighter;

use super::{Definition, check};

/// `[[rules]]` 的一條：`pattern`（單一符合），或 `start` 加 `end`（有頭有尾、可以跨行）
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub kind: String,
    pub pattern: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    /// `\` 可以跳脫結尾
    #[serde(default)]
    pub escapable: bool,
    /// 有頭有尾的裡面，夾著程式碼的那一段從哪裡到哪裡（字串插值）
    pub interp_start: Option<String>,
    pub interp_end: Option<String>,
    /// 只用在這些副檔名；不寫是全部
    #[serde(default)]
    pub extensions: Vec<String>,
}

enum Shape<'a> {
    Single(&'a str),
    Bounded { start: &'a str, end: &'a str, interpolation: Option<(&'a str, &'a str)> },
}

impl Rule {
    fn shape(&self) -> Result<Shape<'_>, &'static str> {
        let interpolation = match (self.interp_start.as_deref(), self.interp_end.as_deref()) {
            (None, None) => None,
            // 兩個一樣時引擎會中止
            (Some(start), Some(end)) if start != end => Some((start, end)),
            _ => return Err("interp_start and interp_end go together and must differ"),
        };
        match (self.pattern.as_deref(), self.start.as_deref(), self.end.as_deref()) {
            (Some(pattern), None, None) if interpolation.is_none() && !self.escapable => Ok(Shape::Single(pattern)),
            (None, Some(start), Some(end)) => Ok(Shape::Bounded { start, end, interpolation }),
            _ => Err("a rule has either pattern, or start and end"),
        }
    }

    fn applies(&self, extension: &str) -> bool {
        self.extensions.is_empty() || self.extensions.iter().any(|one| one == extension)
    }
}

/// 照副檔名記住編好的引擎：編譯規則比上色本身慢得多
pub type Compiled = Arc<Mutex<BTreeMap<String, Option<Highlighter>>>>;

pub fn check_shapes(definition: &Definition) -> Result<(), String> {
    let invalid = |error: &str| trf!("Invalid rule: {error}", error);
    if !(definition.rules.is_empty() || definition.keywords.is_empty() && definition.blocks.is_empty()) {
        return Err(invalid("use either [[rules]], or [[keywords]] and [[blocks]]"));
    }
    for rule in &definition.rules {
        if rule.extensions.iter().any(|one| !definition.extensions.contains(one)) {
            return Err(invalid("a rule names an extension the language does not list"));
        }
        rule.shape().map_err(invalid)?;
    }
    Ok(())
}

/// 引擎遇到不合法的規則會中止，所以建引擎之前一定要過這一關
pub fn check_patterns(definition: &Definition) -> Result<(), String> {
    let words = definition.keywords.iter().map(|one| one.pattern.as_str());
    let ends = definition.blocks.iter().flat_map(|one| [one.start.as_str(), one.end.as_str()]);
    let rules = definition
        .rules
        .iter()
        .flat_map(|one| [&one.pattern, &one.start, &one.end, &one.interp_start, &one.interp_end].into_iter().flatten());
    words.chain(ends).chain(rules.map(String::as_str)).try_for_each(check)
}

pub const fn has_rules(definition: &Definition) -> bool {
    !(definition.rules.is_empty() && definition.keywords.is_empty() && definition.blocks.is_empty())
}

/// 自帶規則的引擎，還沒跑過任何內容；有規則不能用是 `None`
pub fn own_engine(definition: &Definition, extension: &str) -> Option<Highlighter> {
    let mut compiled = definition.compiled.lock().unwrap_or_else(PoisonError::into_inner);
    let build = || check_patterns(definition).ok().map(|()| build(definition, extension));
    compiled.entry(extension.to_owned()).or_insert_with(build).clone()
}

fn build(definition: &Definition, extension: &str) -> Highlighter {
    let mut engine = Highlighter::new(4);
    for one in &definition.blocks {
        engine.bounded(&one.kind, &one.start, &one.end, one.escapable);
    }
    for one in &definition.keywords {
        engine.keyword(&one.kind, &one.pattern);
    }
    for rule in definition.rules.iter().filter(|rule| rule.applies(extension)) {
        match rule.shape() {
            Ok(Shape::Single(pattern)) => engine.keyword(&rule.kind, pattern),
            Ok(Shape::Bounded { start, end, interpolation: None }) => {
                engine.bounded(rule.kind.as_str(), start, end, rule.escapable);
            }
            Ok(Shape::Bounded { start, end, interpolation: Some((from, to)) }) => {
                engine.bounded_interp(rule.kind.as_str(), start, end, from, to, rule.escapable);
            }
            // `parse` 已經擋掉
            Err(_) => {}
        }
    }
    engine
}

#[cfg(test)]
mod tests {
    use crate::{Definition, Kind};

    fn found(definition: &Definition, extension: &str, line: &str) -> Vec<(String, Kind)> {
        let spans = definition.highlight(extension, &[line]).remove(0);
        spans.into_iter().filter(|(_, kind)| *kind != Kind::Plain).collect()
    }

    fn pair(text: &str, kind: Kind) -> (String, Kind) {
        (text.to_owned(), kind)
    }

    #[test]
    fn rules_keep_their_order_interpolate_and_can_be_limited_to_some_extensions() {
        let definition = Definition::parse(
            r#"
extensions = ["x", "y"]
[[rules]]
kind = "number"
pattern = '[0-9]+'
[[rules]]
kind = "string"
start = '"'
end = '"'
interp_start = '\{'
interp_end = '\}'
[[rules]]
kind = "comment"
pattern = '#.*'
extensions = ["y"]
"#,
        )
        .unwrap();
        for _ in 0..2 {
            assert_eq!(
                found(&definition, "x", "\"a{1}b\" # c"),
                [pair("\"a{", Kind::Text), pair("1", Kind::Number), pair("}b\"", Kind::Text)]
            );
            assert_eq!(found(&definition, "y", "# c"), [pair("# c", Kind::Comment)]);
        }
    }

    #[test]
    fn loading_checks_patterns_only_when_they_are_used() {
        let text = "extensions = ['x']\n[[rules]]\nkind = 'keyword'\npattern = 'a*'";
        assert!(Definition::parse(text).is_err());
        let definition = Definition::load(text).unwrap();
        assert_eq!(found(&definition, "x", "aaa"), []);
    }

    #[test]
    fn broken_rules_are_refused() {
        let wrong = [
            ("", "either pattern"),
            ("start = 'a'", "either pattern"),
            ("pattern = 'a'\nstart = 'b'\nend = 'c'", "either pattern"),
            ("pattern = 'a'\nescapable = true", "either pattern"),
            ("start = 'a'\nend = 'b'\ninterp_start = 'c'", "go together"),
            ("start = 'a'\nend = 'b'\ninterp_start = 'c'\ninterp_end = 'c'", "go together"),
            ("pattern = 'a'\nextensions = ['z']", "does not list"),
            ("pattern = 'a*'", "empty"),
            ("start = 'a'\nend = '('", "Invalid rule"),
            ("pattern = 'a'\n[[keywords]]\nkind = 'keyword'\npattern = 'b'", "either [[rules]]"),
        ];
        for (body, reason) in wrong {
            let text = format!("extensions = ['x']\n[[rules]]\nkind = 'keyword'\n{body}");
            let problem = Definition::parse(&text).unwrap_err();
            assert!(problem.contains(reason), "{body} {problem}");
        }
    }
}
