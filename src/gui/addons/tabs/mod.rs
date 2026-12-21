//! 內建的右側欄分頁 plugin：用 [`am_plugin::Plugin`] 介面交出列、欄位與按鈕，畫面由通用的分頁畫。

pub mod git;
pub mod search;
pub mod snapshots;
pub mod todo;

#[cfg(test)]
mod git_test;
#[cfg(test)]
mod search_test;
