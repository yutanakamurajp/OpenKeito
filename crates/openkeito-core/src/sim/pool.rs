//! The threads that solve the parts of a divided circuit side by side.
//!
//! A time step takes microseconds, so the threads must take up their tasks
//! within a fraction of that: they wait for the next step in a loop (and
//! only go to sleep when none comes for a while), and a step hands them its
//! tasks by storing one number. The thread that runs the time loop takes
//! tasks as well, and goes on when all are done.
//!
//! The tasks of one call are independent of each other (the solver gives
//! each one memory that no other task touches), so which thread takes which
//! task, and how many threads there are, does not change any result.
//!
//! Without threads (WebAssembly) the tasks run one after the other.

#[cfg(not(target_arch = "wasm32"))]
mod threads {
    use std::sync::atomic::{
        AtomicBool, AtomicIsize, AtomicPtr, AtomicU64, AtomicUsize, Ordering::SeqCst,
    };
    use std::sync::Arc;
    use std::thread::{JoinHandle, Thread};
    use std::time::Duration;

    /// The tasks of one call: task `i` is `job(i)`.
    type Job<'a> = &'a (dyn Fn(usize) + Sync);

    /// Rounds of the waiting loop before a thread goes to sleep: some
    /// milliseconds (a round is one pause instruction, 10 to 40 ns), far
    /// more than the time between two steps of a run that uses the threads.
    const SPIN_ROUNDS: u32 = 200_000;

    /// A flag on a cache line of its own.
    #[repr(align(128))]
    struct Flag(AtomicBool);

    struct Shared {
        /// Points to the `Job` of the call being run. Read only by a thread
        /// that has claimed a task, which the call waits for.
        job: AtomicPtr<()>,
        /// Tasks of `run` not yet claimed: a thread that takes it from n > 0
        /// to n - 1 has claimed task n - 1; and the threads that claim them
        /// (those numbered below it).
        unclaimed: AtomicIsize,
        active: AtomicUsize,
        /// Tasks claimed or unclaimed that have not finished.
        pending: AtomicUsize,
        /// A task panicked.
        panicked: AtomicBool,
        stop: AtomicBool,
        /// The present call of `run_fixed`: its number (from 1) in the high
        /// 32 bits and the number of its tasks in the low ones, stored in one
        /// word so that a thread reads both of the same call; and the number
        /// of threads, the calling one included.
        call: AtomicU64,
        threads: AtomicUsize,
        /// Thread k sleeps (is parked) until a call with work for it.
        asleep: Vec<Flag>,
        /// Threads numbered from this on go to sleep at once when they have
        /// nothing to do (`Pool::keep`).
        kept: AtomicUsize,
    }

    impl Shared {
        /// Runs the tasks of a `run_fixed` call of `tasks` tasks that belong
        /// to thread `k`: k, k + T, k + 2T, ...
        fn work_fixed(&self, k: usize, tasks: usize) {
            let threads = self.threads.load(SeqCst).max(1);
            if k >= tasks {
                return;
            }
            // SAFETY: as in `work`: the call that stored `job` waits until
            // `pending` is 0, which this thread holds above 0 until its
            // tasks have finished.
            let job: Job = unsafe { *(self.job.load(SeqCst) as *const Job) };
            let mut done = 0;
            let mut i = k;
            while i < tasks {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(i)));
                if result.is_err() {
                    self.panicked.store(true, SeqCst);
                }
                done += 1;
                i += threads;
            }
            if done > 0 {
                self.pending.fetch_sub(done, SeqCst);
            }
        }

        /// Claims and runs tasks of `run` until none is left.
        fn work(&self) {
            while self.unclaimed.load(SeqCst) > 0 {
                let left = self.unclaimed.fetch_sub(1, SeqCst);
                if left <= 0 {
                    break;
                }
                // SAFETY: `job` was stored before `unclaimed` became
                // positive, and the call that stored it does not return
                // before `pending` is 0, which this task holds above 0 until
                // it has finished: the `Job` it points to is alive.
                let job: Job = unsafe { *(self.job.load(SeqCst) as *const Job) };
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    job((left - 1) as usize)
                }));
                if done.is_err() {
                    self.panicked.store(true, SeqCst);
                }
                self.pending.fetch_sub(1, SeqCst);
            }
        }

        /// Tasks of `run` that thread `k` may claim.
        fn claimable(&self, k: usize) -> bool {
            self.unclaimed.load(SeqCst) > 0 && k < self.active.load(SeqCst)
        }

        /// The loop of thread `k` of the pool.
        fn serve(&self, k: usize) {
            let mut idle = 0;
            // Calls are numbered from 1: a thread that starts after one
            // began takes its tasks. (A call that has a task for this thread
            // does not end before the thread has run it.)
            let mut seen = 0;
            while !self.stop.load(SeqCst) {
                let call = self.call.load(SeqCst);
                if call >> 32 != seen {
                    seen = call >> 32;
                    let tasks = (call & 0xffff_ffff) as usize;
                    if k < tasks {
                        self.work_fixed(k, tasks);
                        idle = 0;
                    }
                } else if self.claimable(k) {
                    self.work();
                    idle = 0;
                } else if idle < SPIN_ROUNDS && k < self.kept.load(SeqCst) {
                    idle += 1;
                    std::hint::spin_loop();
                } else {
                    // A call that has work for this thread and comes after
                    // the flag is set wakes it; one that came before is seen
                    // here.
                    self.asleep[k].0.store(true, SeqCst);
                    let fixed = self.call.load(SeqCst);
                    let mine = fixed >> 32 != seen && k < (fixed & 0xffff_ffff) as usize;
                    if !mine && !self.claimable(k) && !self.stop.load(SeqCst) {
                        std::thread::park_timeout(Duration::from_millis(50));
                    }
                    self.asleep[k].0.store(false, SeqCst);
                }
            }
        }
    }

    /// Threads that run the tasks of `run` together with the calling thread.
    pub struct Pool {
        shared: Arc<Shared>,
        workers: Vec<JoinHandle<()>>,
        /// The workers, to wake: thread k is `handles[k - 1]`.
        handles: Vec<Thread>,
    }

    impl Pool {
        /// A pool of `threads` threads, the calling one included. `None`
        /// when that is one thread, or when no thread could be started.
        pub fn new(threads: usize) -> Option<Pool> {
            if threads < 2 {
                return None;
            }
            let shared = Arc::new(Shared {
                job: AtomicPtr::new(std::ptr::null_mut()),
                unclaimed: AtomicIsize::new(0),
                active: AtomicUsize::new(0),
                pending: AtomicUsize::new(0),
                panicked: AtomicBool::new(false),
                stop: AtomicBool::new(false),
                call: AtomicU64::new(0),
                threads: AtomicUsize::new(1),
                asleep: (0..threads).map(|_| Flag(AtomicBool::new(false))).collect(),
                kept: AtomicUsize::new(threads),
            });
            let mut workers = Vec::with_capacity(threads - 1);
            for k in 1..threads {
                let shared = shared.clone();
                let spawned = std::thread::Builder::new()
                    .name(format!("openkeito-part-{k}"))
                    .spawn(move || shared.serve(k));
                match spawned {
                    Ok(handle) => workers.push(handle),
                    Err(_) => break,
                }
            }
            if workers.is_empty() {
                return None;
            }
            shared.threads.store(workers.len() + 1, SeqCst);
            let handles = workers.iter().map(|w| w.thread().clone()).collect();
            Some(Pool {
                shared,
                workers,
                handles,
            })
        }

        /// Number of threads, the calling one included.
        pub fn threads(&self) -> usize {
            self.workers.len() + 1
        }

        /// Lets threads 1 .. `n` - 1 wait for the next call in a loop; the
        /// others go to sleep as soon as they have nothing to do (a thread
        /// that waits in a loop slows the others down).
        pub fn keep(&self, n: usize) {
            if self.shared.kept.load(SeqCst) != n {
                self.shared.kept.store(n, SeqCst);
            }
        }

        /// Wakes the threads 1 .. `n` - 1 that sleep.
        fn wake(&self, n: usize) {
            for k in 1..n.min(self.threads()) {
                if self.shared.asleep[k].0.load(SeqCst) {
                    self.handles[k - 1].unpark();
                }
            }
        }

        /// Runs `job(0)` .. `job(tasks - 1)`, each once, on the threads of
        /// the pool and the calling thread, and returns when all are done.
        #[cfg(test)]
        pub fn run(&self, tasks: usize, job: Job) {
            self.run_on(self.threads(), tasks, job);
        }

        /// `run` on the first `threads` threads of the pool (the calling one
        /// included); the others stay out of the call.
        pub fn run_on(&self, threads: usize, tasks: usize, job: Job) {
            if tasks == 0 {
                return;
            }
            let s = &*self.shared;
            // No task of an earlier call is unclaimed or running: nothing
            // reads `job` now.
            s.job.store(&job as *const Job as *mut (), SeqCst);
            s.pending.store(tasks, SeqCst);
            s.active.store(threads, SeqCst);
            s.unclaimed.store(tasks as isize, SeqCst);
            self.wake(threads.min(tasks));
            s.work();
            while s.pending.load(SeqCst) > 0 {
                std::hint::spin_loop();
            }
            // Threads that looked for a task after the last one was claimed
            // left `unclaimed` below 0; the next call stores it anew.
            if s.panicked.swap(false, SeqCst) {
                panic!("a part of the circuit panicked while it was solved");
            }
        }

        /// Like `run`, with task i always on thread i mod T (the calling
        /// thread is 0, T is `threads`): a task of the same number keeps its
        /// data in the caches of one core from call to call. Threads numbered
        /// `tasks` and above stay out of the call.
        pub fn run_fixed(&self, tasks: usize, job: Job) {
            if tasks == 0 {
                return;
            }
            let s = &*self.shared;
            assert!(tasks < 1 << 32, "too many tasks");
            s.job.store(&job as *const Job as *mut (), SeqCst);
            s.pending.store(tasks, SeqCst);
            let number = (s.call.load(SeqCst) >> 32) + 1;
            s.call.store(number << 32 | tasks as u64, SeqCst);
            self.wake(tasks);
            s.work_fixed(0, tasks);
            while s.pending.load(SeqCst) > 0 {
                std::hint::spin_loop();
            }
            if s.panicked.swap(false, SeqCst) {
                panic!("a part of the circuit panicked while it was solved");
            }
        }
    }

    impl Drop for Pool {
        fn drop(&mut self) {
            self.shared.stop.store(true, SeqCst);
            for handle in &self.handles {
                handle.unpark();
            }
            for worker in self.workers.drain(..) {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) use threads::Pool;

/// Without threads there is no pool.
#[cfg(target_arch = "wasm32")]
pub(super) struct Pool;

#[cfg(target_arch = "wasm32")]
impl Pool {
    pub fn new(_threads: usize) -> Option<Pool> {
        None
    }

    pub fn threads(&self) -> usize {
        1
    }

    pub fn keep(&self, _threads: usize) {}

    pub fn run_on(&self, _threads: usize, tasks: usize, job: &(dyn Fn(usize) + Sync)) {
        (0..tasks).for_each(job);
    }

    pub fn run_fixed(&self, tasks: usize, job: &(dyn Fn(usize) + Sync)) {
        (0..tasks).for_each(job);
    }
}

/// Number of threads the machine offers to this process.
pub(super) fn available_threads() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    use super::Pool;

    #[test]
    fn every_task_runs_once_whatever_the_number_of_threads() {
        for threads in [2, 3, 8] {
            let pool = Pool::new(threads).expect("threads start");
            assert_eq!(pool.threads(), threads);
            for tasks in [1, 2, 7, 64] {
                // Each task has memory of its own, as the parts of a
                // circuit have.
                let cells: Vec<Mutex<u64>> = (0..tasks).map(|_| Mutex::new(0)).collect();
                let calls = AtomicU64::new(0);
                for round in 0..200 {
                    pool.run(tasks, &|i| {
                        *cells[i].lock().unwrap() += i as u64 + round;
                        calls.fetch_add(1, Ordering::Relaxed);
                    });
                }
                assert_eq!(calls.load(Ordering::Relaxed), 200 * tasks as u64);
                for (i, cell) in cells.iter().enumerate() {
                    let expected: u64 = (0..200).map(|round| i as u64 + round).sum();
                    assert_eq!(*cell.lock().unwrap(), expected);
                }
            }
        }
    }

    #[test]
    fn fixed_tasks_run_once_on_their_thread() {
        for threads in [2, 3, 8] {
            let pool = Pool::new(threads).expect("threads start");
            for tasks in [1, 2, 7, 64] {
                let seen: Vec<Mutex<Option<std::thread::ThreadId>>> =
                    (0..tasks).map(|_| Mutex::new(None)).collect();
                let calls = AtomicU64::new(0);
                for _ in 0..50 {
                    pool.run_fixed(tasks, &|i| {
                        let me = std::thread::current().id();
                        let mut s = seen[i].lock().unwrap();
                        assert!(s.is_none_or(|t| t == me), "task {i} moved");
                        *s = Some(me);
                        calls.fetch_add(1, Ordering::Relaxed);
                    });
                    // Calls of both kinds mix.
                    pool.run(tasks, &|_| {});
                }
                assert_eq!(calls.load(Ordering::Relaxed), 50 * tasks as u64);
            }
        }
    }

    #[test]
    fn threads_that_went_to_sleep_take_up_tasks_again() {
        let pool = Pool::new(3).expect("threads start");
        let calls = AtomicU64::new(0);
        pool.run(5, &|_| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        // Longer than the waiting loop.
        std::thread::sleep(std::time::Duration::from_millis(300));
        pool.run(5, &|_| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 10);
    }

    #[test]
    fn calls_on_fewer_threads_leave_the_others_out() {
        let pool = Pool::new(4).expect("threads start");
        for round in 0..3 {
            let seen: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
            for _ in 0..100 {
                pool.run_on(2, 16, &|_| {
                    let me = std::thread::current().id();
                    let mut s = seen.lock().unwrap();
                    if !s.contains(&me) {
                        s.push(me);
                    }
                });
            }
            assert!(seen.lock().unwrap().len() <= 2);
            if round == 1 {
                // Longer than the waiting loop: the threads left out sleep,
                // and all wake for a call that needs them.
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            let calls = AtomicU64::new(0);
            pool.run_fixed(4, &|_| {
                calls.fetch_add(1, Ordering::Relaxed);
            });
            assert_eq!(calls.load(Ordering::Relaxed), 4);
        }
    }

    #[test]
    fn a_task_that_panics_ends_the_call_with_a_panic() {
        let pool = Pool::new(2).expect("threads start");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.run(4, &|i| assert!(i != 2, "task 2 fails"));
        }));
        assert!(result.is_err());
        // The pool is still usable.
        let calls = AtomicU64::new(0);
        pool.run(4, &|_| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 4);
    }
}
