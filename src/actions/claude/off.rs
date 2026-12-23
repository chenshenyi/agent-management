//! 在本程式裡停用的技能與 MCP 伺服器：Claude Code 沒有命令可以停用它們，所以存在本程式的 `claude-code.json`（XDG data），
//! 啟動 claude 時才經 `--settings` 帶進去。在終端機自己開的 claude 不受影響。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::PLUGIN;
use crate::actions::Context;
use crate::actions::conversation::allowed::refuse_agents;
use crate::model::session::claude;
use am_core::file;
use am_core::problem::Outcome;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Off {
    version: u32,
    pub skills: Vec<String>,
    pub servers: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Skill,
    Server,
}

fn path(context: &Context) -> PathBuf {
    context.local.data().join("claude-code.json")
}

pub fn load(context: &Context) -> Outcome<Off> {
    file::load(&path(context))
}

/// 啟用時 agent 會多拿到東西，所以 claude 執行的指令不能做
pub fn set(context: &Context, kind: Kind, name: &str, enabled: bool) -> Outcome {
    if enabled {
        refuse_agents()?;
    }
    let name = super::plain(name)?;
    file::update(&path(context), &context.local.state().join("claude-code.lock"), |all: &mut Off| {
        all.version = VERSION;
        let names = match kind {
            Kind::Skill => &mut all.skills,
            Kind::Server => &mut all.servers,
        };
        names.retain(|one| one != name);
        if !enabled {
            names.push(name.to_owned());
        }
        Ok(())
    })
}

/// 啟動 claude 的參數加上停用的那些；功能被移除，或檔案讀不懂時照原本的
pub fn apply(context: &Context, args: Vec<String>) -> Vec<String> {
    if !context.enabled(PLUGIN) {
        return args;
    }
    let off = load(context).unwrap_or_default();
    claude::without(args, &off.skills, &off.servers)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Kind, apply, load, path, set};
    use crate::actions::Context;

    #[test]
    fn what_is_turned_off_is_passed_to_every_start() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        assert_eq!(apply(&context, vec!["--x".to_owned()]), ["--x"]);
        set(&context, Kind::Skill, "pdf", false).unwrap();
        set(&context, Kind::Skill, "pdf", false).unwrap();
        set(&context, Kind::Server, "notes", false).unwrap();
        assert_eq!(load(&context).unwrap().skills, ["pdf"]);
        let args = apply(&context, vec!["--x".to_owned()]);
        let found: serde_json::Value = serde_json::from_str(&args[1]).unwrap();
        let expected = serde_json::json!({
            "skillOverrides": { "pdf": "off" }, "deniedMcpServers": [{ "serverName": "notes" }]
        });
        assert_eq!((found, args[2].as_str()), (expected, "--x"));
        assert!(set(&context, Kind::Skill, "--flag", false).is_err());
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        fs::create_dir_all(context.local.data()).unwrap();
        fs::write(path(&context), "{").unwrap();
        assert!(set(&context, Kind::Skill, "pdf", false).is_err());
        assert_eq!(fs::read_to_string(path(&context)).unwrap(), "{");
        assert_eq!(apply(&context, Vec::new()), Vec::<String>::new());
    }
}
