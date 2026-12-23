//! 「以後都允許」的權限規則：一個資料夾一份，存在本程式的 `allowed.json`（XDG data），啟動 claude 時才帶進去。
//! 不寫進 repo，也不放在 `.agent-management.toml`：那兩個 agent 都改得到，clone 來的也會帶著。

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::actions::Context;
use am_chat::rules::parts;
use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Allowed {
    version: u32,
    /// 資料夾或 repo 的主要 checkout → 規則，先加的在前
    pub folders: BTreeMap<PathBuf, Vec<String>>,
}

pub fn path(context: &Context) -> PathBuf {
    context.local.data().join("allowed.json")
}

fn update(context: &Context, change: impl FnOnce(&mut Allowed) -> Outcome) -> Outcome {
    file::update(&path(context), &context.local.state().join("allowed.lock"), |all: &mut Allowed| {
        all.version = VERSION;
        change(all)
    })
}

/// 規則跟著哪個資料夾：git repo 是主要 checkout（它的 worktree 共用），其他是自己
pub fn folder(directory: &Path) -> PathBuf {
    let main = am_git::toplevel(directory).and_then(|_| am_git::worktrees(directory).ok()?.into_iter().next());
    let found = main.map_or_else(|| directory.to_path_buf(), |one| one.path);
    // session 記的是正規化過的路徑，寫法不同也要對得上
    fs::canonicalize(&found).unwrap_or(found)
}

/// claude 執行的指令不能放寬自己的權限
pub fn refuse_agents() -> Outcome {
    if env::var_os("CLAUDECODE").is_none() {
        return Ok(());
    }
    Err(Problem::Refused(tr("Commands run inside Claude Code cannot change what it is allowed to do").to_owned()))
}

pub fn all(context: &Context) -> Outcome<Allowed> {
    file::load(&path(context))
}

/// 在這個資料夾啟動 claude 時要放行的；檔案讀不懂就當作沒有，會照樣問使用者
pub fn rules(context: &Context, directory: &Path) -> Vec<String> {
    let mut found = all(context).unwrap_or_default().folders;
    if found.is_empty() { Vec::new() } else { found.remove(&folder(directory)).unwrap_or_default() }
}

pub fn add(context: &Context, directory: &Path, rule: &str) -> Outcome {
    refuse_agents()?;
    let rule = rule.trim();
    if parts(rule).is_none() {
        let problem = trf!(
            "Not a permission rule: {rule}. It looks like Bash(npm install *) or WebFetch(domain:example.com)",
            rule
        );
        return Err(Problem::Refused(problem));
    }
    let key = folder(directory);
    update(context, |all| {
        let rules = all.folders.entry(key).or_default();
        if !rules.iter().any(|one| one == rule) {
            rules.push(rule.to_owned());
        }
        Ok(())
    })
}

/// `folder` 是 [`all`] 列出來的那一個：資料夾可能已經不在了
pub fn remove(context: &Context, folder: &Path, rule: &str) -> Outcome {
    update(context, |all| {
        let gone = || Problem::Refused(trf!("No such rule: {rule}", rule));
        let rules = all.folders.get_mut(folder).ok_or_else(gone)?;
        let before = rules.len();
        rules.retain(|one| one != rule);
        if rules.len() == before {
            return Err(gone());
        }
        all.folders.retain(|_, left| !left.is_empty());
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{path, remove, rules, update};
    use crate::actions::Context;

    #[test]
    fn rules_belong_to_one_folder_and_a_broken_file_allows_nothing() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let top = fs::canonicalize(root.path()).unwrap();
        let (one, two) = (top.join("one"), top.join("two"));
        for folder in [&one, &two] {
            fs::create_dir_all(folder).unwrap();
        }
        update(&context, |all| {
            all.folders.insert(one.clone(), vec!["Bash(npm install *)".to_owned()]);
            Ok(())
        })
        .unwrap();
        assert_eq!(rules(&context, &one), ["Bash(npm install *)"]);
        assert_eq!(rules(&context, &two), Vec::<String>::new());
        assert!(remove(&context, &two, "Bash(npm install *)").is_err());
        remove(&context, &one, "Bash(npm install *)").unwrap();
        assert_eq!(rules(&context, &one), Vec::<String>::new());
        fs::write(path(&context), "{").unwrap();
        assert_eq!(rules(&context, &one), Vec::<String>::new());
        assert!(remove(&context, &one, "x").is_err(), "讀不懂的檔案不能被蓋掉");
        assert_eq!(fs::read_to_string(path(&context)).unwrap(), "{");
    }
}
