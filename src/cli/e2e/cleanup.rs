//! 清理開發產物的端到端測試。不真的移走：垃圾桶是使用者的。

use std::fs::{self, File, FileTimes};
use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::Value;
use tempfile::TempDir;

use crate::end_to_end::{json, run};
use crate::plugins::scan::commit;

fn big(file: &Path) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, vec![1_u8; 2 << 20]).unwrap();
}

#[test]
fn only_what_the_analysis_lists_can_be_cleaned() {
    let root = TempDir::new().unwrap();
    let shop = root.path().join("work/shop");
    fs::create_dir_all(&shop).unwrap();
    fs::write(shop.join(".gitignore"), "node_modules/\nprivate/\n.env\n").unwrap();
    fs::write(shop.join("package.json"), "{}").unwrap();
    commit(&shop);
    for file in ["node_modules/a/index.js", "private/clients.db", "notes/plan.md"] {
        big(&shop.join(file));
    }
    let dir = shop.to_str().unwrap();
    let work = root.path().join("work");
    assert!(run(root.path(), &["root", "add", work.to_str().unwrap()]).status.success());

    let names = |found: &Value| -> Vec<(String, bool)> {
        let items = found[0]["items"].as_array().unwrap();
        let mut names: Vec<_> = items
            .iter()
            .map(|one| {
                let name = Path::new(one["path"].as_str().unwrap()).file_name().unwrap();
                (name.to_str().unwrap().to_owned(), one["recognized"].as_bool().unwrap())
            })
            .collect();
        names.sort_unstable();
        names
    };
    let expected = [("node_modules".to_owned(), true), ("private".to_owned(), false)];
    assert_eq!(names(&json(root.path(), &["cleanup", "--dir", dir, "--json"])), expected);
    // 匯入的全部，與上一層資料夾，看到的一樣
    assert_eq!(names(&json(root.path(), &["cleanup", "--all", "--json"])), expected);
    assert_eq!(names(&json(root.path(), &["cleanup", "--dir", work.to_str().unwrap(), "--json"])), expected);

    // 沒被忽略的、裡面的一部分、repo 本身、別的地方：帶著 `--apply` 也不動
    for path in ["notes", "node_modules/a", ".", "package.json", "../shop", "missing"] {
        let path = shop.join(path);
        let refused = run(root.path(), &["cleanup", path.to_str().unwrap(), "--apply"]);
        assert_eq!(refused.status.code(), Some(3), "{}", path.display());
    }
    // 被忽略但太小、清單沒列的（密鑰通常就是）：很久沒動也一樣
    let secret = shop.join("private-key/.env");
    fs::create_dir_all(secret.parent().unwrap()).unwrap();
    fs::write(&secret, "KEY").unwrap();
    let past = SystemTime::now() - Duration::from_hours(24 * 30);
    File::options().write(true).open(&secret).unwrap().set_times(FileTimes::new().set_modified(past)).unwrap();
    let kept = run(root.path(), &["cleanup", secret.to_str().unwrap(), "--apply"]);
    assert!(String::from_utf8_lossy(&kept.stdout).contains("not something the analysis lists"), "{kept:?}");
    assert!(secret.exists());
    // 剛寫過的也不動
    let fresh = run(root.path(), &["cleanup", shop.join("node_modules").to_str().unwrap(), "--apply"]);
    assert!(String::from_utf8_lossy(&fresh.stdout).contains("last two minutes"));
    assert!(shop.join("node_modules/a/index.js").exists() && shop.join("notes/plan.md").exists());
}
