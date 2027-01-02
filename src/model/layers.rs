//! 設定的層級：全域的 `config.toml`，再依資料夾層級（上層先）逐項蓋上各資料夾的設定檔。

use std::collections::BTreeMap;
use std::path::PathBuf;

use toml::de::Error as TomlError;
use toml::{Table, Value};

use crate::model::settings::values;
use crate::system::config::Config;
use am_core::trf;

/// 資料夾裡的設定檔名
pub const FOLDER_FILE: &str = ".agent-management.toml";
/// 只能放在全域設定的區段：資料夾的設定檔寫了也不看
const GLOBAL_ONLY: [&str; 3] = ["plugins", "appearance", "shortcuts"];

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
    /// 各層設定檔裡不認得而略過的鍵
    pub unknown: Vec<Unknown>,
}

/// 設定檔裡不認得的鍵；`directory` 是 `None` 代表全域的
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown {
    pub directory: Option<PathBuf>,
    pub key: String,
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

/// 讀成設定，與不認得而略過的鍵
fn read(table: &Table) -> Result<(Config, Vec<String>), String> {
    let mut unknown = Vec::new();
    let config = serde_ignored::deserialize(Value::Table(table.clone()), |key| unknown.push(key.to_string()))
        // 帶上是哪個鍵（「in `claude.model`」），併成一行
        .map_err(|error: TomlError| error.to_string().trim().replace('\n', " "))?;
    Ok((config, unknown))
}

/// 依序疊上去。某一層讀不懂（或蓋上去後讀不懂）就跳過那一層並記下原因；全域的讀不懂是錯誤
pub fn resolve(global: &str, layers: &[Layer]) -> Result<Resolved, String> {
    let mut merged: Table = global.parse().map_err(|error: TomlError| error.message().to_owned())?;
    let listed = |keys: Vec<String>, directory: Option<&PathBuf>| {
        keys.into_iter().map(|key| Unknown { directory: directory.cloned(), key }).collect::<Vec<_>>()
    };
    let (base, ignored) = read(&merged)?;
    let mut resolved = Resolved { config: base, unknown: listed(ignored, None), ..Resolved::default() };
    keys(&merged, "", &mut resolved.global);
    for layer in layers {
        let skip = |reason: String| {
            trf!("The settings in {directory} are not applied: {reason}", directory = layer.directory.display(), reason)
        };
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
        merge(&mut candidate, table.clone());
        // 不認得的鍵要看這一層自己的，疊起來的分不出是誰寫的
        match read(&table).and_then(|(_, unknown)| Ok((read(&candidate)?.0, unknown))) {
            Ok((config, unknown)) => {
                merged = candidate;
                resolved.unknown.extend(listed(unknown, Some(&layer.directory)));
                resolved.config = config;
                resolved.origins.extend(found.into_iter().map(|key| (key, layer.directory.clone())));
            }
            Err(reason) => resolved.problems.push(skip(reason)),
        }
    }
    Ok(resolved)
}

/// 逐層表的一格：這一層疊上去之後這一項的值，與是不是這一層自己設的
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub values: Vec<String>,
    pub own: bool,
}

/// 逐層表：欄是全域（`None`）與每一層資料夾（由外到內），列是設定鍵，格子是逐層疊上去的結果
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
    pub columns: Vec<Option<PathBuf>>,
    pub rows: Vec<(String, Vec<Cell>)>,
}

/// 每疊一層就解析一次，看 `keys` 這幾項在那一層的值；某一層疊不上去時那一欄沿用上一層（原因由 [`resolve`] 回報）
pub fn table(global: &str, layers: &[Layer], keys: &[&str]) -> Result<Grid, String> {
    let mut table =
        Grid { columns: vec![None], rows: keys.iter().map(|key| ((*key).to_owned(), Vec::new())).collect() };
    for count in 0..=layers.len() {
        let upto = layers.get(..count).unwrap_or_default();
        let found = resolve(global, upto)?;
        let directory = count.checked_sub(1).and_then(|index| layers.get(index)).map(|layer| layer.directory.clone());
        if directory.is_some() {
            table.columns.push(directory.clone());
        }
        for (key, cells) in &mut table.rows {
            let own = directory
                .as_ref()
                .map_or_else(|| found.global.contains(key), |one| found.origins.get(key.as_str()) == Some(one));
            cells.push(Cell { values: values(&found.config, key), own });
        }
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Layer, Unknown, resolve, table};

    fn layer(directory: &str, text: &str) -> Layer {
        Layer { directory: PathBuf::from(directory), text: text.to_owned() }
    }

    #[test]
    fn the_table_shows_every_layer_resolved_so_far() {
        let global = "[claude]\nmodel = \"opus\"\n";
        let layers = [layer("/a", ""), layer("/a/b", "[claude]\nmodel = \"haiku\"\n"), layer("/a/b/c", "")];
        let found = table(global, &layers, &["claude.model", "claude.effort"]).unwrap();
        assert_eq!(found.columns.len(), 4);
        let (key, cells) = &found.rows[0];
        assert_eq!(key, "claude.model");
        let shown: Vec<(String, bool)> = cells.iter().map(|cell| (cell.values.join(","), cell.own)).collect();
        assert_eq!(
            shown,
            [("opus".into(), true), ("opus".into(), false), ("haiku".into(), true), ("haiku".into(), false)]
        );
        assert!(found.rows[1].1.iter().all(|cell| !cell.own), "effort is never set by a layer");
    }

    #[test]
    fn inner_folders_override_key_by_key() {
        let global = "[claude]\nmodel = \"opus\"\neffort = \"low\"\n[open.files]\nmd = \"A\"\n";
        let layers = [
            layer("/a", "[claude]\nmodel = \"sonnet\"\nextra_args = [\"x\"]\n[plugins]\ndisabled = [\"git\"]\n"),
            layer("/a/b", "[claude]\nmodel = \"haiku\"\n[open.files]\nrs = \"B\"\n"),
            layer("/a/b/c", "[claude]\nmodel = 1\n"),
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
        assert!(found.problems[0].contains("claude.model"), "{:?}", found.problems);
    }

    #[test]
    fn unknown_keys_are_skipped_and_listed_with_their_file() {
        let global = "[claude]\nmodel = \"opus\"\nnope = 1\n[future]\nx = 1\n[open.files]\nmd = \"A\"\n";
        let found = resolve(global, &[layer("/a", "[claude]\neffort = \"low\"\nother = 1\n")]).unwrap();
        let claude = &found.config.claude;
        assert_eq!((claude.model.as_deref(), claude.effort.as_str()), (Some("opus"), "low"));
        let listed = |one: &Unknown| (one.directory.clone(), one.key.clone());
        assert_eq!(
            found.unknown.iter().map(listed).collect::<Vec<_>>(),
            [
                (None, "claude.nope".to_owned()),
                (None, "future".to_owned()),
                (Some(PathBuf::from("/a")), "claude.other".to_owned())
            ]
        );
        assert!(found.problems.is_empty(), "{:?}", found.problems);
        assert!(resolve("[claude]\nmodel = 5\n", &[]).unwrap_err().contains("claude.model"));
    }
}
