//! 要上傳到 release 的檔案：提出時記下是哪一份，送出時已經換過的不送。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attached {
    /// 完整的真正位置，不是 symlink
    pub path: PathBuf,
    /// 幾個位元組
    pub size: u64,
    /// 提出時的內容（git 的雜湊）；還沒檢查過是空的
    pub hash: String,
}

impl Attached {
    pub fn new(path: &Path) -> Self {
        Self { path: path.to_path_buf(), ..Self::default() }
    }

    /// 網站上的檔名
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}
