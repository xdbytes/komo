//! 进程内存采样。macOS 用 phys_footprint（活动监视器“内存”一栏的值，含 GPU 驱动为本进程分配的内存）。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// 一个采样点。
#[derive(Clone, Copy, Debug)]
pub struct MemorySample {
    /// 距开始拖动的秒数。
    pub seconds: f64,
    /// 字节数；取不到时为 `None`。
    pub footprint: Option<u64>,
}

#[cfg(target_os = "macos")]
pub fn phys_footprint() -> Option<u64> {
    // SAFETY: rusage_info_v2 是纯数据结构体，全零是合法初值；proc_pid_rusage 按 flavor
    // 写入不超过该结构体大小的数据，指针在调用期间有效。
    unsafe {
        let mut info: libc::rusage_info_v2 = std::mem::zeroed();
        let status = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V2,
            (&mut info as *mut libc::rusage_info_v2).cast(),
        );
        (status == 0).then_some(info.ri_phys_footprint)
    }
}

#[cfg(not(target_os = "macos"))]
pub fn phys_footprint() -> Option<u64> {
    // Windows（PrivateUsage）和 Linux（smaps_rollup 的 Pss）留到在真机上测时再补。
    None
}

/// 后台线程按固定间隔采样，`stop` 时再补最后一个点。
pub struct MemorySampler {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Vec<MemorySample>>,
}

impl MemorySampler {
    pub fn start(interval: Duration, duration: Duration) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let expected = (duration.as_secs_f64() / interval.as_secs_f64()).ceil() as usize + 8;
        let thread = std::thread::Builder::new()
            .name("bench-memory".into())
            .spawn({
                let stop = stop.clone();
                move || {
                    let start = Instant::now();
                    let mut samples = Vec::with_capacity(expected);
                    let mut next = start;
                    while !stop.load(Ordering::Acquire) {
                        let now = Instant::now();
                        if now >= next {
                            samples.push(MemorySample {
                                seconds: now.duration_since(start).as_secs_f64(),
                                footprint: phys_footprint(),
                            });
                            next += interval;
                        }
                        std::thread::park_timeout(next.saturating_duration_since(Instant::now()));
                    }
                    samples.push(MemorySample {
                        seconds: start.elapsed().as_secs_f64(),
                        footprint: phys_footprint(),
                    });
                    samples
                }
            })
            .expect("启动内存采样线程失败");
        Self { stop, thread }
    }

    pub fn stop(self) -> Vec<MemorySample> {
        self.stop.store(true, Ordering::Release);
        self.thread.thread().unpark();
        self.thread.join().unwrap_or_default()
    }
}
