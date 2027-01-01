//! The number of logical processors that this process may run on, and on
//! Windows a way for a thread to keep off one of them.
//!
//! `std::thread::available_parallelism` counts them on Linux from the
//! affinity of the process (`sched_getaffinity`) and the CPU limit of its
//! cgroup, but on Windows it counts every logical processor of the processor
//! group and does not look at the affinity mask of the process (as
//! `start /affinity` sets it). Threads beyond the processors of the mask
//! only take turns on them: on a mask of the 8 P cores of a machine with 24
//! logical processors, 24 threads solved a step of a ring of 100 lines in
//! 37 µs and 8 threads in 25 µs. On Windows the mask is therefore read here.
//!
//! A processor group holds at most 64 logical processors. On a machine with
//! more, the mask of the process is that of its primary group (Windows 11 and
//! Server 2022, also when its threads may run in other groups), or zero when
//! a thread has been put outside that group explicitly (and on Windows 10
//! when the threads are in several groups); then the count is that of the
//! group of the calling thread, as std gives it. So the count stays at 64 or
//! fewer, as with std.

/// Number of threads that the machine offers to this process: on Windows the
/// logical processors of the affinity mask of the process (of its primary
/// processor group; when the mask is zero, those of the group of the calling
/// thread), elsewhere `std::thread::available_parallelism` (on Linux the
/// affinity and the CPU limit of the cgroup; macOS has no affinity masks of
/// processes, and std counts every logical processor there); at least 1.
/// Without threads (WebAssembly), 1.
pub fn available_threads() -> usize {
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        #[cfg(all(windows, not(miri)))]
        if let Some(n) = windows::processors() {
            return n.max(1);
        }
        std::thread::available_parallelism().map_or(1, |n| n.get())
    }
}

/// The logical processor that the calling thread runs on (its number within
/// its processor group), for [`keep_off_processor`]: `None` where that does
/// nothing (everywhere but on Windows).
#[doc(hidden)]
#[inline]
pub fn current_processor() -> Option<u32> {
    #[cfg(all(windows, not(miri)))]
    {
        Some(windows::current_processor())
    }
    #[cfg(not(all(windows, not(miri))))]
    {
        None
    }
}

/// Lets the calling thread run on all processors of the affinity mask of the
/// process but `processor` (a number that no processor has takes none away).
/// Returns the mask that the thread had before; `None` when no processor is
/// left, or the system does not do it, and then nothing has changed. Windows
/// can wake a thread on the processor of the one that wakes it, in its place,
/// also with others idle (#366). The CPU Sets of the process or the thread,
/// which are only a preference, are not looked at.
#[doc(hidden)]
pub fn keep_off_processor(processor: u32) -> Option<usize> {
    #[cfg(all(windows, not(miri)))]
    {
        windows::keep_off(processor)
    }
    #[cfg(not(all(windows, not(miri))))]
    {
        let _ = processor;
        None
    }
}

#[cfg(all(windows, not(miri)))]
mod windows {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessAffinityMask(
            process: *mut c_void,
            process_mask: *mut usize,
            system_mask: *mut usize,
        ) -> i32;
        fn GetCurrentProcessorNumber() -> u32;
        fn GetCurrentThread() -> *mut c_void;
        fn SetThreadAffinityMask(thread: *mut c_void, mask: usize) -> usize;
    }

    #[inline]
    pub(super) fn current_processor() -> u32 {
        // SAFETY: takes nothing and returns a number.
        unsafe { GetCurrentProcessorNumber() }
    }

    pub(super) fn keep_off(processor: u32) -> Option<usize> {
        let others = process_mask() & !1usize.checked_shl(processor).unwrap_or(0);
        if others == 0 {
            return None;
        }
        // SAFETY: `GetCurrentThread` takes nothing and returns a pseudo
        // handle of the calling thread, valid without being closed;
        // `SetThreadAffinityMask` reads that handle and a number, and
        // returns the mask of before, or zero when it has changed nothing.
        let before = unsafe { SetThreadAffinityMask(GetCurrentThread(), others) };
        (before != 0).then_some(before)
    }

    /// The affinity mask of the process; zero also when the system does not
    /// say.
    pub(super) fn process_mask() -> usize {
        let mut process_mask = 0usize;
        let mut system_mask = 0usize;
        // SAFETY: `GetCurrentProcess` takes nothing and returns a pseudo
        // handle of this process, valid without being closed;
        // `GetProcessAffinityMask` reads that handle and writes one `usize`
        // (DWORD_PTR) through each pointer, both to locals that outlive the
        // call.
        let ok = unsafe {
            GetProcessAffinityMask(GetCurrentProcess(), &mut process_mask, &mut system_mask)
        };
        if ok == 0 {
            return 0;
        }
        process_mask
    }

    /// The logical processors of the affinity mask of the process, or `None`
    /// when the system does not say or the mask is zero.
    pub(super) fn processors() -> Option<usize> {
        // Both masks are zero when a thread of the process has been put in
        // another processor group than the primary one (Windows 11, Server
        // 2022), or when its threads are in several groups (Windows 10). Std
        // then counts the logical processors of the group of the calling
        // thread (`GetSystemInfo`), not those of every group, which the
        // process need not be allowed to run on.
        let mask = process_mask();
        (mask != 0).then(|| mask.count_ones() as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::{available_threads, current_processor, keep_off_processor};

    #[test]
    fn at_least_one_and_no_more_than_the_machine_has() {
        let n = available_threads();
        assert!(n >= 1);
        // Never more than std counts on one processor group (64 at most per
        // group on Windows; std counts the whole machine elsewhere).
        let std = std::thread::available_parallelism().map_or(1, |n| n.get());
        if cfg!(windows) && std < 64 {
            assert!(n <= std, "{n} > {std}");
        }
    }

    /// A thread of its own goes from processor to processor, each time off
    /// the one that it is on, and does not come back to it.
    #[test]
    fn a_thread_keeps_off_the_processor_it_is_told() {
        std::thread::spawn(|| {
            for _ in 0..20 {
                let Some(here) = current_processor() else {
                    assert_eq!(keep_off_processor(0), None);
                    return;
                };
                let left = processors_but(here);
                let before = keep_off_processor(here);
                assert_eq!(before.is_some(), left != 0);
                if left == 0 {
                    return;
                }
                for _ in 0..50 {
                    assert_ne!(current_processor(), Some(here));
                    std::thread::yield_now();
                }
                // A number that no processor has takes none away, and the
                // mask of before comes back.
                assert_eq!(keep_off_processor(u32::MAX), Some(left));
                assert_eq!(keep_off_processor(u32::MAX), Some(processors_but(u32::MAX)));
            }
        })
        .join()
        .unwrap();
    }

    /// The mask of the process without `processor`; zero where the system does
    /// not say it.
    fn processors_but(processor: u32) -> usize {
        #[cfg(all(windows, not(miri)))]
        {
            super::windows::process_mask() & !1usize.checked_shl(processor).unwrap_or(0)
        }
        #[cfg(not(all(windows, not(miri))))]
        {
            let _ = processor;
            0
        }
    }
}
