//! 命令列的端到端測試，一個主題一個檔。共用的 `run`、`json` 在 `end_to_end`。

#[cfg(test)]
mod ai_review;
#[cfg(test)]
mod claude;
#[cfg(test)]
mod cleanup;
#[cfg(test)]
mod comments;
#[cfg(test)]
mod device;
#[cfg(test)]
mod end_to_end;
#[cfg(test)]
mod forge;
#[cfg(test)]
mod jump;
#[cfg(test)]
mod local;
#[cfg(test)]
mod plan;
#[cfg(test)]
mod plugins;
#[cfg(test)]
mod queue;
#[cfg(test)]
mod remote;
#[cfg(test)]
mod review;
#[cfg(test)]
mod setup;
#[cfg(test)]
mod shortcuts;
#[cfg(test)]
mod table;
#[cfg(test)]
mod terminal;
#[cfg(test)]
mod waiting;
#[cfg(test)]
mod web;
