//! 語系檔的格式：整個 App 的（語系 plugin 帶的），與各 plugin 自己的翻譯。都是別人寫的資料，先檢查再用。

use std::collections::BTreeMap;

use am_core::locale::{Catalog, tr};
use am_core::trf;
use serde::Deserialize;

/// 整個 App 的語系檔上限
pub const APP_BYTES: u64 = 1024 * 1024;
/// 名稱最多幾個字
const NAME_CHARS: usize = 40;

/// 語系 plugin 的檔案：`code`、`name` 與英文原文 → 翻譯
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppLocale {
    /// 例：`zh-Hant`；各 plugin 的翻譯照它找
    pub code: String,
    /// 用那個語言寫的名稱
    pub name: String,
    pub messages: BTreeMap<String, String>,
}

/// 一個 plugin 的一種翻譯；沒寫的照 `plugin.json` 的原文
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginLocale {
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    /// 會執行的 plugin 用：請求裡帶給它
    pub messages: BTreeMap<String, String>,
}

/// 語系代號會拿來當檔名與設定的鍵：英數字與 `-`
#[must_use]
pub fn valid_code(code: &str) -> bool {
    (2..=20).contains(&code.len())
        && !code.starts_with('-')
        && code.chars().all(|one| one.is_ascii_alphanumeric() || one == '-')
}

impl AppLocale {
    /// # Errors
    ///
    /// 不是這個格式，或代號、名稱不合規定。
    pub fn parse(text: &str) -> Result<Self, String> {
        let found: Self =
            toml::from_str(text).map_err(|error| trf!("Could not understand the language file: {error}", error))?;
        let named = (1..=NAME_CHARS).contains(&found.name.trim().chars().count());
        // `en` 是原文，不能有另一份
        if !named || !valid_code(&found.code) || found.code == "en" {
            return Err(tr("A language file needs a code (such as zh-Hant) and a name").to_owned());
        }
        Ok(found)
    }

    #[must_use]
    pub fn catalog(self) -> Catalog {
        Catalog::new(&self.code, self.messages)
    }
}

impl PluginLocale {
    /// # Errors
    ///
    /// 不是這個格式。
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|error| trf!("Could not understand the language file: {error}", error))
    }
}

#[cfg(test)]
mod tests {
    use super::{AppLocale, PluginLocale, valid_code};

    #[test]
    fn a_language_file_needs_a_usable_code_and_name() {
        let file =
            |code: &str, name: &str| format!("code = \"{code}\"\nname = \"{name}\"\n[messages]\nDone = \"完成\"\n");
        let found = AppLocale::parse(&file("zh-Hant", "繁體中文")).unwrap().catalog();
        assert_eq!((found.code(), found.get("", "Done")), ("zh-Hant", Some("完成")));
        for (code, name) in [("en", "English"), ("../x", "x"), ("zh-Hant", " "), ("z", "x")] {
            assert!(AppLocale::parse(&file(code, name)).is_err(), "{code} {name}");
        }
        assert!(valid_code("pt-BR") && !valid_code("a/b") && !valid_code("-x"));
    }

    #[test]
    fn a_plugin_translation_may_leave_things_out() {
        let found = PluginLocale::parse("title = \"櫻花\"").unwrap();
        assert!(found.title == "櫻花" && found.tags.is_empty() && found.messages.is_empty());
        assert!(PluginLocale::parse("titel = \"x\"").is_err());
    }
}
