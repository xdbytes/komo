//! 引擎内部并行工作线程的调度优先级继承。
//!
//! 建表（`film::model`、`film::direct_scan`）与高光恢复（`input_transform::highlights`）用
//! `std::thread::scope` 分片并行，调用方随后阻塞等待全部分片。Apple 平台上新建的
//! `std::thread` 一律落在 Default QoS：若调用方是更高 QoS 的线程（iOS 取景视频队列为
//! user-interactive、预热队列为 user-initiated），就成了“高优先级线程等低优先级线程”的
//! 优先级反转（Xcode 报 Hang Risk），系统繁忙时还会被低优先级调度拖慢。
//!
//! 做法：分片前记下调用方的 QoS，每个工作线程开头设成同一档。其他平台没有 QoS，是空操作。

/// 调用方线程的调度优先级快照。
#[derive(Clone, Copy)]
pub(crate) struct CallerQos {
    #[cfg(target_vendor = "apple")]
    class: libc::qos_class_t,
    #[cfg(target_vendor = "apple")]
    relative_priority: libc::c_int,
}

impl CallerQos {
    /// 记下当前线程的 QoS（在调用 `std::thread::scope` 之前、调用方线程上取）。
    pub(crate) fn current() -> Self {
        #[cfg(target_vendor = "apple")]
        {
            let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
            let mut relative_priority: libc::c_int = 0;
            // SAFETY: `pthread_self()` 恒为有效的当前线程；两个出参指向本栈上的有效变量。
            unsafe {
                libc::pthread_get_qos_class_np(
                    libc::pthread_self(),
                    &mut class,
                    &mut relative_priority,
                );
            }
            Self {
                class,
                relative_priority,
            }
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            Self {}
        }
    }

    /// 在工作线程开头调用：把本线程设成调用方的 QoS。
    pub(crate) fn apply(self) {
        #[cfg(target_vendor = "apple")]
        if self.class as u32 != libc::qos_class_t::QOS_CLASS_UNSPECIFIED as u32 {
            // SAFETY: 只修改当前线程自己的 QoS，参数取自 `pthread_get_qos_class_np` 的合法输出。
            unsafe {
                libc::pthread_set_qos_class_self_np(self.class, self.relative_priority);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CallerQos;

    /// 模拟 iOS 预热队列：调用方先设成 user-initiated，再分片，工作线程应同档。
    #[test]
    fn workers_inherit_caller_qos() {
        std::thread::scope(|outer| {
            outer
                .spawn(|| {
                    #[cfg(target_vendor = "apple")]
                    // SAFETY: 只修改当前测试线程自己的 QoS。
                    unsafe {
                        libc::pthread_set_qos_class_self_np(
                            libc::qos_class_t::QOS_CLASS_USER_INITIATED,
                            0,
                        );
                    }
                    let caller = CallerQos::current();
                    let inherited = std::thread::scope(|scope| {
                        scope
                            .spawn(move || {
                                caller.apply();
                                CallerQos::current()
                            })
                            .join()
                            .expect("工作线程没有 panic")
                    });
                    #[cfg(target_vendor = "apple")]
                    {
                        assert_eq!(
                            caller.class as u32,
                            libc::qos_class_t::QOS_CLASS_USER_INITIATED as u32
                        );
                        assert_eq!(inherited.class as u32, caller.class as u32);
                    }
                    let _ = inherited;
                })
                .join()
                .expect("调用方线程没有 panic");
        });
    }
}
