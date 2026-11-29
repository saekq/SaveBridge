//! Byte progress for the writes on the current thread, and a fault switch
//! for tests.
//!
//! Every byte a conversion writes goes through [`Counted`] (blob copies) or
//! [`write_all`] (descriptors, manifests, indexes), so the window can show
//! how much of a write is done instead of a timer, and the tests can make
//! any write fail part-way, as a full disk or a pulled cable would.
//!
//! The state is per thread: a conversion runs on one thread from start to
//! end, and two conversions on two threads never see each other's numbers.

use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::time::{Duration, Instant};

/// Receives `(bytes written, bytes to write)` as a write goes on.
pub type Sink = Box<dyn FnMut(u64, u64)>;

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
    static TOTAL: Cell<u64> = const { Cell::new(0) };
    static DONE: Cell<u64> = const { Cell::new(0) };
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    static FAULT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// At most this often the sink hears about progress (and always at the end).
const EVERY: Duration = Duration::from_millis(100);

/// Sets (or with `None`, removes) the sink for this thread.
pub fn set_sink(sink: Option<Sink>) {
    SINK.with(|s| *s.borrow_mut() = sink);
}

/// Starts counting a write of `total` bytes.
pub fn begin(total: u64) {
    TOTAL.set(total);
    DONE.set(0);
    LAST.set(None);
    emit(true);
}

/// Ends the count: the sink hears `total` of `total`. Without a count
/// going on, nothing happens.
pub fn end() {
    if TOTAL.get() == 0 && DONE.get() == 0 {
        return;
    }
    let total = TOTAL.get().max(DONE.get());
    DONE.set(total);
    TOTAL.set(total);
    emit(true);
    TOTAL.set(0);
    DONE.set(0);
}

/// Bytes written so far in the current count.
pub fn done() -> u64 {
    DONE.get()
}

fn add(n: u64) {
    DONE.set(DONE.get().saturating_add(n));
    emit(false);
}

fn emit(force: bool) {
    let now = Instant::now();
    if !force {
        if let Some(t) = LAST.get() {
            if now.duration_since(t) < EVERY {
                return;
            }
        }
    }
    LAST.set(Some(now));
    let (done, total) = (DONE.get(), TOTAL.get());
    SINK.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            if let Some(f) = s.as_mut() {
                f(done.min(total.max(done)), total);
            }
        }
    });
}

/// Tests only: on this thread, writes fail once `bytes` more have been
/// written (`None` turns the fault off).
#[doc(hidden)]
pub fn fail_writes_after(bytes: Option<u64>) {
    FAULT.set(bytes);
}

fn fault_budget(want: usize) -> io::Result<usize> {
    match FAULT.get() {
        None => Ok(want),
        Some(0) => Err(io::Error::other("no space left on the drive (simulated by a test)")),
        Some(left) => Ok(want.min(usize::try_from(left).unwrap_or(usize::MAX))),
    }
}

fn spend(n: usize) {
    if let Some(left) = FAULT.get() {
        FAULT.set(Some(left.saturating_sub(n as u64)));
    }
}

/// A writer that counts what passes through it and obeys the fault switch.
pub struct Counted<'a> {
    pub inner: &'a mut dyn Write,
}

impl Write for Counted<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let allowed = fault_budget(buf.len())?;
        let n = self.inner.write(&buf[..allowed])?;
        spend(n);
        add(n as u64);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// `write_all` through [`Counted`].
pub fn write_all(out: &mut dyn Write, data: &[u8]) -> io::Result<()> {
    Counted { inner: out }.write_all(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn counts_and_reports_the_end() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        set_sink(Some(Box::new(move |d, t| s2.lock().unwrap().push((d, t)))));
        begin(10);
        let mut v = Vec::new();
        write_all(&mut v, b"hello").unwrap();
        write_all(&mut v, b"world").unwrap();
        end();
        set_sink(None);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.first(), Some(&(0, 10)));
        assert_eq!(seen.last(), Some(&(10, 10)));
        assert_eq!(v, b"helloworld");
    }

    #[test]
    fn fault_stops_part_way() {
        fail_writes_after(Some(7));
        let mut v = Vec::new();
        let r = write_all(&mut v, b"0123456789");
        fail_writes_after(None);
        assert!(r.is_err());
        assert_eq!(v, b"0123456");
    }
}
