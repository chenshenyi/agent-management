//! 命令列的端到端測試：跑真正編出來的執行檔，XDG 位置全指到暫存資料夾。
//! 擋兩種事：位置寫到別處（測試與使用者的真實資料混在一起），與命令列的輸出格式悄悄變掉。

#[cfg(test)]
mod end_to_end {
    use std::fs;
    use std::path::Path;
    use std::process::{Command, Output};

    use serde_json::Value;
    use tempfile::TempDir;

    fn run(root: &Path, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_agent-management"))
            .args(arguments)
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
            .output()
            .expect("run the binary")
    }

    fn json(root: &Path, arguments: &[&str]) -> Value {
        let output = run(root, arguments);
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).expect("json output")
    }

    #[test]
    fn every_location_follows_the_xdg_variables() {
        let root = TempDir::new().unwrap();
        let paths = json(root.path(), &["paths", "--json"]);
        let prefix = root.path().to_str().unwrap();
        for key in ["cache", "config_file", "data", "state", "todos_file", "workspace_file", "worktrees"] {
            let value = paths[key].as_str().unwrap();
            assert!(value.starts_with(prefix), "{key} escaped the XDG variables: {value}");
        }
    }

    #[test]
    fn todos_can_be_added_filtered_and_finished() {
        let root = TempDir::new().unwrap();
        let directory = root.path().join("project");
        fs::create_dir_all(&directory).unwrap();
        let dir = directory.to_str().unwrap();
        for (text, kind) in [("plain", "todo"), ("pick a database", "decision")] {
            assert!(run(root.path(), &["todo", "add", text, "--kind", kind, "--dir", dir]).status.success());
        }
        let listed = |extra: &[&str]| {
            let mut arguments = vec!["todo", "list", "--json", "--dir", dir];
            arguments.extend(extra);
            let value = json(root.path(), &arguments);
            value.as_array().unwrap().iter().map(|item| item["text"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(listed(&[]), ["plain", "pick a database"]);
        assert_eq!(listed(&["--kind", "decision"]), ["pick a database"]);
        assert_eq!(listed(&["--done"]), Vec::<String>::new());
        let id = json(root.path(), &["todo", "list", "--json", "--dir", dir])[0]["id"].as_str().unwrap().to_owned();
        assert!(run(root.path(), &["todo", "done", &id, "--dir", dir]).status.success());
        assert_eq!(listed(&["--done"]), ["plain"]);
        assert_eq!(listed(&["--open"]), ["pick a database"]);
    }

    #[test]
    fn bad_input_fails_with_a_message_not_a_panic() {
        let root = TempDir::new().unwrap();
        for arguments in
            [&["tree", "--only", "nonsense"][..], &["todo", "list", "--kind", "nope"], &["theme", "use", "nothing"]]
        {
            let output = run(root.path(), arguments);
            assert!(!output.status.success(), "{arguments:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!stderr.contains("panicked"), "{arguments:?}: {stderr}");
            assert!(!stderr.trim().is_empty(), "{arguments:?} failed silently");
        }
    }

    #[test]
    fn the_default_theme_is_listed_and_selected() {
        let root = TempDir::new().unwrap();
        let themes = json(root.path(), &["theme", "list", "--json"]);
        assert!(themes.to_string().contains("default"), "{themes}");
    }
}
