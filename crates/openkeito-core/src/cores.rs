//! The number of logical processors that this process may run on.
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
    }

    /// The logical processors of the affinity mask of the process, or `None`
    /// when the system does not say or the mask is zero.
    pub(super) fn processors() -> Option<usize> {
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
            return None;
        }
        // Both masks are zero when a thread of the process has been put in
        // another processor group than the primary one (Windows 11, Server
        // 2022), or when its threads are in several groups (Windows 10). Std
        // then counts the logical processors of the group of the calling
        // thread (`GetSystemInfo`), not those of every group, which the
        // process need not be allowed to run on.
        (process_mask != 0).then(|| process_mask.count_ones() as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::available_threads;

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
}
