//! 外部 plugin 的位置與讀寫：市集清單與裝好的 plugin 在 data，市集 repo 的複本與建置暫存在 cache。

use super::locales::localized;
use crate::actions::Context;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::problem::Problem;
use am_market::external::Level;
use am_market::external::Manifest;
use am_market::external::valid_name;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;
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

pub(super) fn known_file(context: &Context) -> PathBuf {
    root(context).join("marketplaces.json")
}

pub(super) fn home(context: &Context, name: &str) -> PathBuf {
    root(context).join("installed").join(name)
}

pub(super) fn read<T: DeserializeOwned>(path: &Path) -> Outcome<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| Problem::io(tr("parse"), path, &error)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Problem::io(tr("read"), path, &error)),
    }
}

pub(super) fn write(path: &Path, value: &impl Serialize) -> Outcome {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| Problem::io(tr("serialize"), path, &error))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io(tr("create"), parent, &error))?;
    }
    fs::write(path, bytes).map_err(|error| Problem::io(tr("write"), path, &error))
}

pub(super) fn remove_directory(path: &Path) -> Outcome {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(tr("delete"), path, &error)),
        _ => Ok(()),
    }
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

/// 名稱 → 裝好的 plugin
pub fn by_name(context: &Context) -> BTreeMap<String, Installed> {
    installed(context).into_iter().map(|one| (one.manifest.name.clone(), one)).collect()
}
