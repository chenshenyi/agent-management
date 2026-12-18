//! 系統效能與活動監視器；視窗與命令列都呼叫這裡。

use std::thread;
use std::time::{Duration, Instant};

use crate::model::performance::{Sampler, Snapshot};
use crate::system::problem::{Outcome, Problem};
use crate::system::{metrics, paths};

/// 速率要兩次讀值，命令列讀一次時中間隔多久
const GAP: Duration = Duration::from_secs(1);

pub fn record(sampler: &mut Sampler) -> Snapshot {
    sampler.record(metrics::read(), Instant::now())
}

pub fn measure() -> Snapshot {
    let mut sampler = Sampler::default();
    record(&mut sampler);
    thread::sleep(GAP);
    record(&mut sampler)
}

pub fn open_activity_monitor() -> Outcome {
    let status = paths::command("open")
        .args(["-a", "Activity Monitor"])
        .status()
        .map_err(|error| Problem::Fatal(format!("執行 open 失敗：{error}")))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal("打不開活動監視器".to_owned())) }
}
