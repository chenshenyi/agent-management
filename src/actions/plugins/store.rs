//! 外部 plugin 的位置與讀寫：市集清單與裝好的 plugin 在 data，市集 repo 的複本與建置暫存在 cache。

use super::locales::localized;
use crate::actions::Context;
pub(super) use am_core::file::write;
use am_core::file::{read, read_inside, update};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::problem::Problem;
use am_core::trf;
use am_market::external::Level;
use am_market::external::Manifest;
use am_market::external::valid_name;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;

/// 加入的市集
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Known {
    pub name: String,
    pub url: String,
    /// 跟著哪個市集來的（它的清單的 `related`）；空的是使用者自己加的
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
}

/// 裝好的 plugin
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Installed {
    pub manifest: Manifest,
    pub marketplace: String,
    pub url: String,
    pub commit: String,
    /// 使用者同意的權限；沙箱只照這個給，不看 manifest
    #[serde(default)]
    pub granted: Vec<String>,
    /// 安裝時它取代的內建功能原本在用，解除安裝要加回（使用者本來就移除的不動）
    #[serde(default)]
    pub restore: bool,
    /// 現在用哪個語言（空的是英文原文）與它的翻譯；讀出來時才填，不存檔
    #[serde(skip)]
    pub locale: String,
    #[serde(skip)]
    pub messages: BTreeMap<String, String>,
}

pub(super) fn root(context: &Context) -> PathBuf {
    context.local.data().join("plugins")
}

pub(super) fn clones(context: &Context) -> PathBuf {
    context.local.cache().join("marketplaces")
}

/// 安裝、解除安裝後碰一下；開著的視窗看它的修改時間決定要不要重讀清單
pub fn changed_marker(context: &Context) -> PathBuf {
    root(context).join("changed")
}

pub(super) fn mark_changed(context: &Context) -> Outcome {
    let file = changed_marker(context);
    fs::write(&file, "").map_err(|error| Problem::io(tr("write"), &file, &error))
}

fn known_file(context: &Context) -> PathBuf {
    root(context).join("marketplaces.json")
}

/// 改市集清單：讀、改、寫整段持有鎖
pub(super) fn change_marketplaces(context: &Context, change: impl FnOnce(&mut Vec<Known>) -> Outcome) -> Outcome {
    update(&known_file(context), &context.local.state().join("marketplaces.lock"), change)
}

pub(super) fn home(context: &Context, name: &str) -> PathBuf {
    root(context).join("installed").join(name)
}

pub(super) fn remove_directory(path: &Path) -> Outcome {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(tr("delete"), path, &error)),
        _ => Ok(()),
    }
}

/// 市集 repo 裡一個 JSON 檔最大多少位元組
const SOURCE_BYTES: u64 = 4 * 1024 * 1024;

/// 讀市集的複本裡的 JSON；是別人的資料，`top` 是複本的根目錄。沒有是 `None`
pub(super) fn read_source<T: DeserializeOwned>(top: &Path, path: &Path) -> Outcome<Option<T>> {
    let text = read_inside(top, path, SOURCE_BYTES)?;
    text.map(|text| serde_json::from_str(&text).map_err(|error| Problem::io(tr("parse"), path, &error))).transpose()
}

pub fn marketplaces(context: &Context) -> Outcome<Vec<Known>> {
    Ok(read(&known_file(context))?.unwrap_or_default())
}

/// 裝好的 plugin，名稱、說明與 tag 換成現在的語言。要寫回 `install.json` 的從 [`record`] 讀
pub fn installed(context: &Context) -> Vec<Installed> {
    let Ok(entries) = fs::read_dir(root(context).join("installed")) else {
        return Vec::new();
    };
    let mut found: Vec<Installed> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| read::<Installed>(&entry.path().join("install.json")).ok().flatten())
        // 名稱與 bin 會拿來組路徑；資料型沒有 bin
        .filter(|one| {
            let manifest = &one.manifest;
            valid_name(&manifest.name) && (manifest.level == Level::Data || valid_name(&manifest.bin))
        })
        .map(|one| localized(context, one))
        .collect();
    found.sort_by(|left, right| left.manifest.name.cmp(&right.manifest.name));
    found
}

/// 一個裝好的 plugin 存檔的樣子（英文原文）
pub(super) fn record(context: &Context, name: &str) -> Outcome<Option<Installed>> {
    if valid_name(name) { read(&home(context, name).join("install.json")) } else { Ok(None) }
}

/// 資料夾裡全部檔案的大小；不跟隨符號連結
pub fn disk_size(directory: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(directory) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| match entry.metadata() {
            Ok(found) if found.is_dir() => disk_size(&entry.path()),
            Ok(found) => found.len(),
            Err(_) => 0,
        })
        .fold(0, u64::saturating_add)
}

/// 裝好的 plugin 佔的磁碟空間：執行檔與它寫的資料
pub fn installed_size(context: &Context, name: &str) -> u64 {
    disk_size(&home(context, name)).saturating_add(disk_size(&data(context, name)))
}

pub(super) fn data(context: &Context, name: &str) -> PathBuf {
    root(context).join("data").join(name)
}

fn origin_file(context: &Context, name: &str) -> PathBuf {
    root(context).join("origins").join(name)
}

/// 解除安裝時記下留著的資料是誰寫的；放在 plugin 自己寫不到的地方
pub(super) fn keep_data(context: &Context, one: &Installed) -> Outcome {
    let origin = format!("{}\n{}", one.marketplace, one.url);
    write(&origin_file(context, &one.manifest.name), &origin)
}

/// 安裝前：留著的資料是另一個市集的同名 plugin 寫的話，改名收到旁邊，不交給這一個
pub(super) fn claim_data(context: &Context, one: &Installed) -> Outcome {
    let name = &one.manifest.name;
    let kept: Option<String> = read(&origin_file(context, name))?;
    let folder = data(context, name);
    let ours = format!("{}\n{}", one.marketplace, one.url);
    if kept.is_none_or(|origin| origin == ours) || !folder.exists() {
        return Ok(());
    }
    // 名稱裡不會有「.」，收起來的不會被當成別的 plugin 的資料
    let free = (1u32..10_000).map(|index| folder.with_extension(index.to_string())).find(|path| !path.exists());
    let aside = free.ok_or_else(|| Problem::Fatal(trf!("Could not set aside the old data of {name}", name)))?;
    fs::rename(&folder, &aside).map_err(|error| Problem::io(tr("move"), &folder, &error))
}

/// 名稱 → 裝好的 plugin
pub fn by_name(context: &Context) -> BTreeMap<String, Installed> {
    installed(context).into_iter().map(|one| (one.manifest.name.clone(), one)).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;

    use serde_json::json;

    use super::{Installed, claim_data, data, keep_data};
    use crate::actions::Context;

    fn from(url: &str) -> Installed {
        let manifest = json!({"protocol": 2, "name": "tool", "title": "x", "bin": "tool", "contributes": ["tab"]});
        Installed {
            manifest: serde_json::from_value(manifest).unwrap(),
            marketplace: "m".to_owned(),
            url: url.to_owned(),
            commit: String::new(),
            granted: Vec::new(),
            restore: false,
            locale: String::new(),
            messages: BTreeMap::new(),
        }
    }

    /// 同一個來源裝回來接得上；別的來源的同名 extension 拿不到，舊資料收在旁邊
    #[test]
    fn kept_data_only_goes_back_to_the_same_source() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let folder = data(&context, "tool");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("token"), "secret").unwrap();
        keep_data(&context, &from("first")).unwrap();
        claim_data(&context, &from("first")).unwrap();
        assert!(folder.join("token").exists());
        claim_data(&context, &from("second")).unwrap();
        assert!(!folder.exists() && folder.with_extension("1").join("token").exists());
    }
}
