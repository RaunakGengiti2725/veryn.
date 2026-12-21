use std::{io, thread};

pub(super) const WINDOW: usize = 128;
const MIDDLE: usize = WINDOW.div_ceil(3);
const LAST: usize = MIDDLE * 2;

/// Read partial windows locally. A full window has two helpers at most.
pub(super) fn run_window<T: Send>(len: usize, read: &(impl Fn(usize) -> T + Sync)) -> Vec<T> {
    dispatch(len, read, |_| Ok(()), || {}, || {})
}

// The hooks let tests reject a launch before it starts or force the middle
// range to finish first. An OS launch failure takes the same fallback path.
fn dispatch<T: Send>(
    len: usize,
    read: &(impl Fn(usize) -> T + Sync),
    mut launch: impl FnMut(usize) -> io::Result<()>,
    finished_b: impl FnOnce() + Send,
    before_a: impl FnOnce(),
) -> Vec<T> {
    assert!(len <= WINDOW);
    if len < WINDOW {
        return (0..len).map(read).collect();
    }
    thread::scope(|scope| {
        let b = launch(MIDDLE).and_then(|_| {
            thread::Builder::new().spawn_scoped(scope, move || {
                let values = (MIDDLE..LAST).map(read).collect::<Vec<_>>();
                finished_b();
                values
            })
        });
        let Ok(b) = b else {
            return (0..WINDOW).map(read).collect();
        };
        let c = launch(LAST).and_then(|_| {
            thread::Builder::new()
                .spawn_scoped(scope, move || (LAST..WINDOW).map(read).collect::<Vec<_>>())
        });
        before_a();
        let mut out = Vec::with_capacity(WINDOW);
        out.extend((0..MIDDLE).map(read));
        // Finish unstarted work here. Join both helpers before resuming
        // a panic. The scope also joins outstanding work on caller unwind.
        let c = match c {
            Ok(handle) => handle.join(),
            Err(_) => Ok((LAST..WINDOW).map(read).collect()),
        };
        let b = b.join();
        out.extend(b.unwrap_or_else(|payload| std::panic::resume_unwind(payload)));
        out.extend(c.unwrap_or_else(|payload| std::panic::resume_unwind(payload)));
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
        mpsc,
    };

    #[derive(Debug, PartialEq, Eq)]
    struct OutsideRoot(&'static str);
    type Slot = Result<usize, OutsideRoot>;

    fn exercise(n: usize, helpers: usize, errors: bool) -> Vec<Slot> {
        let caller = thread::current().id();
        let visits: Vec<_> = (0..n).map(|_| AtomicUsize::new(0)).collect();
        let mut result = Vec::new();
        let mut callers = 0;
        let mut launches = 0;
        for base in (0..n).step_by(128) {
            let len = (n - base).min(128);
            let forced = helpers == 2 && len == 128;
            // Only a successfully launched middle worker owns the sender.
            // A failed launch never enters the receive hook.
            let channel = forced.then(mpsc::channel);
            let (tx, rx) = match channel {
                Some((tx, rx)) => (Some(tx), Some(rx)),
                None => (None, None),
            };
            let trace = Mutex::new(Vec::new());
            let events = &trace;
            let read = |i: usize| {
                let index = base + i;
                visits[index].fetch_add(1, SeqCst);
                events.lock().unwrap().push((i, thread::current().id()));
                match (errors, index) {
                    (true, 42) => Err(OutsideRoot("early/42")),
                    (true, 85) => Err(OutsideRoot("late/85")),
                    _ => Ok(index),
                }
            };
            let mut local_attempts = Vec::new();
            let values = dispatch(
                len,
                &read,
                |start| {
                    local_attempts.push(start);
                    if local_attempts.len() > helpers {
                        Err(io::Error::other("injected"))
                    } else {
                        Ok(())
                    }
                },
                move || {
                    if let Some(tx) = tx {
                        events.lock().unwrap().push((128, thread::current().id()));
                        tx.send(()).unwrap();
                    }
                },
                || {
                    if let Some(rx) = rx {
                        let _ = rx.recv();
                    }
                },
            );
            let expected_attempts: &[usize] = match (len, helpers) {
                (128, 0) => &[43],
                (128, _) => &[43, 86],
                _ => &[],
            };
            assert_eq!(local_attempts, expected_attempts);
            let trace = trace.into_inner().unwrap();
            let owner = |slot| trace.iter().find(|(i, _)| *i == slot).unwrap().1;
            let b = if len == 128 && helpers >= 1 {
                owner(43)
            } else {
                caller
            };
            let c = if forced { owner(86) } else { caller };
            assert_eq!(b != caller, len == 128 && helpers >= 1, "B launch coverage");
            assert_eq!(c != caller, forced, "C launch coverage");
            if forced {
                assert_ne!(b, c);
                let pos = |slot| trace.iter().position(|(i, _)| *i == slot).unwrap();
                assert_eq!(owner(128), b);
                assert!(pos(85) < pos(128) && pos(128) < pos(0));
                if errors {
                    let first_completed = trace
                        .iter()
                        .find_map(|&(i, _)| values.get(i)?.as_ref().err());
                    assert_eq!(first_completed, Some(&OutsideRoot("late/85")));
                    assert_ne!(
                        first_completed,
                        values.iter().find_map(|v| v.as_ref().err())
                    );
                } else {
                    let wrong: Vec<_> = trace.iter().filter_map(|&(i, _)| values.get(i)).collect();
                    assert_ne!(wrong, values.iter().collect::<Vec<_>>());
                }
            }
            for id in [caller, b, c] {
                let actual: Vec<_> = trace
                    .iter()
                    .filter(|&&(i, t)| t == id && i < len)
                    .map(|x| x.0)
                    .collect();
                let expected: Vec<_> = (0..len).filter(|&i| match i {
                    0..=42 => caller,
                    43..=85 => b,
                    _ => c,
                } == id).collect();
                assert_eq!(actual, expected);
            }
            callers += trace
                .iter()
                .filter(|&&(i, t)| t == caller && i < len)
                .count();
            launches += usize::from(b != caller) + usize::from(c != caller);
            assert_eq!(values.len(), len);
            result.extend(values);
        }
        assert!(visits.iter().all(|v| v.load(SeqCst) == 1));
        assert_eq!(result.len(), n);
        assert_eq!(launches, n / 128 * helpers);
        assert_eq!(callers, n - n / 128 * [0, 43, 85][helpers]);
        result
    }

    #[test]
    fn ordered_reads_keep_slots() {
        for n in [0, 1, 127, 128, 129, 256, 257] {
            let expected: Vec<Slot> = (0..n).map(Ok).collect();
            for helpers in 0..=2 {
                let actual = exercise(n, helpers, false);
                assert_eq!(actual, expected);
                if n == 128 {
                    let mut wrong = actual;
                    wrong[..86].rotate_left(43);
                    assert_eq!(wrong[0], Ok(43));
                    assert_ne!(wrong, expected);
                }
            }
        }
        assert_eq!(run_window(128, &|i| i), (0..128).collect::<Vec<_>>());
        assert!(std::panic::catch_unwind(|| run_window(129, &|i| i)).is_err());
        for slot in [42, 85, 127] {
            let panic = std::panic::catch_unwind(|| {
                run_window(128, &|i| {
                    if i == slot {
                        std::panic::panic_any(i)
                    }
                    i
                })
            })
            .unwrap_err();
            assert_eq!(panic.downcast_ref::<usize>(), Some(&slot));
        }
    }

    #[test]
    fn ordered_reads_first_error() {
        for helpers in 0..=2 {
            let values = exercise(128, helpers, true);
            for (i, value) in values.iter().enumerate() {
                assert_eq!(
                    *value,
                    match i {
                        42 => Err(OutsideRoot("early/42")),
                        85 => Err(OutsideRoot("late/85")),
                        _ => Ok(i),
                    }
                );
            }
            assert_eq!(
                values.into_iter().collect::<Result<Vec<_>, _>>(),
                Err(OutsideRoot("early/42"))
            );
        }
    }
}
