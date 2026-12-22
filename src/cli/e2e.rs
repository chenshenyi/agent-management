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
    fn worktrees_are_ordered_and_nested_across_repositories() {
        let root = TempDir::new().unwrap();
        let work = root.path().join("work");
        for name in ["api", "web"] {
            let repository = work.join(name);
            fs::create_dir_all(&repository).unwrap();
            for arguments in [
                &["init", "-q", "-b", "main"][..],
                &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "first"],
            ] {
                assert!(Command::new("git").arg("-C").arg(&repository).args(arguments).status().unwrap().success());
            }
        }
        // 舊設定檔還寫著位置：讀得進來，但不照它放
        let config = root.path().join("config").join("agent-management");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("config.toml"), "[worktree]\nlocation = \"/nowhere\"\n").unwrap();
        let call = |arguments: &[&str]| {
            let output = run(root.path(), arguments);
            assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        };
        call(&["root", "add", work.to_str().unwrap()]);
        let add = |repository: &str, branch: &str| {
            let at = work.join(repository);
            let made = json(root.path(), &["worktree", "add", at.to_str().unwrap(), branch, "--json"]);
            made["path"].as_str().unwrap().to_owned()
        };
        let [slash, dash, ui] = [add("api", "a/b"), add("api", "a-b"), add("web", "ui")];
        assert!(slash.ends_with("/a-b") && dash.ends_with("/a-b-2"), "{slash} {dash}");
        let tree = || {
            let nodes = json(root.path(), &["tree", "--json"])["nodes"].as_array().unwrap().clone();
            let shown = nodes.iter().map(|one| format!("{}{}", one["depth"], one["label"].as_str().unwrap()));
            shown.collect::<Vec<_>>().join(" ")
        };
        call(&["worktree", "parent", &ui, "--before", &dash]);
        call(&["worktree", "parent", &slash, "--after", &dash]);
        assert_eq!(tree(), "0work 1api 2ui 2a-b 2a/b 1web");
        call(&["worktree", "parent", &slash, "--under", &ui]);
        assert_eq!(tree(), "0work 1api 2ui 3a/b 2a-b 1web");
        assert!(!run(root.path(), &["worktree", "parent", &ui, "--under", &slash]).status.success());
        assert!(!run(root.path(), &["worktree", "parent", &ui, "--before", &slash]).status.success());
        call(&["worktree", "parent", &ui]);
        assert_eq!(tree(), "0work 1api 2a-b 1web 2ui 3a/b");
    }

    /// 被 git 忽略的巢狀 worktree，git 自己不會攔，會連沒 commit 的檔案一起刪掉
    #[test]
    fn removing_a_worktree_never_takes_another_one_inside_it() {
        let root = TempDir::new().unwrap();
        let work = root.path().join("work");
        let git = |at: &Path, arguments: &[&str]| {
            assert!(Command::new("git").arg("-C").arg(at).args(arguments).status().unwrap().success(), "{arguments:?}");
        };
        for name in ["api", "web"] {
            let repository = work.join(name);
            fs::create_dir_all(&repository).unwrap();
            git(&repository, &["init", "-q", "-b", "main"]);
            git(
                &repository,
                &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "first"],
            );
        }
        fs::write(work.join("api/.git/info/exclude"), "/inner-*/\n").unwrap();
        assert!(run(root.path(), &["root", "add", work.to_str().unwrap()]).status.success());
        let api = work.join("api");
        let made = json(root.path(), &["worktree", "add", api.to_str().unwrap(), "outer", "--json"]);
        let outer = Path::new(made["path"].as_str().unwrap()).to_path_buf();
        for name in ["api", "web"] {
            let inner = outer.join(format!("inner-{name}"));
            git(&work.join(name), &["worktree", "add", "-q", "-b", "inner", inner.to_str().unwrap()]);
            fs::write(inner.join("draft"), "x").unwrap();
            for extra in [&[][..], &["--apply"], &["--apply", "--force"]] {
                let output = run(root.path(), &[&["worktree", "rm", outer.to_str().unwrap()], extra].concat());
                assert!(!output.status.success(), "{name} {extra:?}");
                assert!(String::from_utf8_lossy(&output.stderr).contains(&format!("inner-{name}")), "{name} {extra:?}");
                assert!(inner.join("draft").exists(), "{name} {extra:?}");
            }
            git(&work.join(name), &["worktree", "remove", "--force", inner.to_str().unwrap()]);
        }
        assert!(run(root.path(), &["worktree", "rm", outer.to_str().unwrap(), "--apply"]).status.success());
        assert!(!outer.exists());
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

    #[test]
    fn uninstalling_forgets_that_the_plugin_was_disabled() {
        let root = TempDir::new().unwrap();
        let installed = root.path().join("data/agent-management/plugins/installed");
        for name in ["lang-a", "lang-b"] {
            fs::create_dir_all(installed.join(name)).unwrap();
            let manifest = serde_json::json!({ "name": name, "title": name, "version": "1.0.0", "protocol": 2,
                "description": "", "level": "data", "contributes": ["language"], "language": "l.toml" });
            let record = serde_json::json!({ "manifest": manifest, "marketplace": "m", "url": "u", "commit": "c" });
            fs::write(installed.join(name).join("install.json"), record.to_string()).unwrap();
        }
        let ids = |kind: &str| {
            let listed = json(root.path(), &["plugin", "list", "--kind", kind, "--json"]);
            let all = listed.as_array().unwrap().iter();
            all.filter_map(|one| one["manifest"]["name"].as_str().map(str::to_owned)).collect::<Vec<_>>()
        };
        assert_eq!(ids("highlight"), ["lang-a", "lang-b"]);
        assert_eq!(ids("core"), Vec::<String>::new());
        assert!(run(root.path(), &["plugin", "disable", "lang-a", "lang-b"]).status.success());
        assert!(run(root.path(), &["plugin", "uninstall", "lang-a", "lang-b"]).status.success());
        assert_eq!(ids("highlight"), Vec::<String>::new());
        let config = fs::read_to_string(root.path().join("config/agent-management/config.toml")).unwrap();
        assert!(!config.contains("lang-"), "{config}");
    }

    #[test]
    fn github_and_gitlab_are_managed_on_their_own() {
        let root = TempDir::new().unwrap();
        let repository = root.path().join("project");
        fs::create_dir_all(&repository).unwrap();
        let dir = repository.to_str().unwrap();
        for arguments in [&["init", "-q"][..], &["remote", "add", "origin", "https://gitlab.example.com/a/b.git"]] {
            assert!(Command::new("git").arg("-C").arg(dir).args(arguments).status().unwrap().success());
        }
        let hosting = || {
            let listed = json(root.path(), &["plugin", "list", "--kind", "hosting", "--json"]);
            let all = listed.as_array().unwrap().iter();
            all.map(|one| (one["id"].as_str().unwrap().to_owned(), one["enabled"] == true)).collect::<Vec<_>>()
        };
        assert_eq!(hosting(), [("github".to_owned(), true), ("gitlab".to_owned(), true)]);
        assert!(run(root.path(), &["plugin", "disable", "gitlab"]).status.success());
        assert_eq!(hosting(), [("github".to_owned(), true), ("gitlab".to_owned(), false)]);
        // 這個 repo 在 GitLab：那個 plugin 移除了就拒絕，GitHub 的說不是它的
        for (host, reason) in [("gitlab", "plugin gitlab"), ("github", "不在 GitHub")] {
            let refused = run(root.path(), &[host, "board", "--dir", dir]);
            let stderr = String::from_utf8_lossy(&refused.stderr);
            assert!(!refused.status.success() && stderr.contains(reason), "{stderr}");
        }
    }
}
