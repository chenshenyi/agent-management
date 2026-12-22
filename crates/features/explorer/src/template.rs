//! regex 模式的取代文字，寫法照 VS Code：`$1`～`$99` 是括號抓到的原文，`$0` 與 `$&` 是整段符合的原文，
//! `$$` 是 `$`，`\n`、`\t`、`\\` 是換行、Tab、反斜線；`\u`、`\l` 把下一個 `$n` 的首字改成大寫、小寫，`\U`、`\L` 是整段。
//! 另外 `${1}`、`${名稱}` 也可以，後面緊接數字時用。沒有那個括號就照字面留著，不會悄悄變成空的。

use regex::Captures;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Case {
    UpperOne,
    LowerOne,
    UpperAll,
    LowerAll,
}

impl Case {
    const fn of(letter: char) -> Option<Self> {
        match letter {
            'u' => Some(Self::UpperOne),
            'l' => Some(Self::LowerOne),
            'U' => Some(Self::UpperAll),
            'L' => Some(Self::LowerAll),
            _ => None,
        }
    }
}

/// 一個 `$` 後面的寫法
struct Reference<'text> {
    text: &'text str,
    /// 用掉幾個位元組，不含 `$`
    length: usize,
}

/// 依序套用：一個字的各管一個字，整段的管剩下全部
fn cased(text: &str, cases: &[Case]) -> String {
    let mut output = String::with_capacity(text.len());
    let mut letters = text.chars();
    for case in cases {
        match case {
            Case::UpperOne => output.extend(letters.next().into_iter().flat_map(char::to_uppercase)),
            Case::LowerOne => output.extend(letters.next().into_iter().flat_map(char::to_lowercase)),
            Case::UpperAll => output.push_str(&letters.by_ref().collect::<String>().to_uppercase()),
            Case::LowerAll => output.push_str(&letters.by_ref().collect::<String>().to_lowercase()),
        }
    }
    output.extend(letters);
    output
}

/// 第幾個括號；有這個括號但這次沒抓到東西是空字串
fn group<'text>(captures: &Captures<'text>, digits: &str) -> Option<&'text str> {
    let index: usize = digits.parse().ok()?;
    (index < captures.len()).then(|| captures.get(index).map_or("", |found| found.as_str()))
}

fn named<'text>(captures: &Captures<'text>, expression: &regex::Regex, name: &str) -> Option<&'text str> {
    let exists = expression.capture_names().flatten().any(|one| one == name);
    exists.then(|| captures.name(name).map_or("", |found| found.as_str()))
}

fn reference<'text>(captures: &Captures<'text>, expression: &regex::Regex, rest: &str) -> Option<Reference<'text>> {
    if rest.starts_with('&') {
        return group(captures, "0").map(|text| Reference { text, length: 1 });
    }
    if let Some((name, _)) = rest.strip_prefix('{').and_then(|inside| inside.split_once('}')) {
        let text = if name.bytes().all(|byte| byte.is_ascii_digit()) {
            group(captures, name)
        } else {
            named(captures, expression, name)
        };
        return text.map(|text| Reference { text, length: name.len().saturating_add(2) });
    }
    // 兩位數優先；沒有那麼多括號時是一位數加一個普通的數字（`$0` 後面的數字一律是普通的）
    let digits = rest.bytes().take(2).take_while(u8::is_ascii_digit).count();
    let digits = if rest.starts_with('0') { 1 } else { digits };
    (1..=digits).rev().find_map(|length| {
        let text = group(captures, rest.get(..length)?)?;
        Some(Reference { text, length })
    })
}

/// 一處符合要換成的文字
#[must_use]
pub fn expand(expression: &regex::Regex, captures: &Captures<'_>, template: &str) -> String {
    let mut output = String::with_capacity(template.len());
    let mut cases = Vec::new();
    let mut rest = template;
    while let Some(at) = rest.find(['$', '\\']) {
        let (plain, special) = rest.split_at(at);
        output.push_str(plain);
        let mut letters = special.chars();
        let mark = letters.next().unwrap_or_default();
        let after = letters.as_str();
        let next = letters.next();
        // 沒有特別意思的 `$` 與 `\` 照字面
        let mut used = 0;
        if mark == '$' {
            if next == Some('$') {
                output.push('$');
                used = 1;
            } else if let Some(found) = reference(captures, expression, after) {
                output.push_str(&cased(found.text, &cases));
                cases.clear();
                used = found.length;
            } else {
                output.push('$');
            }
        } else if let Some(case) = next.and_then(Case::of) {
            cases.push(case);
            used = 1;
        } else {
            let escaped = match next {
                Some('n') => Some('\n'),
                Some('t') => Some('\t'),
                Some('\\') => Some('\\'),
                _ => None,
            };
            output.push(escaped.unwrap_or('\\'));
            used = usize::from(escaped.is_some());
        }
        rest = after.get(used..).unwrap_or_default();
    }
    output.push_str(rest);
    output
}

/// 文字裡有沒有 `$0`、`$1` 這類寫法（沒開 regex 時它們只是普通的字，畫面要提醒）
#[must_use]
pub fn has_reference(text: &str) -> bool {
    text.split('$').skip(1).any(|rest| rest.starts_with(|next: char| next.is_ascii_digit() || next == '&'))
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use super::{expand, has_reference};

    #[test]
    fn templates_follow_vs_code() {
        let expression = Regex::new(r"(?<first>\w+) (\w+)( x)?").unwrap();
        let captures = expression.captures("hello wORLD").unwrap();
        let cases = [
            ("$2 $1", "wORLD hello"),
            ("[$0] [$&]", "[hello wORLD] [hello wORLD]"),
            // 後面緊接文字或數字
            ("$1abc $1_x", "helloabc hello_x"),
            ("$12", "hello2"),
            ("${1}2", "hello2"),
            ("$01", "hello wORLD1"),
            ("${first}!", "hello!"),
            // 有這個括號但沒抓到東西是空的；沒有這個括號照字面
            ("<$3>", "<>"),
            ("$9 ${9} ${name} $x $", "$9 ${9} ${name} $x $"),
            ("$$1 $$$1", "$1 $hello"),
            (r"$1\n\t\\n\d", "hello\n\t\\n\\d"),
            (r"\u$1 \U$1 \l$2 \L$2", "Hello HELLO wORLD world"),
            (r"\u\u\L$2 $1", "WOrld hello"),
            ("中文$1，", "中文hello，"),
            ("", ""),
        ];
        for (template, expected) in cases {
            assert_eq!(expand(&expression, &captures, template), expected, "{template}");
        }
    }

    #[test]
    fn two_digits_reach_the_tenth_group() {
        let expression = Regex::new(&"(.)".repeat(11)).unwrap();
        let captures = expression.captures("abcdefghijk").unwrap();
        assert_eq!(expand(&expression, &captures, "$10$11$1$12"), "jkaa2");
    }

    #[test]
    fn references_are_recognised() {
        for (text, expected) in [("$1", true), ("a$&", true), ("$", false), ("$x 1", false), ("cost: 5$", false)] {
            assert_eq!(has_reference(text), expected, "{text}");
        }
    }
}
