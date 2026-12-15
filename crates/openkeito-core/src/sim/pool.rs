//! The threads that solve the parts of a divided circuit side by side.
//!
//! A time step takes microseconds, so the threads must take up their tasks
//! within a fraction of that: they wait for the next step in a loop (and
//! only go to sleep when none comes for a while), and a step hands them its
//! tasks by storing one number. The thread that runs the time loop takes
//! tasks as well, and goes on when all are done.
//!
//! Waiting in a loop presumes a processor for each thread. With fewer (an
//! affinity mask of one core, other programs, several runs on threads at
//! once), a waiting thread would keep the processor that the thread it
//! waits for needs, until the system takes it away: milliseconds per call.
//! Once the time loop has waited some hundred microseconds for one call,
//! the waiting loops of the pool give their processor to another thread
//! every microsecond or so, for the life of the pool.
//!
//! The tasks of one call are independent of each other (the solver gives
//! each one memory that no other task touches), so which thread takes which
//! task, and how many threads there are, does not change any result.
//!
//! Without threads (WebAssembly) the tasks run one after the other.

#[cfg(not(target_arch = "wasm32"))]
mod threads {
    use std::any::Any;
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::{
        AtomicBool, AtomicIsize, AtomicPtr, AtomicU64, AtomicUsize, Ordering::SeqCst,
    };
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::{JoinHandle, Thread};
    use std::time::Duration;

    /// The tasks of one call: task `i` is `job(i)`.
    type Job<'a> = &'a (dyn Fn(usize) + Sync);

    /// What a task that panicked left (`std::panic::catch_unwind`).
    type Payload = Box<dyn Any + Send + 'static>;

    /// Bits of `Shared::call` that hold the number of tasks of a
    /// `run_fixed` call; the number of the call is in the bits above them.
    const TASK_BITS: u32 = 32;
    const TASK_MASK: u64 = (1 << TASK_BITS) - 1;
    /// The numbers of `run_fixed` calls go round modulo 2^32.
    const NUMBER_MASK: u64 = u64::MAX >> TASK_BITS;

    /// The most tasks of one call: their number fits in the low bits of
    /// `Shared::call` (`run_fixed`), and in `Shared::unclaimed`, an `isize`
    /// (`run_on`), on every target.
    pub const MAX_TASKS: usize = if (u32::MAX as u64) < (isize::MAX as u64) {
        u32::MAX as usize
    } else {
        isize::MAX as usize
    };
    const _: () = assert!(MAX_TASKS as u64 <= TASK_MASK);
    const _: () = assert!(MAX_TASKS as u64 <= isize::MAX as u64);

    /// Rounds of the waiting loop before a thread goes to sleep: some
    /// milliseconds (a round is one pause instruction, 10 to 40 ns), far
    /// more than the time between two steps of a run that uses the threads.
    const SPIN_ROUNDS: u32 = 200_000;

    /// Rounds of a waiting loop between two offers of its processor to
    /// another thread (`Shared::offer`) in a crowded pool (`Shared::crowded`):
    /// about a microsecond.
    const YIELD_ROUNDS: u32 = 64;

    /// Rounds that the thread of the time loop waits for the tasks of one
    /// call before it takes the pool to be crowded: some hundred
    /// microseconds, longer than it waits with a processor for each thread
    /// unless the tasks are that long.
    const CROWDED_ROUNDS: u32 = 1 << 15;

    /// A flag on a cache line of its own.
    #[repr(align(128))]
    struct Flag(AtomicBool);

    /// What the threads of a pool share.
    ///
    /// Between calls (when no `Call` exists) `job` is null, `pending` is 0,
    /// `unclaimed` is 0 or below, `panicked` is false and `payload` is
    /// `None`. A call (`Pool::run_on`, `Pool::run_fixed`, both `&mut self`,
    /// so never two at once on one pool, nor one inside another) stores
    /// `job` and `pending` first, and gives the tasks out after that; it
    /// waits until `pending` is 0 again before `job` is cleared and the
    /// call returns, also when it unwinds (`Call`).
    struct Shared {
        /// Points to the `Job` of the present call; null between calls. Read
        /// only by a thread that holds a task of the call that counts in
        /// `pending` (`Shared::job`).
        job: AtomicPtr<()>,
        /// Tasks of `run_on` not yet claimed: a thread that takes it from a
        /// positive n to n - 1 has claimed task n - 1; and the threads that
        /// claim them (those numbered below it).
        unclaimed: AtomicIsize,
        active: AtomicUsize,
        /// Tasks of the present call that have not finished, claimed or not.
        pending: AtomicUsize,
        /// A task of the present call panicked: `payload` holds what the
        /// first one left.
        panicked: AtomicBool,
        /// What the first task of the present call that panicked left, to
        /// resume once the call is over. Locked only when a task panics, and
        /// by the call when `panicked` is set.
        payload: Mutex<Option<Payload>>,
        stop: AtomicBool,
        /// The present call of `run_fixed`: its number (from 1, modulo 2^32)
        /// in the high 32 bits and the number of its tasks in the low ones,
        /// stored in one word so that a thread reads both of the same call;
        /// and the number of threads, the calling one included.
        call: AtomicU64,
        threads: AtomicUsize,
        /// Thread k sleeps (is parked) until a call with work for it.
        asleep: Vec<Flag>,
        /// Threads numbered from this on go to sleep at once when they have
        /// nothing to do (`Pool::keep`).
        kept: AtomicUsize,
        /// The threads seem to be more than the processors that run them:
        /// the thread of the time loop has waited `CROWDED_ROUNDS` rounds
        /// for one call. From then on, for the life of the pool, every
        /// waiting loop offers its processor every `YIELD_ROUNDS` rounds.
        /// Tasks that long, or a thread that starts or wakes up late, set it
        /// too, with a processor for each thread; the offers then return at
        /// once.
        crowded: AtomicBool,
        /// Offers (`Shared::offer`) made by the thread of the time loop
        /// waiting for a call, and by the other threads waiting for one.
        #[cfg(test)]
        offers: [AtomicU64; 2],
    }

    impl Shared {
        /// The `Job` of the present call.
        ///
        /// # Safety
        ///
        /// The calling thread holds a task of the present call that counts
        /// in `pending`, and uses the `Job` only until it takes that task out
        /// of `pending`.
        #[inline(always)]
        unsafe fn job(&self) -> Job<'_> {
            let job = self.job.load(SeqCst) as *const Job;
            debug_assert!(!job.is_null(), "a task outside of a call");
            // SAFETY: the call stored `job`, a pointer to its `Job`, before
            // it gave out any task, and does not clear it nor return (its
            // `Job` lives until it returns) before `pending` is 0, which the
            // task the caller holds keeps above 0 (the contract of this
            // function). `Job` is a shared reference to a `Sync` closure, so
            // copying it out and calling it from this thread is allowed.
            unsafe { *job }
        }

        /// Runs task `i` of `job`; a panic is caught and kept for the call.
        #[inline(always)]
        fn task(&self, job: Job, i: usize) {
            if let Err(payload) = std::panic::catch_unwind(AssertUnwindSafe(|| job(i))) {
                self.keep_panic(payload);
            }
        }

        /// Keeps what the first task of the call that panicked left; drops
        /// what later ones left.
        #[cold]
        #[inline(never)]
        fn keep_panic(&self, payload: Payload) {
            let mut kept = self.payload.lock().unwrap_or_else(PoisonError::into_inner);
            if kept.is_none() {
                *kept = Some(payload);
                drop(kept);
            } else {
                drop(kept);
                // A payload whose drop panics is leaked: this thread goes on
                // and the call ends.
                let dropped = std::panic::catch_unwind(AssertUnwindSafe(|| drop(payload)));
                if let Err(again) = dropped {
                    std::mem::forget(again);
                }
            }
            self.panicked.store(true, SeqCst);
        }

        /// Runs the tasks of a `run_fixed` call of `tasks` tasks that belong
        /// to thread `k`: k, k + T, k + 2T, ...
        fn work_fixed(&self, k: usize, tasks: usize) {
            if k >= tasks {
                return;
            }
            let threads = self.threads.load(SeqCst).max(1);
            // SAFETY: tasks k, k + T, ... of the call belong to this thread
            // alone (k < `tasks`: there is at least one), count in `pending`
            // until the `fetch_sub` below, and `job` is not used after it.
            let job = unsafe { self.job() };
            let mut done = 0;
            let mut i = k;
            while i < tasks {
                self.task(job, i);
                done += 1;
                i += threads;
            }
            self.pending.fetch_sub(done, SeqCst);
        }

        /// Claims and runs tasks of `run_on` until none is left.
        fn work(&self) {
            while self.unclaimed.load(SeqCst) > 0 {
                let left = self.unclaimed.fetch_sub(1, SeqCst);
                if left <= 0 {
                    break;
                }
                // SAFETY: taking `unclaimed` from `left` > 0 claimed task
                // `left` - 1 of the present call (`unclaimed` becomes
                // positive only after `job` and `pending` are stored), which
                // counts in `pending` until the `fetch_sub` below, after the
                // last use of `job`.
                let job = unsafe { self.job() };
                // 0 <= left - 1 < MAX_TASKS: the conversion is exact.
                self.task(job, (left - 1) as usize);
                self.pending.fetch_sub(1, SeqCst);
            }
        }

        /// Offers the processor of this thread to another thread that is
        /// ready to run on it (`std::thread::yield_now`). With nothing else
        /// ready it returns at once (some 50 ns), but a step of a run on
        /// threads took 1 to 2 % longer when every waiting loop called it:
        /// only a crowded pool calls it. Out of line, so that the waiting
        /// loops stay short.
        #[cold]
        #[inline(never)]
        fn offer(&self, _waiting_for_call: bool) {
            #[cfg(test)]
            self.offers[usize::from(_waiting_for_call)].fetch_add(1, SeqCst);
            std::thread::yield_now();
        }

        /// Whether the pool is crowded, the thread of the time loop having
        /// waited `round` rounds for the present call.
        #[inline(always)]
        fn crowded(&self, round: u32) -> bool {
            if self.crowded.load(SeqCst) {
                return true;
            }
            if round < CROWDED_ROUNDS {
                return false;
            }
            self.crowded.store(true, SeqCst);
            true
        }

        /// Tasks of `run_on` that thread `k` may claim.
        fn claimable(&self, k: usize) -> bool {
            self.unclaimed.load(SeqCst) > 0 && k < self.active.load(SeqCst)
        }

        /// The loop of thread `k` of the pool.
        fn serve(&self, k: usize) {
            let mut idle = 0;
            // Calls are numbered from 1: a thread that starts after one
            // began takes its tasks. A call that has a task for this thread
            // does not end before the thread has run it, so a thread that
            // has not seen a call has no task in the calls that ended since
            // it last looked. (Only after missing exactly 2^32 calls would
            // it take a new call for one it saw: the call would then wait
            // for ever, but no `job` would be read.)
            let mut seen = 0;
            while !self.stop.load(SeqCst) {
                let call = self.call.load(SeqCst);
                if call >> TASK_BITS != seen {
                    seen = call >> TASK_BITS;
                    let tasks = (call & TASK_MASK) as usize;
                    if k < tasks {
                        self.work_fixed(k, tasks);
                        idle = 0;
                    }
                } else if self.claimable(k) {
                    self.work();
                    idle = 0;
                } else if idle < SPIN_ROUNDS && k < self.kept.load(SeqCst) {
                    idle += 1;
                    if idle % YIELD_ROUNDS == 0 && self.crowded.load(SeqCst) {
                        self.offer(true);
                    } else {
                        std::hint::spin_loop();
                    }
                } else {
                    // A call that has work for this thread and comes after
                    // the flag is set wakes it; one that came before is seen
                    // here.
                    self.asleep[k].0.store(true, SeqCst);
                    let fixed = self.call.load(SeqCst);
                    let mine = fixed >> TASK_BITS != seen && k < (fixed & TASK_MASK) as usize;
                    if !mine && !self.claimable(k) && !self.stop.load(SeqCst) {
                        std::thread::park_timeout(Duration::from_millis(50));
                    }
                    self.asleep[k].0.store(false, SeqCst);
                }
            }
        }
    }

    /// One call of the pool, from the store of its `job` on. It borrows the
    /// `Job`, which therefore outlives it; `finish` and, when the calling
    /// thread unwinds before that, its drop wait until no task of the call
    /// is pending and then clear `job`: no thread reads the `Job` after the
    /// call.
    struct Call<'a> {
        shared: &'a Shared,
    }

    impl<'a> Call<'a> {
        /// Starts a call of `tasks` tasks of `job` (more than 0, at most
        /// `MAX_TASKS`); the caller gives them out after this.
        fn start(shared: &'a Shared, job: &'a Job<'_>, tasks: usize) -> Call<'a> {
            debug_assert!((1..=MAX_TASKS).contains(&tasks));
            debug_assert!(shared.job.load(SeqCst).is_null(), "a call in a call");
            debug_assert_eq!(shared.pending.load(SeqCst), 0);
            debug_assert!(shared.unclaimed.load(SeqCst) <= 0);
            debug_assert!(!shared.panicked.load(SeqCst));
            shared.job.store(job as *const Job as *mut (), SeqCst);
            shared.pending.store(tasks, SeqCst);
            Call { shared }
        }

        /// Waits until every task has finished and clears `job`.
        #[inline(always)]
        fn wait(&self) {
            let s = self.shared;
            let mut round = 0u32;
            while s.pending.load(SeqCst) > 0 {
                // After 2^32 rounds it starts again from 0, the pool being
                // crowded since round 2^15.
                round = round.wrapping_add(1);
                if round % YIELD_ROUNDS == 0 && s.crowded(round) {
                    s.offer(false);
                } else {
                    std::hint::spin_loop();
                }
            }
            // Every task has finished, so every one was claimed: threads
            // that looked for a task after the last one was claimed left
            // `unclaimed` below 0; the next call stores it anew.
            debug_assert!(s.unclaimed.load(SeqCst) <= 0);
            s.job.store(std::ptr::null_mut(), SeqCst);
        }

        /// Ends the call when all its tasks are done; resumes the panic of
        /// the first task that panicked.
        #[inline(always)]
        fn finish(self) {
            self.wait();
            let s = self.shared;
            std::mem::forget(self);
            if s.panicked.load(SeqCst) {
                resume(s);
            }
            debug_assert!(s.job.load(SeqCst).is_null());
            debug_assert_eq!(s.pending.load(SeqCst), 0);
        }
    }

    impl Drop for Call<'_> {
        /// Only when the calling thread unwinds before `finish`.
        fn drop(&mut self) {
            self.wait();
            let s = self.shared;
            // That unwinding goes on: what a task left is not resumed (it is
            // leaked, as its drop might panic too), and the pool is clean
            // for the next call.
            if s.panicked.swap(false, SeqCst) {
                let mut kept = s.payload.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(payload) = kept.take() {
                    std::mem::forget(payload);
                }
            }
        }
    }

    /// Resumes the panic of the call that has just ended, with what its
    /// first panicking task left.
    #[cold]
    #[inline(never)]
    fn resume(s: &Shared) -> ! {
        s.panicked.store(false, SeqCst);
        let payload = s
            .payload
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        debug_assert!(payload.is_some());
        std::panic::resume_unwind(
            payload
                .unwrap_or_else(|| Box::new("a part of the circuit panicked while it was solved")),
        )
    }

    /// Threads that run the tasks of a call together with the calling
    /// thread. The calls take `&mut self`: two calls on one pool cannot
    /// overlap, nor can a task call the pool that runs it.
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
                payload: Mutex::new(None),
                stop: AtomicBool::new(false),
                call: AtomicU64::new(0),
                threads: AtomicUsize::new(1),
                asleep: (0..threads).map(|_| Flag(AtomicBool::new(false))).collect(),
                kept: AtomicUsize::new(threads),
                crowded: AtomicBool::new(false),
                #[cfg(test)]
                offers: [AtomicU64::new(0), AtomicU64::new(0)],
            });
            let mut workers = Vec::with_capacity(threads - 1);
            for k in 1..threads {
                let shared = shared.clone();
                let builder = std::thread::Builder::new().name(format!("openkeito-part-{k}"));
                #[cfg(test)]
                let spawned = match super::tests::refused(k) {
                    Some(e) => Err(e),
                    None => builder.spawn(move || shared.serve(k)),
                };
                #[cfg(not(test))]
                let spawned = builder.spawn(move || shared.serve(k));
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
        pub fn run(&mut self, tasks: usize, job: Job) {
            self.run_on(self.threads(), tasks, job);
        }

        /// `run` on the first `threads` threads of the pool (the calling one
        /// included); the others stay out of the call.
        ///
        /// When tasks panic, the call ends when all have finished, and then
        /// panics with what the first of them left (`resume_unwind`).
        ///
        /// # Panics
        ///
        /// When `tasks` is above `MAX_TASKS`, or a task panics.
        pub fn run_on(&mut self, threads: usize, tasks: usize, job: Job) {
            if tasks == 0 {
                return;
            }
            assert!(tasks <= MAX_TASKS, "too many tasks");
            let s = &*self.shared;
            let call = Call::start(s, &job, tasks);
            s.active.store(threads, SeqCst);
            // Exact: tasks <= MAX_TASKS <= isize::MAX.
            s.unclaimed.store(tasks as isize, SeqCst);
            self.wake(threads.min(tasks));
            s.work();
            call.finish();
        }

        /// Like `run`, with task i always on thread i mod T (the calling
        /// thread is 0, T is `threads`): a task of the same number keeps its
        /// data in the caches of one core from call to call. Threads numbered
        /// `tasks` and above stay out of the call. Panics as `run_on`.
        pub fn run_fixed(&mut self, tasks: usize, job: Job) {
            if tasks == 0 {
                return;
            }
            assert!(tasks <= MAX_TASKS, "too many tasks");
            let s = &*self.shared;
            let call = Call::start(s, &job, tasks);
            let number = ((s.call.load(SeqCst) >> TASK_BITS) + 1) & NUMBER_MASK;
            // Exact: tasks <= MAX_TASKS <= TASK_MASK.
            s.call.store(number << TASK_BITS | tasks as u64, SeqCst);
            self.wake(tasks);
            s.work_fixed(0, tasks);
            call.finish();
        }

        /// Whether the pool is crowded, the offers made by the thread of the
        /// time loop and those made by the other threads, read from any
        /// thread (also from a task of a call).
        #[cfg(test)]
        pub fn crowding(&self) -> impl Fn() -> (bool, u64, u64) + Sync {
            let s = self.shared.clone();
            move || {
                (
                    s.crowded.load(SeqCst),
                    s.offers[0].load(SeqCst),
                    s.offers[1].load(SeqCst),
                )
            }
        }

        /// Whether no call runs and none left anything behind.
        #[cfg(test)]
        pub fn is_idle(&self) -> bool {
            let s = &*self.shared;
            s.job.load(SeqCst).is_null()
                && s.pending.load(SeqCst) == 0
                && s.unclaimed.load(SeqCst) <= 0
                && !s.panicked.load(SeqCst)
                && s.payload.lock().unwrap().is_none()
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

    pub fn run_on(&mut self, _threads: usize, tasks: usize, job: &(dyn Fn(usize) + Sync)) {
        (0..tasks).for_each(job);
    }

    pub fn run_fixed(&mut self, tasks: usize, job: &(dyn Fn(usize) + Sync)) {
        (0..tasks).for_each(job);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    use super::threads::MAX_TASKS;
    use super::Pool;

    thread_local! {
        /// `Pool::new` on this thread is refused the threads from this one
        /// on (1: all), as when the system starts no more threads.
        static REFUSED_FROM: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    }

    /// The error of thread `k` of a pool when `REFUSED_FROM` refuses it.
    pub(super) fn refused(k: usize) -> Option<std::io::Error> {
        (k >= REFUSED_FROM.with(std::cell::Cell::get))
            .then(|| std::io::Error::other("injected failure"))
    }

    #[test]
    fn threads_that_cannot_start_leave_a_smaller_pool_or_none() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                REFUSED_FROM.with(|r| r.set(usize::MAX));
            }
        }
        let _reset = Reset;
        // Threads 2 and 3 refused: the pool works on the two it has.
        REFUSED_FROM.with(|r| r.set(2));
        let mut pool = Pool::new(4).expect("one thread starts");
        assert_eq!(pool.threads(), 2);
        let calls = AtomicU64::new(0);
        pool.run(7, &|_| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 7);
        drop(pool);
        // Every thread refused: no pool, and the caller runs alone.
        REFUSED_FROM.with(|r| r.set(1));
        assert!(Pool::new(4).is_none());
        assert!(Pool::new(2).is_none());
    }

    #[test]
    fn every_task_runs_once_whatever_the_number_of_threads() {
        for threads in [2, 3, 8] {
            let mut pool = Pool::new(threads).expect("threads start");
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
            let mut pool = Pool::new(threads).expect("threads start");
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
        let mut pool = Pool::new(3).expect("threads start");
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
        let mut pool = Pool::new(4).expect("threads start");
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
    fn calls_borrow_the_pool_mutably() {
        // Every call takes `&mut Pool`, so the borrow checker refuses two
        // calls on one pool at once and a task that calls the pool that
        // runs it. These coercions compile only with such receivers.
        type Job<'a> = &'a (dyn Fn(usize) + Sync);
        let _: fn(&mut Pool, usize, Job) = Pool::run;
        let _: fn(&mut Pool, usize, usize, Job) = Pool::run_on;
        let _: fn(&mut Pool, usize, Job) = Pool::run_fixed;
    }

    #[test]
    fn the_number_of_tasks_fits_the_shared_words() {
        assert!(MAX_TASKS as u64 <= u32::MAX as u64);
        assert!(MAX_TASKS as u64 <= isize::MAX as u64);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(MAX_TASKS, u32::MAX as usize);
        let mut pool = Pool::new(2).expect("threads start");
        for fixed in [false, true] {
            let result = catch_unwind(AssertUnwindSafe(|| {
                if fixed {
                    pool.run_fixed(MAX_TASKS + 1, &|_| {});
                } else {
                    pool.run(MAX_TASKS + 1, &|_| {});
                }
            }));
            let payload = result.expect_err("too many tasks");
            assert_eq!(payload.downcast_ref::<&str>(), Some(&"too many tasks"));
            assert!(pool.is_idle());
        }
    }

    #[test]
    fn a_task_that_panics_ends_the_call_with_its_panic() {
        let mut pool = Pool::new(2).expect("threads start");
        let result = catch_unwind(AssertUnwindSafe(|| {
            pool.run(4, &|i| assert!(i != 2, "task {i} fails"));
        }));
        // What the task panicked with, not a panic of the pool.
        let payload = result.expect_err("the call panics");
        assert_eq!(
            payload.downcast_ref::<String>().map(String::as_str),
            Some("task 2 fails")
        );
        assert!(pool.is_idle());
        // The pool is still usable.
        let calls = AtomicU64::new(0);
        pool.run(4, &|_| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 4);
        assert!(pool.is_idle());
    }

    /// A payload of a type of its own.
    #[derive(Debug, PartialEq)]
    struct Boom(usize);

    #[test]
    fn a_panic_ends_the_call_once_every_other_task_has_finished() {
        for threads in [2, 4] {
            let mut pool = Pool::new(threads).expect("threads start");
            for fixed in [false, true] {
                // Task 0 of `run_fixed` runs on the calling thread.
                for failing in [0, 1, 5] {
                    let finished = AtomicU64::new(0);
                    let job = |i: usize| {
                        if i == failing {
                            std::panic::panic_any(Boom(i));
                        }
                        // The call must wait for these, which the `Job`
                        // and `finished` must outlive.
                        std::thread::sleep(Duration::from_millis(2));
                        finished.fetch_add(1, Ordering::SeqCst);
                    };
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        if fixed {
                            pool.run_fixed(8, &job);
                        } else {
                            pool.run(8, &job);
                        }
                    }));
                    let payload = result.expect_err("the call panics");
                    assert_eq!(payload.downcast_ref::<Boom>(), Some(&Boom(failing)));
                    assert_eq!(finished.load(Ordering::SeqCst), 7);
                    assert!(pool.is_idle());
                }
            }
        }
    }

    #[test]
    fn of_several_panics_one_is_resumed_and_the_pool_goes_on() {
        let mut pool = Pool::new(3).expect("threads start");
        for round in 0..20 {
            let result = catch_unwind(AssertUnwindSafe(|| {
                if round % 2 == 0 {
                    pool.run(16, &|i| std::panic::panic_any(Boom(i)));
                } else {
                    pool.run_fixed(16, &|i| std::panic::panic_any(Boom(i)));
                }
            }));
            let payload = result.expect_err("the call panics");
            let boom = payload.downcast_ref::<Boom>().expect("a payload of a task");
            assert!(boom.0 < 16);
            assert!(pool.is_idle());
            let calls = AtomicU64::new(0);
            pool.run_fixed(5, &|_| {
                calls.fetch_add(1, Ordering::Relaxed);
            });
            assert_eq!(calls.load(Ordering::Relaxed), 5);
        }
        // Its threads stop and are joined.
        drop(pool);
    }

    #[test]
    fn a_long_wait_crowds_the_pool_and_its_waiting_threads_offer_their_cores() {
        // Without timing (Miri, sanitizers and machines of many cores run
        // at their own speed): a task holds its call until the thread of the
        // time loop, waiting for it, has taken the pool to be crowded and
        // offered its core, which it does after `CROWDED_ROUNDS` rounds.
        let mut pool = Pool::new(2).expect("threads start");
        let crowding = pool.crowding();
        assert_eq!(crowding(), (false, 0, 0), "no call yet");
        pool.run_fixed(2, &|i| {
            if i == 1 {
                while crowding().1 == 0 {
                    std::thread::yield_now();
                }
            }
        });
        assert!(crowding().0);
        // Thread 1, waiting for the next call, offers its core as well (some
        // thousand times before it goes to sleep; a call wakes it again).
        let mut calls = 0;
        'offered: while calls < 100 {
            for _ in 0..10_000 {
                if crowding().2 > 0 {
                    break 'offered;
                }
                std::thread::yield_now();
            }
            pool.run_fixed(2, &|_| {});
            calls += 1;
        }
        assert!(crowding().2 > 0, "thread 1 made no offer in {calls} calls");
        // The pool stays crowded and goes on.
        let done = AtomicU64::new(0);
        for _ in 0..10 {
            pool.run_fixed(2, &|_| {
                done.fetch_add(1, Ordering::Relaxed);
            });
        }
        assert_eq!(done.load(Ordering::Relaxed), 20);
        assert!(crowding().0);
        assert!(pool.is_idle());
    }
}
