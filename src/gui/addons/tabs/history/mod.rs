//! 文件分頁裡一個檔案的歷史：代替檔案樹列出動到它的 commit，點一筆看那時的改動。

use std::time::{Duration, Instant};

use am_core::locale::tr;
use am_core::time::ago;
use am_core::trf;
use am_explorer::git::history::Commit;
use am_plugin::{Action, Show, TabRow};

use crate::actions::inspect::{self, Target};
use crate::actions::worktree::blame;

/// 列最近幾筆
const LIMIT: usize = 100;
/// 沒有新 commit 時多久重讀一次
const KEPT: Duration = Duration::from_secs(60);
/// 歷史列的代號開頭，後面是 hash
const COMMIT: &str = "h:";

/// 正在看哪個檔案的歷史
#[derive(Debug)]
pub struct History {
    /// 相對 repo 根目錄
    path: String,
    /// 點開的那一筆
    selected: String,
    /// 上次讀到的，與那時的 `HEAD` 和時間
    read: Option<(Option<String>, Instant, Vec<Commit>)>,
}

impl History {
    pub const fn new(path: String) -> Self {
        Self { path, selected: String::new(), read: None }
    }

    /// 點了一列：是 commit 就在中間欄看這個檔案當時的改動
    pub fn pick(&mut self, item: &str, target: Option<&Target>) -> Option<Show> {
        let hash = item.strip_prefix(COMMIT)?;
        hash.clone_into(&mut self.selected);
        // 在這個 commit 被改名的話用新名稱：意見記在還存在的路徑上
        let files = target.and_then(|target| inspect::commit_files(target, hash).ok()).unwrap_or_default();
        let renamed = files.iter().find(|one| one.original.as_deref() == Some(self.path.as_str()));
        let path = match renamed {
            Some(found) if !files.iter().any(|one| one.path == self.path) => found.path.clone(),
            _ => self.path.clone(),
        };
        Some(Show { commit: hash.to_owned(), path, ..Show::default() })
    }

    /// 分頁幾秒就重問一次，而大的 repo 要走完整段歷史才找得齊：`HEAD` 沒變就用上次的。
    /// 「幾分鐘前」是 git 寫的，久了還是重讀
    fn commits(&mut self, target: &Target) -> Result<Vec<Commit>, String> {
        let head = target.top.as_deref().and_then(|top| am_git::commit_of(top, "HEAD"));
        if let Some((before, when, found)) = &self.read
            && *before == head
            && when.elapsed() < KEPT
        {
            return Ok(found.clone());
        }
        // 多要一筆才知道後面還有沒有
        let found =
            blame::history(target, &self.path, LIMIT.saturating_add(1)).map_err(|problem| problem.to_string())?;
        self.read = Some((head, Instant::now(), found.clone()));
        Ok(found)
    }

    /// 第一列是檔名（右邊的按鈕回到檔案樹），下面是 commit
    pub fn rows(&mut self, target: &Target) -> Result<Vec<TabRow>, String> {
        let mut found = self.commits(target)?;
        let mut rows = vec![TabRow {
            id: "history".to_owned(),
            text: trf!("History of {path}", path = self.path),
            strong: true,
            buttons: vec![Action::new("close-history", tr("Back to the files")).icon("close")],
            ..TabRow::default()
        }];
        if found.is_empty() {
            rows.push(TabRow::note(tr("No commit has touched this file yet")));
        }
        let more = found.len() > LIMIT;
        found.truncate(LIMIT);
        rows.extend(found.into_iter().map(|commit| TabRow {
            selected: commit.hash == self.selected,
            id: format!("{COMMIT}{}", commit.hash),
            refer: format!("commit:{}", commit.hash),
            // 窄的時候從後面截掉，時間最要緊
            detail: [ago(commit.at), commit.author, commit.short].join(" · "),
            text: commit.subject,
            ..TabRow::default()
        }));
        if more {
            rows.push(TabRow::note(tr("Too many, only the first ones are listed")));
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use am_plugin::{Method, Plugin, Query, Response};

    use crate::actions::Context;
    use crate::actions::inspect::{self, Target};
    use crate::gui::addons::tabs::files::Files;
    use crate::gui::flow_tests::git;

    fn ask(tab: &mut Files, directory: &Path, action: &str, item: &str) -> Response {
        let query = Query {
            directory: Some(directory.to_path_buf()),
            action: Some(action.to_owned()).filter(|one| !one.is_empty()),
            item: Some(item.to_owned()).filter(|one| !one.is_empty()),
            ..Query::default()
        };
        tab.call(Method::Tab, &query).unwrap()
    }

    fn texts(response: &Response) -> Vec<&str> {
        response.rows.iter().map(|row| row.text.as_str()).collect()
    }

    #[test]
    fn the_files_tab_lists_the_commits_of_one_file_and_shows_each() {
        let root = tempfile::tempdir().unwrap();
        let repository = root.path().join("shop");
        let folder = repository.join("sub");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.txt"), "one\n").unwrap();
        git(&repository, &["init", "-q"]);
        git(&repository, &["add", "."]);
        git(&repository, &["commit", "-qm", "start"]);
        fs::write(repository.join("other.txt"), "o\n").unwrap();
        git(&repository, &["add", "."]);
        git(&repository, &["commit", "-qm", "elsewhere"]);
        fs::write(folder.join("a.txt"), "two\n").unwrap();
        git(&repository, &["commit", "-qam", "change"]);
        let mut tab = Files::new(Context::at(root.path()));

        // 選的是子資料夾：列上的路徑相對它，git 與畫面用相對 repo 根目錄的
        let tree = ask(&mut tab, &folder, "", "");
        assert!(tree.rows[0].menu.iter().any(|one| one.id == "history"));
        let listed = ask(&mut tab, &folder, "history", "f:a.txt");
        assert!(listed.rows[0].text.contains("sub/a.txt"), "{}", listed.rows[0].text);
        assert_eq!(texts(&listed)[1..], ["change", "start"]);
        let picked = ask(&mut tab, &folder, "", &listed.rows[2].id);
        let show = picked.show.unwrap();
        assert_eq!((show.path.as_str(), show.diff), ("sub/a.txt", false));
        assert!(picked.rows[2].selected);

        let back = ask(&mut tab, &folder, "close-history", "history");
        assert_eq!(texts(&back), ["a.txt"]);
        // 改掉的舊名稱也點得開
        git(&repository, &["mv", "other.txt", "new.txt"]);
        git(&repository, &["commit", "-qm", "rename"]);
        let old = ask(&mut tab, &folder, "history:other.txt", "");
        assert_eq!(texts(&old)[1..], ["rename", "elsewhere"]);
        let renamed = ask(&mut tab, &folder, "", &old.rows[1].id).show.unwrap();
        assert_eq!(renamed.path, "new.txt");
        let target = Target::open(&folder).unwrap();
        assert_ne!(inspect::show_file(&target, &renamed.commit, &renamed.path).unwrap(), []);

        // 不行的說明原因，檔案樹還在
        ask(&mut tab, &folder, "close-history", "");
        let refused = ask(&mut tab, &folder, "history:../x", "");
        assert!(refused.message.contains("not a file"), "{}", refused.message);
        assert_eq!(texts(&refused), ["a.txt"]);
        // 命令列給的是相對 repo 根目錄的路徑
        let other = ask(&mut tab, &folder, "history:new.txt", "");
        assert_eq!(texts(&other)[1..], ["rename"]);
    }
}
