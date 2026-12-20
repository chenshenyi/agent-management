//! 建置、安裝、解除安裝與權限。建置腳本是別人的程式，只在沙箱裡跑。

use super::market::Preview;
use super::store::read;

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
use crate::model::plugins::sandbox;
use crate::system::plugins as process;
use crate::system::problem::Outcome;
use crate::system::problem::Problem;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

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
pub fn install(context: &Context, preview: &Preview, granted: &[String]) -> Outcome {
    let one = &preview.installed;
    requested(one, granted)?;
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
    build(context, &preview.source, &one.manifest.name, &one.manifest.bin)?;
    write(&destination.join("install.json"), &record)?;
    mark_changed(context)?;
    if let Some(id) = &one.manifest.replaces {
        set_enabled(context, id, false)?;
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
fn build(context: &Context, source: &Path, name: &str, bin: &str) -> Outcome {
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
    let readable = [real(&tools), source.clone()];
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

pub fn uninstall(context: &Context, name: &str) -> Outcome {
    let one = installed(context)
        .into_iter()
        .find(|one| one.manifest.name == name)
        .ok_or_else(|| Problem::Refused(format!("沒有裝 {name}")))?;
    remove_directory(&home(context, name))?;
    remove_directory(&data(context, name))?;
    mark_changed(context)?;
    if let Some(id) = one.manifest.replaces.as_ref().filter(|_| one.restore) {
        set_enabled(context, id, true)?;
    }
    Ok(())
}
