//! 在 `.claude.json` 裡記下信任：只換掉那一個欄位的位元組，其他（不認得的欄位、數字寫法、順序、空白）原封不動。

use std::collections::BTreeMap;

use serde_json::value::RawValue;

use super::FIELD;

/// `text` 是整份 `.claude.json`，`folder` 是要信任的路徑；格式不是預期的樣子時是 `None`
#[must_use]
pub fn accept(text: &str, folder: &str) -> Option<String> {
    put(text, "projects", &[folder, FIELD])
}

/// 把 `object` 底下 `key` →（`rest` 一層層往下）的值換成 `true`；中間沒有的就加在最後面
fn put(object: &str, key: &str, rest: &[&str]) -> Option<String> {
    let members: BTreeMap<String, &RawValue> = serde_json::from_str(object).ok()?;
    if let Some(found) = members.get(key) {
        let old = found.get();
        let new = match rest.split_first() {
            None => "true".to_owned(),
            Some((next, deeper)) => put(old, next, deeper)?,
        };
        // `old` 是 `object` 裡的一段，位址相減就是它的位置
        let start = old.as_ptr().addr().checked_sub(object.as_ptr().addr())?;
        let end = start.checked_add(old.len())?;
        return Some(format!("{}{new}{}", object.get(..start)?, object.get(end..)?));
    }
    let mut value = "true".to_owned();
    for one in rest.iter().rev() {
        value = format!("{{{}: {value}}}", serde_json::to_string(one).ok()?);
    }
    let member = format!("{}: {value}", serde_json::to_string(key).ok()?);
    let (before, close) = object.split_at_checked(object.rfind('}')?)?;
    let content = before.trim_end();
    if members.is_empty() {
        return Some(format!("{content}{member}{close}"));
    }
    // 照第一個欄位的縮排
    let (_, first) = object.split_once('{')?;
    let indent = first.get(..first.len().checked_sub(first.trim_start().len())?)?;
    Some(format!("{content},{indent}{member}{}{close}", before.get(content.len()..)?))
}

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::prelude::*;
    use serde_json::{Value, json};

    use super::accept;

    #[test]
    fn only_the_one_field_changes() {
        let cases = [
            // 換掉現有的值；同名的欄位出現在別處也不會改錯
            (
                r#"{"z": 1.50, "big": 12345678901234567890, "note": "\"projects\": {\"/a\"", "projects": {"/a": {"x": {"hasTrustDialogAccepted": false}, "hasTrustDialogAccepted" : false , "b": 1e2}}, "a": null}"#,
                r#"{"z": 1.50, "big": 12345678901234567890, "note": "\"projects\": {\"/a\"", "projects": {"/a": {"x": {"hasTrustDialogAccepted": false}, "hasTrustDialogAccepted" : true , "b": 1e2}}, "a": null}"#,
            ),
            // 有這個專案、沒有這個欄位
            (
                "{\n  \"projects\": {\n    \"/a\": {\n      \"y\": 1\n    }\n  }\n}\n",
                "{\n  \"projects\": {\n    \"/a\": {\n      \"y\": 1,\n      \"hasTrustDialogAccepted\": true\n    }\n  }\n}\n",
            ),
            // 沒有這個專案
            (
                "{\n  \"projects\": {\n    \"/b\": {}\n  },\n  \"k\": 1\n}",
                "{\n  \"projects\": {\n    \"/b\": {},\n    \"/a\": {\"hasTrustDialogAccepted\": true}\n  },\n  \"k\": 1\n}",
            ),
            (r#"{"projects":{}}"#, r#"{"projects":{"/a": {"hasTrustDialogAccepted": true}}}"#),
            (r#"{"projects":{"\u002fa":{}}}"#, r#"{"projects":{"\u002fa":{"hasTrustDialogAccepted": true}}}"#),
        ];
        for (before, after) in cases {
            assert_eq!(accept(before, "/a").as_deref(), Some(after), "{before}");
        }
    }

    #[test]
    fn an_unexpected_shape_is_left_alone() {
        for text in ["", "[]", "{", "{\"projects\": []}", "{\"projects\": {\"/a\": null}}", "{\"projects\": {}} x"] {
            assert_eq!(accept(text, "/a"), None, "{text}");
        }
    }

    proptest! {
        #[test]
        fn everything_else_stays_the_same(
            names in vec("(?s).{0,12}", 0..5), folder in "(?s).{0,12}", pretty: bool,
        ) {
            let projects: serde_json::Map<String, Value> =
                names.iter().map(|name| (name.clone(), json!({ "}": name, "list": ["{", 1.5] }))).collect();
            let state = json!({ "a}": names, "projects": projects, "z": { "projects": {} } });
            let text = if pretty { serde_json::to_string_pretty(&state) } else { serde_json::to_string(&state) }.unwrap();
            let changed: Value = serde_json::from_str(&accept(&text, &folder).unwrap()).unwrap();
            let mut expected = state;
            expected["projects"][&folder]["hasTrustDialogAccepted"] = Value::Bool(true);
            prop_assert_eq!(changed, expected);
        }
    }
}
