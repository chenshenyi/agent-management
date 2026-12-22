//! 命令列的端到端測試，一個主題一個檔。共用的 `run`、`json` 在 `end_to_end`。

#[cfg(test)]
mod comments;
#[cfg(test)]
mod end_to_end;
#[cfg(test)]
mod jump;
#[cfg(test)]
mod language;
#[cfg(test)]
mod market;
#[cfg(test)]
mod pueue;
#[cfg(test)]
mod remote;
#[cfg(test)]
mod scan;
#[cfg(test)]
mod setup;
#[cfg(test)]
mod terminal;
#[cfg(test)]
mod waiting;
#[cfg(test)]
mod web;
