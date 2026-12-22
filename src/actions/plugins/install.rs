//! 建置、安裝、解除安裝與權限。建置腳本是別人的程式，只在沙箱裡跑。

use super::depends::{LANGUAGE_FILE, THEME_FILE, dependents, required};
use super::market::{Preview, data_file, definition};
use super::store::read;
use std::slice;

use super::set_enabled;
use super::store::Installed;
use super::store::by_name;
use super::store::clones;
use super::store::data;
use super::store::home;
use super::store::installed;
use super::store::mark_changed;
use super::store::remove_directory;
use super::store::write;
use crate::actions::Context;
use am_core::problem::Outcome;
use am_core::problem::Problem;
use am_market::external::{Extension, Level};
use am_market::process;
use am_market::sandbox;
use std::env;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

/// 使用者在安裝前同意的事
#[derive(Debug, Default, Clone)]
pub struct Consent {
    /// 沙箱裡給哪些權限
    pub granted: Vec<String>,
    /// 同意讓 `full` 級不受沙箱限制
    pub trust: bool,
}

impl Consent {
    /// agent 在背景也能跑命令列，不受沙箱的 plugin 只能由人同意
    fn trust_allowed(&self) -> Outcome {
        if !self.trust {
            return Err(Problem::Refused("這個 plugin 不受沙箱限制；確定信任它才安裝（`--trust`）".to_owned()));
        }
        if env::var_os("CLAUDECODE").is_some() {
            return Err(Problem::Refused("Claude Code 裡不能同意完全信任；請你自己在終端機或視窗安裝".to_owned()));
        }
        Ok(())
    }
}

/// 只能同意 plugin 有申請的權限
fn requested(one: &Installed, granted: &[String]) -> Outcome {
    let extra = granted.iter().find(|permission| !one.manifest.permissions.contains(permission));
    extra.map_or(Ok(()), |extra| Err(Problem::Refused(format!("{} 沒有申請 {extra}", one.manifest.name))))
}

/// 開或關一個已安裝 plugin 的權限
pub fn set_grant(context: &Context, name: &str, permission: &str, on: bool) -> Outcome {
    let mut one = by_name(context).remove(name).ok_or_else(|| Problem::Refused(format!("沒有裝 {name}")))?;
    one.granted.retain(|held| held != permission);
    if on {
        one.granted.push(permission.to_owned());
        requested(&one, &one.granted)?;
    }
    write(&home(context, name).join("install.json"), &one)?;
    mark_changed(context)
}

/// 建置並安裝使用者確認過的那一版，只給 `granted` 的權限。要跑幾分鐘
pub fn install(context: &Context, preview: &Preview, consent: &Consent) -> Outcome {
    let one = &preview.installed;
    let granted = &consent.granted;
    if one.manifest.level == Level::Full {
        consent.trust_allowed()?;
    }
    requested(one, granted)?;
    for dependency in required(context, preview)? {
        place(context, &dependency, &[])?;
    }
    place(context, preview, granted)
}

/// 放進安裝位置（相依的已經處理過）
fn place(context: &Context, preview: &Preview, granted: &[String]) -> Outcome {
    let one = &preview.installed;
    if process::head(&clones(context).join(&one.marketplace))? != one.commit {
        return Err(Problem::Refused("確認之後市集內容變了，請重新看一次".to_owned()));
    }
    let destination = home(context, &one.manifest.name);
    let mut record = one.clone();
    // 重新安裝時內建功能早就停了，沿用第一次記下的
    record.restore = read::<Installed>(&destination.join("install.json"))?.map_or_else(
        || one.manifest.replaces.as_deref().is_some_and(|id| context.config.enabled(id)),
        |before| before.restore,
    );
    granted.clone_into(&mut record.granted);
    if one.manifest.level == Level::Data {
        let text = definition(&preview.source, &one.manifest)?;
        remove_directory(&destination)?;
        fs::create_dir_all(&destination).map_err(|error| Problem::io("建立", &destination, &error))?;
        let kind = data_file(&one.manifest).map(|(kind, _)| kind);
        let file = destination.join(if kind == Some(Extension::Theme) { THEME_FILE } else { LANGUAGE_FILE });
        fs::write(&file, text).map_err(|error| Problem::io("寫入", &file, &error))?;
    } else {
        build(context, &preview.source, &one.manifest.name, &one.manifest.bin, &one.marketplace)?;
    }
    write(&destination.join("install.json"), &record)?;
    mark_changed(context)?;
    if let Some(id) = &one.manifest.replaces {
        set_enabled(context, slice::from_ref(id), false)?;
    }
    Ok(())
}

pub(super) fn private_paths(context: &Context) -> Vec<(String, PathBuf)> {
    sandbox::PRIVATE
        .iter()
        .enumerate()
        .map(|(index, path)| (format!("P{index}"), context.local.home.join(path)))
        .collect()
}

/// 在只屬於這次安裝的全新資料夾裡建置，再把執行檔搬過去。建置腳本能寫的東西不會留到下一次，
/// 也碰不到裝好的 plugin
fn build(context: &Context, source: &Path, name: &str, bin: &str, market: &str) -> Outcome {
    let work = context.local.cache().join("plugin-build").join(name);
    remove_directory(&work)?;
    let folders = ["root", "target", "cargo", "tmp"].map(|folder| work.join(folder));
    for folder in &folders {
        fs::create_dir_all(folder).map_err(|error| Problem::io("建立", folder, &error))?;
    }
    // 沙箱比對的是解析過連結的路徑
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let writable = folders.map(|folder| real(&folder));
    let [installed_to, built_in, cargo, scratch] = &writable;
    let tools = process::toolchain(scratch)?;
    let source = real(source);
    // cargo 會往上找工作區的 Cargo.toml 與 Cargo.lock，所以整個市集 repo 都要讀得到（寫不行）
    let readable = [real(&tools), real(&clones(context).join(market))];
    let mut parameters = vec![("HOME".to_owned(), real(&context.local.home))];
    parameters.extend(writable.iter().enumerate().map(|(index, path)| (format!("W{index}"), path.clone())));
    parameters.extend(readable.iter().enumerate().map(|(index, path)| (format!("A{index}"), path.clone())));
    let rules = process::Sandbox { profile: sandbox::build_profile(writable.len(), readable.len()), parameters };
    let plan = process::Build {
        source: &source,
        destination: installed_to,
        target: built_in,
        cargo_home: cargo,
        temporary: scratch,
    };
    process::build(&plan, &tools, &rules)?;
    let built = installed_to.join("bin").join(bin);
    if !fs::symlink_metadata(&built).is_ok_and(|one| one.is_file()) {
        return Err(Problem::Fatal(format!("建置完沒有執行檔 {bin}")));
    }
    let destination = home(context, name);
    remove_directory(&destination)?;
    let folder = destination.join("bin");
    fs::create_dir_all(&folder).map_err(|error| Problem::io("建立", &folder, &error))?;
    fs::copy(&built, folder.join(bin)).map_err(|error| Problem::io("安裝", &built, &error))?;
    remove_directory(&work)
}

/// 解除安裝幾個：有一個裝不掉（沒裝、清單外的還依賴它）就都不動
pub fn uninstall(context: &Context, names: &[String]) -> Outcome {
    let all = installed(context);
    let mut enable = names.to_vec();
    for name in names {
        let using: Vec<String> = dependents(context, name).into_iter().filter(|one| !names.contains(one)).collect();
        if !using.is_empty() {
            return Err(Problem::Refused(format!("{} 依賴 {name}，先解除安裝它們", using.join("、"))));
        }
        let one = all
            .iter()
            .find(|one| one.manifest.name == *name)
            .ok_or_else(|| Problem::Refused(format!("沒有裝 {name}")))?;
        enable.extend(one.manifest.replaces.clone().filter(|_| one.restore));
    }
    // 停用清單裡的名字一起拿掉（不然裝回來還是停用的）；解除安裝後就不認得它了，所以先寫
    set_enabled(context, &enable, true)?;
    for name in names {
        remove_directory(&home(context, name))?;
        remove_directory(&data(context, name))?;
    }
    mark_changed(context)
}
