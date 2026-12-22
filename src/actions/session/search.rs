//! 在這台電腦全部的 Claude Code 對話裡找字（只讀）。

use std::sync::atomic::AtomicBool;

use crate::actions::Context;
use crate::model::session::claude;
use am_chat::search::{self, Hit};

/// 最近的對話在前，找到就交給 `each`；回傳是不是太多而沒找完。要讀很多檔案，在背景執行緒叫
pub fn chats(context: &Context, query: &str, limit: usize, stop: &AtomicBool, each: impl FnMut(Vec<Hit>)) -> bool {
    search::search(&claude::config_directory(&context.local.home), query, limit, stop, each)
}
