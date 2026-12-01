//! Keeping a program going past a panic: a panic inside one task stops neither the core nor a HAL
//! program. Each long-running task runs [`restarting`]: one that panics is logged and started
//! again. A HAL program's server answers a call that panicked with a failure
//! (`varlink::HalServer`), so it goes on serving the others.
//!
//! Release builds unwind on a panic (`panic = "abort"` is never set), which is what makes this work.

use std::{future::Future, panic::AssertUnwindSafe, time::Duration};

use futures_util::FutureExt;

/// How long a task that panicked waits before it starts again, so a task that panics at once
/// doesn't spin.
pub const AFTER_A_PANIC: Duration = Duration::from_secs(1);

/// Runs the task `start` makes until it ends, and returns what it returned. Each time it panics,
/// the panic is logged (the panic hook has printed its message already) and, after
/// [`AFTER_A_PANIC`], `start` makes it again. `name` names it in the log ("the probe").
///
/// The state a task shares outlives its panic: its locks either don't poison (Tokio's) or are
/// taken past their poisoning, and what a panic left half done is put right by the task's next run.
pub async fn restarting<T, F: Future<Output = T>>(name: &str, mut start: impl FnMut() -> F) -> T {
    loop {
        match AssertUnwindSafe(start()).catch_unwind().await {
            Ok(value) => return value,
            Err(_) => {
                tracing::error!("{name} panicked: starting it again");
                tokio::time::sleep(AFTER_A_PANIC).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_task_that_panics_starts_again_and_its_end_is_the_end() {
        let runs = Cell::new(0);

        let ended = restarting("a task", || {
            runs.set(runs.get() + 1);
            async {
                if runs.get() < 3 {
                    panic!("a bug");
                }
                "ended"
            }
        })
        .await;

        assert_eq!((ended, runs.get()), ("ended", 3));
    }

    #[tokio::test(start_paused = true)]
    async fn a_task_that_panicked_waits_a_while_before_it_starts_again() {
        let started = tokio::time::Instant::now();
        let runs = Cell::new(0);

        restarting("a task", || {
            runs.set(runs.get() + 1);
            async {
                if runs.get() == 1 {
                    panic!("a bug");
                }
            }
        })
        .await;

        assert_eq!(started.elapsed(), AFTER_A_PANIC);
    }
}
