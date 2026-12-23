//! 外部 plugin 自己的翻譯：市集裡有哪些、下載了哪些、現在用哪個。只複製要的那幾種，其他的留在市集。

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::slice;

use super::market::{DEFINITION_BYTES, listed};
use super::store::{Installed, clones, home, installed, mark_changed, read};
use crate::actions::Context;
use crate::model::settings::{LOCALES_PREFIX, change};
use crate::system::config::{Change, apply};
use am_core::locale::{self, tr};
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_market::external::{MANIFEST_FILE, Manifest, valid_source};
use am_market::locale::{PluginLocale, valid_code};

/// 英文原文，不用下載
pub const ENGLISH: &str = "en";

/// 一個裝好的 plugin 的語言
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Languages {
    /// 使用者替它選的；`None` 是跟著 App
    pub chosen: Option<String>,
    pub downloaded: Vec<String>,
    /// 市集裡有的（含下載了的）
    pub offered: Vec<String>,
}

fn folder(context: &Context, name: &str) -> PathBuf {
    home(context, name).join("locales")
}

fn file(context: &Context, name: &str, code: &str) -> PathBuf {
    folder(context, name).join(format!("{code}.toml"))
}

pub fn downloaded(context: &Context, name: &str) -> Vec<String> {
    let Ok(entries) = fs::read_dir(folder(context, name)) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.strip_suffix(".toml").map(str::to_owned))
        .filter(|code| valid_code(code))
        .collect();
    found.sort();
    found
}

/// 換上現在該用的語言；沒下載就維持英文原文
pub(super) fn localized(context: &Context, mut one: Installed) -> Installed {
    let chosen = context.config.plugins.locales.get(&one.manifest.name);
    let code = chosen.cloned().unwrap_or_else(|| locale::code().to_owned());
    if code == ENGLISH || !valid_code(&code) {
        return one;
    }
    let text = fs::read_to_string(file(context, &one.manifest.name, &code)).ok();
    if let Some(found) = text.and_then(|text| PluginLocale::parse(&text).ok()) {
        put(&mut one.manifest, &found);
        one.locale = code;
        one.messages = found.messages;
    }
    one
}

/// 翻譯有寫的才換掉
pub(super) fn put(manifest: &mut Manifest, found: &PluginLocale) {
    for (text, new) in [(&mut manifest.title, &found.title), (&mut manifest.description, &found.description)] {
        if !new.is_empty() {
            text.clone_from(new);
        }
    }
    if !found.tags.is_empty() {
        manifest.tags.clone_from(&found.tags);
    }
}

/// 從 plugin 的來源讀一種翻譯並檢查。`top` 是市集的複本：檔案一定要真的在裡面（連結也不能指出去）
pub(super) fn from_source(top: &Path, source: &Path, manifest: &Manifest, code: &str) -> Outcome<String> {
    let relative = manifest.locales.get(code).filter(|path| valid_code(code) && valid_source(path));
    let relative =
        relative.ok_or_else(|| Problem::Refused(trf!("{name} has no language {code}", name = manifest.name, code)))?;
    let file = source.join(relative);
    let failed = |error| Problem::io(tr("read"), &file, &error);
    let real = fs::canonicalize(&file).map_err(failed)?;
    let found = fs::metadata(&real).map_err(failed)?;
    if !real.starts_with(fs::canonicalize(top).map_err(failed)?) || !found.is_file() || found.len() > DEFINITION_BYTES {
        return Err(Problem::Refused(trf!(
            "{name} has to be a regular file of at most {size} KiB",
            name = relative,
            size = 64
        )));
    }
    let text = fs::read_to_string(&real).map_err(failed)?;
    drop(PluginLocale::parse(&text).map_err(Problem::Refused)?);
    Ok(text)
}

/// 寫進安裝位置；`texts` 是（代號、內容）
pub(super) fn store(context: &Context, name: &str, texts: &[(String, String)]) -> Outcome {
    for (code, text) in texts {
        let file = file(context, name, code);
        fs::create_dir_all(folder(context, name)).map_err(|error| Problem::io(tr("create"), &file, &error))?;
        fs::write(&file, text).map_err(|error| Problem::io(tr("write"), &file, &error))?;
    }
    Ok(())
}

/// 市集現在提供的來源資料夾與說明檔：名稱 → …。裝的時候那一版可能還沒有翻譯，所以看市集現在的
fn sources(context: &Context, plugins: &[Installed]) -> BTreeMap<String, (PathBuf, Manifest)> {
    let mut found = BTreeMap::new();
    let mut markets: Vec<&str> = plugins.iter().map(|one| one.marketplace.as_str()).collect();
    markets.sort_unstable();
    markets.dedup();
    for market in markets {
        for one in listed(context, market).unwrap_or_default() {
            let ours = |have: &&Installed| have.manifest.name == one.name && have.marketplace == market;
            if plugins.iter().any(|have| ours(&have)) {
                let source = clones(context).join(market).join(&one.source);
                if let Ok(Some(manifest)) = read::<Manifest>(&source.join(MANIFEST_FILE)) {
                    found.insert(one.name, (source, manifest));
                }
            }
        }
    }
    found
}

/// 一個裝好的 plugin 有哪些語言
pub fn languages_of(context: &Context, one: &Installed) -> Languages {
    let name = &one.manifest.name;
    let downloaded = downloaded(context, name);
    let mut offered = downloaded.clone();
    if let Some((_, manifest)) = sources(context, slice::from_ref(one)).remove(name) {
        offered.extend(manifest.locales.into_keys().filter(|code| valid_code(code)));
    }
    offered.sort();
    offered.dedup();
    Languages { chosen: context.config.plugins.locales.get(name).cloned(), downloaded, offered }
}

/// `names` 空的是全部裝好的
fn selected(context: &Context, names: &[String]) -> Outcome<Vec<Installed>> {
    let all = installed(context);
    if let Some(name) = names.iter().find(|name| !all.iter().any(|one| one.manifest.name == **name)) {
        return Err(Problem::Refused(trf!("{name} is not installed", name)));
    }
    Ok(all.into_iter().filter(|one| names.is_empty() || names.contains(&one.manifest.name)).collect())
}

/// 市集有這個語言、但還沒下載的裝好的 plugin
pub fn missing(context: &Context, code: &str) -> Vec<String> {
    let all = installed(context);
    let mut found: Vec<String> = sources(context, &all)
        .into_iter()
        .filter(|(name, (_, manifest))| manifest.locales.contains_key(code) && !file(context, name, code).exists())
        .map(|(name, _)| name)
        .collect();
    found.sort();
    found
}

/// 下載一種語言。`names` 空的是全部有提供它的；指定了卻沒提供是錯誤。回傳下載了哪些
pub fn download(context: &Context, names: &[String], code: &str) -> Outcome<Vec<String>> {
    let wanted = selected(context, names)?;
    let mut found = sources(context, &wanted);
    let mut texts = Vec::new();
    for one in &wanted {
        let name = &one.manifest.name;
        let offer = found.remove(name).filter(|(_, manifest)| manifest.locales.contains_key(code));
        match offer {
            Some((source, manifest)) => {
                let top = clones(context).join(&one.marketplace);
                texts.push((name.clone(), from_source(&top, &source, &manifest, code)?));
            }
            None if names.is_empty() => {}
            None => return Err(Problem::Refused(trf!("{name} has no language {code}", name, code))),
        }
    }
    for (name, text) in &texts {
        store(context, name, &[(code.to_owned(), text.clone())])?;
    }
    mark_changed(context)?;
    Ok(texts.into_iter().map(|(name, _)| name).collect())
}

/// 刪掉下載的語言。`names` 空的是全部裝好的
pub fn discard(context: &Context, names: &[String], code: &str) -> Outcome {
    if !valid_code(code) {
        return Err(Problem::Refused(trf!("Not a language code: {code}", code)));
    }
    for one in selected(context, names)? {
        let file = file(context, &one.manifest.name, code);
        match fs::remove_file(&file) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(Problem::io(tr("delete"), &file, &error)),
            _ => {}
        }
    }
    mark_changed(context)
}

/// 換語言要寫的設定：`None` 是跟著 App。要先下載（英文不用）
pub fn change_language(context: &Context, name: &str, code: Option<&str>) -> Outcome<Change> {
    drop(selected(context, &[name.to_owned()])?);
    if let Some(code) = code
        && code != ENGLISH
        && !downloaded(context, name).iter().any(|one| one == code)
    {
        return Err(Problem::Refused(trf!(
            "{name} does not have {code} yet; run `extension language add {code} {name}` first",
            name,
            code
        )));
    }
    let values = code.map(|code| vec![code.to_owned()]);
    change(&format!("{LOCALES_PREFIX}{name}"), values).map_err(Problem::Refused)
}

/// 命令列：換一個 plugin 的語言並寫進設定檔
pub fn set_language(context: &Context, name: &str, code: Option<&str>) -> Outcome {
    apply(&context.local.config_file(), &[change_language(context, name, code)?])
}
