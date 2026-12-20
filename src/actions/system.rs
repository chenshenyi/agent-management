//! 命令列讀一次系統效能。

use std::thread;
use std::time::{Duration, Instant};

use am_system::metrics;
use am_system::performance::{Sampler, Snapshot};

/// 速率要兩次讀值，命令列讀一次時中間隔多久
const GAP: Duration = Duration::from_secs(1);

fn record(sampler: &mut Sampler) -> Snapshot {
    sampler.record(metrics::read(), Instant::now())
}

pub fn measure() -> Snapshot {
    let mut sampler = Sampler::default();
    record(&mut sampler);
    thread::sleep(GAP);
    record(&mut sampler)
}
