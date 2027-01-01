//! The rows and the switching events of a run on their way from the solver
//! to what takes them (the result files, the statistics): on the thread of
//! the solver, or in blocks to a thread that only writes, so that no step of
//! the solver waits for the text or the disk while blocks are free.
//!
//! Both ways call the same [`RowTarget`] with the same rows in the same
//! order. A fixed number of blocks goes round between the two threads: the
//! solver fills one, hands it over and takes one that the other thread has
//! emptied. When none is empty the solver waits; no row is left out and no
//! further block is made. The events go to the same thread in the same
//! queue, `EVENT_BATCHES` batches at most at a time ([`EventsOver`]).
//!
//! On Windows the thread that writes keeps off the processor of the solver
//! ([`Place`]): woken there it would take it from the solver, for
//! milliseconds, also with other processors idle.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use openkeito_core::clock::Stopwatch;
use openkeito_core::SwitchEvent;
use serde::Serialize;

use crate::fault::{self, Op};

/// The blocks that go round.
const BLOCKS: usize = 8;
/// The rows of a block (as many as the solver gives at a time), and its
/// bytes at most: a run with very many columns takes fewer rows.
const BLOCK_ROWS: usize = 256;
const BLOCK_BYTES: usize = 2 * 1024 * 1024;
/// The batches of events that wait for the thread at most.
const EVENT_BATCHES: usize = 8;

/// What takes the rows of a run, from one thread at a time.
pub(crate) trait RowTarget: Send {
    /// Takes the next row. After an error it gets no more rows.
    fn row(&mut self, t: f64, values: &[f64]) -> io::Result<()>;

    /// Takes the next events, only on the thread that writes (without one
    /// the solver hands them to their receiver itself). It gets all that the
    /// solver has handed over, also after an error of a row: a file of
    /// events that goes on after a gap would be wrong.
    fn events(&mut self, events: Vec<SwitchEvent>) -> io::Result<()>;
}

/// What goes from the solver to the thread that writes, in its order.
enum Message {
    Rows(Block),
    Events(Vec<SwitchEvent>),
}

/// Rows one after the other, each its time and its values.
struct Block {
    values: Vec<f64>,
    rows: usize,
}

fn rows_per_block(columns: usize) -> usize {
    (BLOCK_BYTES / size_of::<f64>() / (columns + 1)).clamp(1, BLOCK_ROWS)
}

/// Where the solver puts its rows.
pub(crate) enum RowSink<'a, T> {
    Direct(&'a mut T),
    Thread(HandOver),
}

impl<T: RowTarget> RowSink<'_, T> {
    #[inline]
    pub(crate) fn row(&mut self, t: f64, values: &[f64]) -> io::Result<()> {
        match self {
            RowSink::Direct(target) => target.row(t, values),
            RowSink::Thread(over) => over.row(t, values),
        }
    }

    /// The way of the events to the thread that writes, once; `None` without
    /// the thread. `solve` drops it before it returns: until then the thread
    /// waits for more.
    pub(crate) fn events(&mut self) -> Option<EventsOver> {
        match self {
            RowSink::Direct(_) => None,
            RowSink::Thread(over) => over.events.take(),
        }
    }
}

/// The processor of the solver when it last handed something over, for the
/// thread that writes to keep off it. Only that thread is ever moved: the
/// solver is a thread of the caller, and may go where the system puts it.
struct Place(AtomicU32);

impl Place {
    const UNKNOWN: u32 = u32::MAX;

    /// Called by the solver, before it hands something over.
    #[inline]
    fn tell(&self) {
        if let Some(processor) = openkeito_core::current_processor() {
            self.0.store(processor, Ordering::Relaxed);
        }
    }

    /// Called by the thread that writes, for everything it gets. `kept_off`
    /// is the processor it keeps off since the last time. It asks the system
    /// again when the solver has moved, or when it is on that processor all
    /// the same (the affinity of the process was set anew).
    #[inline]
    fn keep_off(&self, kept_off: &mut u32) {
        let solver = self.0.load(Ordering::Relaxed);
        if solver != Self::UNKNOWN
            && (solver != *kept_off || openkeito_core::current_processor() == Some(solver))
        {
            openkeito_core::keep_off_processor(solver);
            *kept_off = solver;
        }
    }
}

/// How often and how long the solver waited for the other thread.
#[derive(Clone, Copy, Default)]
struct Waits {
    count: u64,
    time_s: f64,
}

/// Hands the events to the thread that writes, which also frees them. When
/// `EVENT_BATCHES` wait there, the solver waits: no event is left out, and
/// the memory does not grow.
pub(crate) struct EventsOver {
    full: SyncSender<Message>,
    /// One for every batch that the thread has taken.
    taken: Receiver<()>,
    /// The batches that can go without waiting.
    room: usize,
    stop: Arc<AtomicBool>,
    waits: Arc<Mutex<Waits>>,
    place: Arc<Place>,
}

impl EventsOver {
    pub(crate) fn give(&mut self, events: Vec<SwitchEvent>) -> io::Result<()> {
        self.room += self.taken.try_iter().count();
        if self.room == 0 {
            let started = Stopwatch::start();
            self.waits().count += 1;
            let taken = self.taken.recv();
            self.waits().time_s += started.elapsed_s();
            taken.map_err(|_| stopped())?;
            self.room = 1;
        }
        self.room -= 1;
        self.place.tell();
        // There is room: the queue takes all the blocks and batches there are.
        self.full
            .send(Message::Events(events))
            .map_err(|_| stopped())?;
        // These events are kept (the thread takes them after an error too),
        // but the run ends.
        if self.stop.load(Ordering::Acquire) {
            return Err(stopped());
        }
        Ok(())
    }

    fn waits(&self) -> MutexGuard<'_, Waits> {
        self.waits.lock().expect("no panic while it is held")
    }
}

/// The end of the solver of the two queues.
pub(crate) struct HandOver {
    /// The block being filled; none after it was handed over.
    block: Option<Block>,
    rows_per_block: usize,
    full: SyncSender<Message>,
    free: Receiver<Block>,
    /// Set by the other thread after an error: the run ends.
    stop: Arc<AtomicBool>,
    events: Option<EventsOver>,
    waits: Waits,
    place: Arc<Place>,
}

impl HandOver {
    fn row(&mut self, t: f64, values: &[f64]) -> io::Result<()> {
        let mut block = match self.block.take() {
            Some(block) => block,
            None => self.empty_block()?,
        };
        block.values.push(t);
        block.values.extend_from_slice(values);
        block.rows += 1;
        if block.rows < self.rows_per_block {
            self.block = Some(block);
            return Ok(());
        }
        self.place.tell();
        // There is room: the queue takes all the blocks there are.
        self.full.send(Message::Rows(block)).map_err(|_| stopped())
    }

    /// A block that has been written, waiting for one when there is none.
    fn empty_block(&mut self) -> io::Result<Block> {
        let mut block = match self.free.try_recv() {
            Ok(block) => block,
            Err(TryRecvError::Disconnected) => return Err(stopped()),
            Err(TryRecvError::Empty) => {
                let started = Stopwatch::start();
                let block = self.free.recv();
                self.waits.count += 1;
                self.waits.time_s += started.elapsed_s();
                block.map_err(|_| stopped())?
            }
        };
        if self.stop.load(Ordering::Acquire) {
            return Err(stopped());
        }
        block.values.clear();
        block.rows = 0;
        Ok(block)
    }

    /// Hands over the rows of a block that is not full. An error of the
    /// other thread is its own to tell.
    fn finish(self) -> Waits {
        if let Some(block) = self.block.filter(|b| b.rows > 0) {
            let _ = self.full.send(Message::Rows(block));
        }
        self.waits
    }
}

/// Ends the run after the other thread has stopped. `Driven::error` holds
/// the reason, which the caller reports in its place.
fn stopped() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "the thread that writes the rows has stopped",
    )
}

/// What the hand-over took, for `timing.output_thread` of the summary.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct WriterReport {
    /// The most rows handed over at a time.
    pub rows_per_block: usize,
    /// How often and how long the solver waited for an empty block, or for
    /// room for its events.
    pub waits: u64,
    pub wait_s: f64,
    /// The time the other thread spent on the rows and the events.
    pub write_s: f64,
}

/// What `drive` returns.
pub(crate) struct Driven<R> {
    /// What `solve` returned.
    pub result: R,
    /// The first error of the target on the thread that writes. It came before
    /// whatever `solve` met later, so it is the one to report.
    pub error: Option<io::Error>,
    /// Only when a thread wrote the rows.
    pub report: Option<WriterReport>,
}

/// Runs `solve`, whose rows of `columns` values go to `target`: on a thread
/// of their own with `threaded`, else (and when the system refuses the
/// thread) on this one. All rows given to the sink have been taken when it
/// returns, except after an error, and all events handed over by
/// [`EventsOver`] also then. `solve` stays on this thread. A panic on either
/// thread goes on here once the other one has ended.
pub(crate) fn drive<T: RowTarget, R>(
    target: &mut T,
    columns: usize,
    threaded: bool,
    solve: impl FnOnce(&mut RowSink<T>) -> R,
) -> Driven<R> {
    let solve = if threaded {
        match drive_with_thread(target, columns, solve) {
            Ok(driven) => return driven,
            Err(solve) => solve,
        }
    } else {
        solve
    };
    Driven {
        result: solve(&mut RowSink::Direct(target)),
        error: None,
        report: None,
    }
}

/// `drive` with the thread; without one, `solve` comes back unused.
fn drive_with_thread<T, R, S>(target: &mut T, columns: usize, solve: S) -> Result<Driven<R>, S>
where
    T: RowTarget,
    S: FnOnce(&mut RowSink<T>) -> R,
{
    if fault::check(Op::Spawn, Path::new("rows")).is_err() {
        return Err(solve);
    }
    let rows_per_block = rows_per_block(columns);
    let (full, to_write) = sync_channel::<Message>(BLOCKS + EVENT_BATCHES);
    let (written, free) = sync_channel::<Block>(BLOCKS);
    let (took, taken) = sync_channel::<()>(EVENT_BATCHES);
    let stop = Arc::new(AtomicBool::new(false));
    let waits_of_events = Arc::new(Mutex::new(Waits::default()));
    for _ in 0..BLOCKS {
        let block = Block {
            values: Vec::with_capacity(rows_per_block * (columns + 1)),
            rows: 0,
        };
        written.send(block).expect("the queue takes all the blocks");
    }
    let faults = fault::share();
    let stop_of_writer = Arc::clone(&stop);
    let place = Arc::new(Place(AtomicU32::new(Place::UNKNOWN)));
    place.tell();
    let place_of_solver = Arc::clone(&place);
    thread::scope(|scope| {
        let writer = thread::Builder::new()
            .name("openkeito-rows".to_string())
            .spawn_scoped(scope, move || {
                faults.adopt();
                write_blocks(
                    target,
                    &to_write,
                    &written,
                    &took,
                    &stop_of_writer,
                    &place_of_solver,
                )
            });
        let Ok(writer) = writer else {
            return Err(solve);
        };
        // Dropped here also by a panic of `solve`, which ends the other
        // thread after the blocks it has.
        let mut sink = RowSink::Thread(HandOver {
            block: None,
            rows_per_block,
            events: Some(EventsOver {
                full: full.clone(),
                taken,
                room: EVENT_BATCHES,
                stop: Arc::clone(&stop),
                waits: Arc::clone(&waits_of_events),
                place: Arc::clone(&place),
            }),
            full,
            free,
            stop,
            waits: Waits::default(),
            place,
        });
        let result = solve(&mut sink);
        let waits = match sink {
            RowSink::Thread(over) => over.finish(),
            RowSink::Direct(_) => unreachable!("made above"),
        };
        let (write_s, error) = match writer.join() {
            Ok(done) => done,
            Err(panic) => std::panic::resume_unwind(panic),
        };
        let of_events = *waits_of_events.lock().expect("no panic while it is held");
        Ok(Driven {
            result,
            error,
            report: Some(WriterReport {
                rows_per_block,
                waits: waits.count + of_events.count,
                wait_s: waits.time_s + of_events.time_s,
                write_s,
            }),
        })
    })
}

/// The other thread: gives the rows and events to `target` until the solver
/// has ended and all are taken. After an error it asks the solver to stop and
/// takes no more rows, but the events that the solver has handed over: those
/// left in its statistics follow them in the file. Every block and every
/// batch is answered, so a solver that waits goes on. Returns the time and
/// the first error.
fn write_blocks<T: RowTarget>(
    target: &mut T,
    full: &Receiver<Message>,
    written: &SyncSender<Block>,
    took: &SyncSender<()>,
    stop: &AtomicBool,
    place: &Place,
) -> (f64, Option<io::Error>) {
    let mut write_s = 0.0;
    let mut error = None;
    let mut kept_off = Place::UNKNOWN;
    for message in full {
        place.keep_off(&mut kept_off);
        let started = Stopwatch::start();
        let (result, block) = match message {
            Message::Rows(block) => {
                let mut rows = block.values.chunks_exact(block.values.len() / block.rows);
                let result = match error {
                    None => rows.try_for_each(|row| target.row(row[0], &row[1..])),
                    Some(_) => Ok(()),
                };
                (result, Some(block))
            }
            Message::Events(events) => (target.events(events), None),
        };
        write_s += started.elapsed_s();
        if let Err(e) = result {
            error.get_or_insert(e);
            // Before the answer: a solver that waits for it stops at once.
            stop.store(true, Ordering::Release);
        }
        // The solver may have ended: then nobody needs the answer.
        let _ = match block {
            Some(block) => written.send(block).is_ok(),
            None => took.send(()).is_ok(),
        };
    }
    (write_s, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Inject;
    use std::collections::BTreeSet;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::OnceLock;
    use std::time::Duration;

    /// The waits of the solver, once the events reach the test.
    type SharedWaits = Arc<OnceLock<Arc<Mutex<Waits>>>>;

    /// Keeps what it is given.
    #[derive(Default)]
    struct Kept {
        rows: Vec<Vec<f64>>,
        /// Where the first row of each block lies.
        places: BTreeSet<usize>,
        /// Sleeps so long before the first row of each block.
        slow: Option<Duration>,
        /// Refuses the row after so many, or panics at it.
        full_after: Option<usize>,
        panic: bool,
        threads: BTreeSet<Option<String>>,
        events: Vec<SwitchEvent>,
        /// Where it got its events.
        processors: Vec<Option<u32>>,
        /// Holds each batch until the solver has waited for room once more
        /// than there were batches before it, or has ended.
        hold: Option<(SharedWaits, Arc<AtomicBool>)>,
        /// Refuses the batch with which it has more events, or panics at it.
        events_full_after: Option<usize>,
    }

    impl RowTarget for Kept {
        fn row(&mut self, t: f64, values: &[f64]) -> io::Result<()> {
            if self.full_after == Some(self.rows.len()) {
                assert!(!self.panic, "the target panics");
                return Err(io::Error::other("the disk is full"));
            }
            if self.rows.len() % BLOCK_ROWS == 0 {
                self.places.insert(values.as_ptr() as usize);
                if let Some(time) = self.slow {
                    thread::sleep(time);
                }
                let name = thread::current().name().map(String::from);
                self.threads.insert(name);
            }
            self.rows.push([&[t], values].concat());
            Ok(())
        }

        fn events(&mut self, events: Vec<SwitchEvent>) -> io::Result<()> {
            if let Some((waits, ended)) = &self.hold {
                let before = self.processors.len() as u64;
                let waited = || (waits.get()).is_some_and(|w| w.lock().unwrap().count > before);
                while !waited() && !ended.load(Ordering::Acquire) {
                    thread::yield_now();
                }
            }
            let name = thread::current().name().map(String::from);
            self.threads.insert(name);
            self.events.extend(events);
            self.processors.push(openkeito_core::current_processor());
            if self
                .events_full_after
                .is_some_and(|n| self.events.len() > n)
            {
                assert!(!self.panic, "the target panics");
                return Err(io::Error::other("no room for the events"));
            }
            Ok(())
        }
    }

    /// Row `k` of `columns` values: its time and values that tell it from
    /// every other.
    fn row_of(k: usize, columns: usize) -> Vec<f64> {
        (0..=columns)
            .map(|c| (k * 100 + c) as f64 * 0.125)
            .collect()
    }

    /// Gives `rows` rows to the sink: how many were taken, and the error.
    fn give(sink: &mut RowSink<Kept>, rows: usize, columns: usize) -> (usize, io::Result<()>) {
        for k in 0..rows {
            let row = row_of(k, columns);
            if let Err(e) = sink.row(row[0], &row[1..]) {
                return (k, Err(e));
            }
        }
        (rows, Ok(()))
    }

    #[test]
    fn every_row_arrives_once_and_in_order() {
        for columns in [0, 1, 5] {
            for rows in [0, 1, 255, 256, 257, 2047, 2048, 2049, 5000] {
                let mut kept = Kept::default();
                let driven = drive(&mut kept, columns, true, |sink| give(sink, rows, columns));
                assert!(driven.error.is_none());
                assert!(matches!(driven.result, (n, Ok(())) if n == rows));
                assert_eq!(driven.report.expect("a thread").rows_per_block, 256);
                let expected: Vec<_> = (0..rows).map(|k| row_of(k, columns)).collect();
                assert!(kept.rows == expected, "{rows} rows of {columns} columns");
                assert!(kept
                    .threads
                    .iter()
                    .all(|n| n.as_deref() == Some("openkeito-rows")));
            }
        }
    }

    /// A target slower than the solver: the solver waits, no row is lost
    /// and no block is made beside the eight.
    #[test]
    fn a_slow_target_makes_the_solver_wait_and_loses_no_row() {
        let mut kept = Kept {
            slow: Some(Duration::from_millis(5)),
            ..Kept::default()
        };
        let rows = 40 * BLOCK_ROWS + 3;
        let driven = drive(&mut kept, 2, true, |sink| give(sink, rows, 2));
        assert!(driven.error.is_none() && driven.result.1.is_ok());
        let expected: Vec<_> = (0..rows).map(|k| row_of(k, 2)).collect();
        assert!(kept.rows == expected);
        assert!(kept.places.len() <= BLOCKS, "{} blocks", kept.places.len());
        let report = driven.report.expect("a thread");
        assert!(report.waits > 0 && report.wait_s > 0.0, "{report:?}");
        assert!(report.write_s >= 0.2, "{report:?}");
    }

    /// The error of the target is the one that comes back, and the solver
    /// stops at most the blocks (and the one it fills) later.
    #[test]
    fn an_error_of_the_target_stops_the_solver() {
        for at in [0, 99, 256, 3000] {
            let mut kept = Kept {
                full_after: Some(at),
                ..Kept::default()
            };
            let driven = drive(&mut kept, 1, true, |sink| give(sink, usize::MAX, 1));
            assert_eq!(driven.error.unwrap().to_string(), "the disk is full");
            assert_eq!(kept.rows.len(), at);
            let (given, result) = driven.result;
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
            assert!(given >= at && given <= at + (BLOCKS + 1) * BLOCK_ROWS);
        }
        // Also when the solver has given its last row before.
        let mut kept = Kept {
            full_after: Some(9),
            ..Kept::default()
        };
        let driven = drive(&mut kept, 1, true, |sink| give(sink, 10, 1));
        assert!(driven.result.1.is_ok());
        assert_eq!(driven.error.unwrap().to_string(), "the disk is full");
        assert_eq!(kept.rows.len(), 9);
    }

    #[test]
    fn a_panic_on_either_thread_goes_on_after_the_other_has_ended() {
        let text = |panic: Box<dyn std::any::Any + Send>| {
            panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .expect("a message")
        };
        let mut kept = Kept {
            full_after: Some(300),
            panic: true,
            ..Kept::default()
        };
        let caught = catch_unwind(AssertUnwindSafe(|| {
            drive(&mut kept, 1, true, |sink| give(sink, usize::MAX, 1)).result
        }));
        assert_eq!(text(caught.unwrap_err()), "the target panics");
        assert_eq!(kept.rows.len(), 300);
        // The solver: the rows of the blocks handed over are taken.
        let mut kept = Kept::default();
        let caught = catch_unwind(AssertUnwindSafe(|| {
            drive(&mut kept, 1, true, |sink| {
                give(sink, 700, 1).1.unwrap();
                panic!("the solver panics");
            })
            .result
        }));
        assert_eq!(text(caught.unwrap_err()), "the solver panics");
        assert_eq!(kept.rows.len(), 512);
    }

    /// Without the thread (not asked for, or refused by the system) the rows
    /// go to the target on the thread of the solver, whose error is then its
    /// own.
    #[test]
    fn without_the_thread_the_rows_go_straight_to_the_target() {
        for threaded in [false, true] {
            let _inject = Inject::new().fail(Op::Spawn, "rows");
            let mut kept = Kept {
                full_after: Some(400),
                ..Kept::default()
            };
            let driven = drive(&mut kept, 1, threaded, |sink| give(sink, 1000, 1));
            assert_eq!(driven.report, None);
            assert!(driven.error.is_none());
            let (given, result) = driven.result;
            assert_eq!(given, 400);
            assert_eq!(result.unwrap_err().to_string(), "the disk is full");
            let here = thread::current().name().map(String::from);
            assert_eq!(kept.threads, BTreeSet::from([here]));
        }
    }

    #[test]
    fn a_block_holds_256_rows_or_2_mib() {
        assert_eq!(rows_per_block(0), 256);
        assert_eq!(rows_per_block(97), 256);
        assert_eq!(rows_per_block(1023), 256);
        assert_eq!(rows_per_block(1024), 255);
        assert_eq!(rows_per_block(2047), 128);
        assert_eq!(rows_per_block(1_000_000), 1);
    }

    /// Batch `k` of `n` events, each with a name of its own.
    fn batch(k: usize, n: usize) -> Vec<SwitchEvent> {
        (k * n..(k + 1) * n)
            .map(|e| SwitchEvent {
                time_s: e as f64,
                component: format!("S{e}"),
                action: "close",
                interrupted_current_a: None,
            })
            .collect()
    }

    /// Gives `batches` of 5 events, each after `rows` rows of one column: how
    /// many batches went, and the error.
    fn give_both(sink: &mut RowSink<Kept>, batches: usize, rows: usize) -> (usize, io::Result<()>) {
        let mut over = sink.events().expect("a thread");
        assert!(sink.events().is_none(), "one way of the events");
        for k in 0..batches {
            for i in 0..rows {
                let row = row_of(k * rows + i, 1);
                if let Err(e) = sink.row(row[0], &row[1..]) {
                    return (k, Err(e));
                }
            }
            if let Err(e) = over.give(batch(k, 5)) {
                return (k + 1, Err(e));
            }
        }
        (batches, Ok(()))
    }

    #[test]
    fn events_go_to_the_thread_in_order_beside_the_rows() {
        for (batches, rows) in [(0, 0), (1, 0), (100, 0), (100, 77), (3, 1000)] {
            let mut kept = Kept::default();
            let driven = drive(&mut kept, 1, true, |sink| give_both(sink, batches, rows));
            assert!(driven.error.is_none() && driven.result.1.is_ok());
            assert!(kept.events == batch(0, 5 * batches));
            assert_eq!(kept.rows.len(), batches * rows);
            let writer = Some("openkeito-rows".to_string());
            assert!(kept.threads.iter().all(|n| *n == writer));
        }
        // Without the thread the solver keeps its events to itself.
        let mut kept = Kept::default();
        drive(&mut kept, 1, false, |sink| assert!(sink.events().is_none()));
    }

    /// `EVENT_BATCHES` go without waiting while the target holds the first of
    /// them; for the next one the solver waits, and that is in the report. The
    /// target goes on once the solver says that it waits (or has ended).
    #[test]
    fn the_solver_waits_for_room_for_its_events() {
        let held = Arc::new(OnceLock::new());
        let ended = Arc::new(AtomicBool::new(false));
        let mut kept = Kept {
            hold: Some((Arc::clone(&held), Arc::clone(&ended))),
            ..Kept::default()
        };
        let driven = drive(&mut kept, 1, true, |sink| {
            let mut over = sink.events().expect("a thread");
            let waits = Arc::clone(&over.waits);
            assert!(held.set(Arc::clone(&waits)).is_ok());
            for k in 0..EVENT_BATCHES {
                over.give(batch(k, 5)).unwrap();
            }
            assert_eq!(waits.lock().unwrap().count, 0);
            over.give(batch(EVENT_BATCHES, 5)).unwrap();
            ended.store(true, Ordering::Release);
        });
        assert!(driven.error.is_none());
        assert_eq!(driven.report.expect("a thread").waits, 1);
        assert!(kept.events == batch(0, 5 * (EVENT_BATCHES + 1)));
    }

    /// The target takes one batch for each wait of the solver: from then on
    /// every batch waits, and never more than `EVENT_BATCHES` lie there.
    #[test]
    fn the_solver_waits_again_for_every_batch_without_room() {
        let held = Arc::new(OnceLock::new());
        let ended = Arc::new(AtomicBool::new(false));
        let mut kept = Kept {
            hold: Some((Arc::clone(&held), Arc::clone(&ended))),
            ..Kept::default()
        };
        let batches = 3 * EVENT_BATCHES;
        let driven = drive(&mut kept, 1, true, |sink| {
            let mut over = sink.events().expect("a thread");
            let waits = Arc::clone(&over.waits);
            assert!(held.set(Arc::clone(&waits)).is_ok());
            let mut after = Vec::new();
            for k in 0..batches {
                over.give(batch(k, 5)).unwrap();
                after.push(waits.lock().unwrap().count);
            }
            // Before anything is compared: the target holds until then.
            ended.store(true, Ordering::Release);
            after
        });
        let expected: Vec<u64> = (1..=batches)
            .map(|given| given.saturating_sub(EVENT_BATCHES) as u64)
            .collect();
        assert_eq!(driven.result, expected);
        assert!(driven.error.is_none());
        assert_eq!(
            driven.report.expect("a thread").waits,
            expected[batches - 1]
        );
        assert!(kept.events == batch(0, 5 * batches));
    }

    /// A row fails: the solver stops, at its next block or its next batch,
    /// and the events that it has handed over are all taken, without a gap.
    #[test]
    fn after_an_error_of_a_row_the_events_are_still_taken() {
        for rows in [1, 100, 600] {
            let mut kept = Kept {
                full_after: Some(700),
                ..Kept::default()
            };
            let driven = drive(&mut kept, 1, true, |sink| give_both(sink, 10_000, rows));
            assert_eq!(driven.error.unwrap().to_string(), "the disk is full");
            let (batches, result) = driven.result;
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
            assert_eq!(kept.rows.len(), 700, "no row after the error");
            assert!(kept.events == batch(0, 5 * batches), "{rows} rows");
            let ahead = (BLOCKS + 1) * BLOCK_ROWS + (EVENT_BATCHES + 1) * rows;
            assert!(batches * rows <= 700 + ahead, "{batches} batches");
        }
    }

    /// The events fail: the first error is the one that comes back, no row
    /// is taken after it, and the solver stops within the batches that wait.
    #[test]
    fn an_error_of_the_events_stops_the_solver() {
        for rows in [0, 300] {
            let mut kept = Kept {
                events_full_after: Some(50),
                // Met only if rows went on after the error.
                full_after: Some(11 * 300 + BLOCK_ROWS),
                ..Kept::default()
            };
            let driven = drive(&mut kept, 1, true, |sink| give_both(sink, 10_000, rows));
            assert_eq!(driven.error.unwrap().to_string(), "no room for the events");
            let (batches, result) = driven.result;
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
            assert!(kept.rows.len() <= 11 * rows, "{} rows", kept.rows.len());
            assert!(batches <= 11 + EVENT_BATCHES + 1, "{batches} batches");
        }
    }

    /// The events that are still taken after an error of a row fail too: the
    /// error of the row came first.
    #[test]
    fn the_first_error_is_the_one_that_comes_back() {
        let mut kept = Kept {
            full_after: Some(700),
            events_full_after: Some(0),
            ..Kept::default()
        };
        let driven = drive(&mut kept, 1, true, |sink| {
            let mut over = sink.events().expect("a thread");
            let rows = give(sink, 768, 1);
            let _ = over.give(batch(0, 5));
            rows
        });
        assert_eq!(kept.events.len(), 5);
        assert_eq!(driven.error.unwrap().to_string(), "the disk is full");
    }

    #[test]
    fn a_panic_at_the_events_goes_on_after_the_solver_has_ended() {
        let mut kept = Kept {
            events_full_after: Some(50),
            panic: true,
            ..Kept::default()
        };
        let caught = catch_unwind(AssertUnwindSafe(|| {
            drive(&mut kept, 1, true, |sink| give_both(sink, 10_000, 0)).result
        }));
        let panic = caught.unwrap_err();
        assert_eq!(panic.downcast_ref(), Some(&"the target panics"));
        // The solver: what it handed over is taken.
        let mut kept = Kept::default();
        let caught = catch_unwind(AssertUnwindSafe(|| {
            drive(&mut kept, 1, true, |sink| {
                give_both(sink, 30, 0).1.unwrap();
                panic!("the solver panics");
            })
            .result
        }));
        assert_eq!(
            caught.unwrap_err().downcast_ref(),
            Some(&"the solver panics")
        );
        assert!(kept.events == batch(0, 150));
    }

    /// The thread that writes goes off the processor that the solver tells,
    /// also when that changes, and when it has been put back on it.
    #[test]
    fn the_thread_that_writes_keeps_off_the_processor_of_the_solver() {
        thread::spawn(|| {
            // Nothing to see on other systems, or with one processor.
            let Some(first) = openkeito_core::current_processor() else {
                return;
            };
            if openkeito_core::keep_off_processor(first).is_none() {
                return;
            }
            let here = || openkeito_core::current_processor().unwrap();
            let place = Place(AtomicU32::new(Place::UNKNOWN));
            let mut kept_off = Place::UNKNOWN;
            place.keep_off(&mut kept_off);
            assert_eq!(kept_off, Place::UNKNOWN);
            for _ in 0..10 {
                // The solver has moved to where this thread is.
                let solver = here();
                place.0.store(solver, Ordering::Relaxed);
                place.keep_off(&mut kept_off);
                assert_ne!(here(), solver);
                assert_eq!(kept_off, solver);
                // It has been put on the processor that it had left.
                let solver = here();
                place.0.store(solver, Ordering::Relaxed);
                kept_off = solver;
                place.keep_off(&mut kept_off);
                assert_ne!(here(), solver);
            }
            // The solver has moved to where this thread is not.
            place.0.store(63, Ordering::Relaxed);
            place.keep_off(&mut kept_off);
            assert_eq!(kept_off, 63);
            // It looks before it gives anything to the target.
            let (full, to_write) = sync_channel(1);
            let (took, taken) = sync_channel(1);
            let (written, _free) = sync_channel(1);
            let solver = here();
            place.0.store(solver, Ordering::Relaxed);
            full.send(Message::Events(batch(0, 5))).unwrap();
            drop(full);
            let mut kept = Kept::default();
            let stop = AtomicBool::new(false);
            write_blocks(&mut kept, &to_write, &written, &took, &stop, &place);
            assert_eq!(taken.try_iter().count(), 1);
            assert_eq!(kept.events.len(), 5);
            assert!(!kept.processors.contains(&Some(solver)));
        })
        .join()
        .unwrap();
    }

    /// The solver tells its processor with every block and every batch.
    #[test]
    fn the_solver_tells_its_processor() {
        let known = openkeito_core::current_processor().is_some();
        let mut kept = Kept::default();
        drive(&mut kept, 1, true, |sink| {
            let mut over = sink.events().expect("a thread");
            let RowSink::Thread(hand_over) = &sink else {
                unreachable!("asked for above")
            };
            let place = Arc::clone(&hand_over.place);
            let told = || place.0.swap(Place::UNKNOWN, Ordering::Relaxed) != Place::UNKNOWN;
            assert_eq!(told(), known, "at the start");
            over.give(batch(0, 5)).unwrap();
            assert_eq!(told(), known, "a batch");
            give(sink, 255, 1).1.unwrap();
            assert!(!told(), "a block is not full");
            give(sink, 1, 1).1.unwrap();
            assert_eq!(told(), known, "a block");
        });
    }

    /// Only the thread that writes is moved: the thread of the caller, which
    /// may be restricted itself, has the same processors after the run.
    #[test]
    fn the_thread_of_the_caller_keeps_its_processors() {
        thread::spawn(|| {
            let run = || {
                let mut kept = Kept::default();
                let driven = drive(&mut kept, 1, true, |sink| give_both(sink, 20, 300));
                assert!(driven.error.is_none() && driven.result.1.is_ok());
                assert_eq!((kept.events.len(), kept.rows.len()), (100, 6000));
            };
            // The mask that this thread had; it then has that of the process.
            let mask = || openkeito_core::keep_off_processor(u32::MAX);
            mask();
            let all = mask();
            run();
            assert_eq!(mask(), all);
            // Restricted to all processors but one, where there are others.
            if let Some(here) = openkeito_core::current_processor() {
                openkeito_core::keep_off_processor(here);
                let restricted = openkeito_core::keep_off_processor(here);
                run();
                assert_eq!(openkeito_core::keep_off_processor(here), restricted);
            }
        })
        .join()
        .unwrap();
    }
}
