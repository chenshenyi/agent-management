//! 設定的層級：全域的 `config.toml`，再依資料夾層級（上層先）逐項蓋上各資料夾的設定檔。

use std::collections::BTreeMap;
use std::path::PathBuf;

use toml::de::Error as TomlError;
use toml::{Table, Value};

use crate::system::config::Config;

/// 資料夾裡的設定檔名
pub const FOLDER_FILE: &str = ".agent-management.toml";
/// 只能放在全域設定的區段：資料夾的設定檔寫了也不看
const GLOBAL_ONLY: [&str; 2] = ["plugins", "appearance"];

/// 一個資料夾的設定
#[derive(Debug, Clone)]
pub struct Layer {
    pub directory: PathBuf,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Resolved {
    pub config: Config,
    /// 鍵（`claude.model`）→ 最後設定它的資料夾；只有全域或沒人設的不在裡面
    pub origins: BTreeMap<String, PathBuf>,
    /// 全域設定檔寫了哪些鍵
    pub global: Vec<String>,
    /// 沒套用的層與原因
    pub problems: Vec<String>,
}

fn merge(base: &mut Table, over: Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(below)), Value::Table(above)) => merge(below, above),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// 攤平成 `區段.鍵`
fn keys(table: &Table, prefix: &str, found: &mut Vec<String>) {
    for (name, value) in table {
        let key = if prefix.is_empty() { name.clone() } else { format!("{prefix}.{name}") };
        match value {
            Value::Table(inner) => keys(inner, &key, found),
            Value::String(_)
            | Value::Integer(_)
            | Value::Float(_)
            | Value::Boolean(_)
            | Value::Datetime(_)
            | Value::Array(_) => found.push(key),
        }
    }
}

fn read(table: &Table) -> Result<Config, String> {
    Value::Table(table.clone()).try_into().map_err(|error: TomlError| error.message().to_owned())
}

/// 依序疊上去。某一層讀不懂（或蓋上去後讀不懂）就跳過那一層並記下原因；全域的讀不懂是錯誤
pub fn resolve(global: &str, layers: &[Layer]) -> Result<Resolved, String> {
    let mut merged: Table = global.parse().map_err(|error: TomlError| error.message().to_owned())?;
    let mut resolved = Resolved { config: read(&merged)?, ..Resolved::default() };
    keys(&merged, "", &mut resolved.global);
    for layer in layers {
        let skip = |reason: String| format!("{} 的設定沒套用：{reason}", layer.directory.display());
        let mut table: Table = match layer.text.parse() {
            Ok(table) => table,
            Err(error) => {
                resolved.problems.push(skip(TomlError::message(&error).to_owned()));
                continue;
            }
        };
        for section in GLOBAL_ONLY {
            table.remove(section);
        }
        let mut found = Vec::new();
        keys(&table, "", &mut found);
        let mut candidate = merged.clone();
        merge(&mut candidate, table);
        match read(&candidate) {
            Ok(config) => {
                merged = candidate;
                resolved.config = config;
                resolved.origins.extend(found.into_iter().map(|key| (key, layer.directory.clone())));
            }
            Err(reason) => resolved.problems.push(skip(reason)),
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Layer, resolve};

    fn layer(directory: &str, text: &str) -> Layer {
        Layer { directory: PathBuf::from(directory), text: text.to_owned() }
    }

    #[test]
    fn inner_folders_override_key_by_key() {
        let global = "[claude]\nmodel = \"opus\"\neffort = \"low\"\n[open.files]\nmd = \"A\"\n";
        let layers = [
            layer("/a", "[claude]\nmodel = \"sonnet\"\nextra_args = [\"x\"]\n[plugins]\ndisabled = [\"git\"]\n"),
            layer("/a/b", "[claude]\nmodel = \"haiku\"\n[open.files]\nrs = \"B\"\n"),
            layer("/a/b/c", "[claude]\nnope = 1\n"),
            layer("/a/b/c/d", "not toml"),
        ];
        let found = resolve(global, &layers).unwrap();
        let claude = &found.config.claude;
        assert_eq!((claude.model.as_deref(), claude.effort.as_str()), (Some("haiku"), "low"));
        assert_eq!(claude.extra_args, ["x"]);
        assert_eq!(found.config.open.files.len(), 2, "open.files 逐副檔名合併");
        assert!(found.config.plugins.disabled.is_empty(), "plugins 只看全域");
        assert_eq!(found.origins.get("claude.model"), Some(&PathBuf::from("/a/b")));
        assert_eq!(found.origins.get("claude.effort"), None);
        assert!(found.global.contains(&"claude.effort".to_owned()));
        assert_eq!(found.problems.len(), 2, "{:?}", found.problems);
    }
}
