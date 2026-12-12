//! Work a core does off the UI thread: a **job**, a blocking function the
//! core starts and whose result it is handed back later (see AGENTS.md,
//! "How the crates are split").
//!
//! A core does not make threads of its own. It queues its jobs on [`Jobs`],
//! and whoever made it runs them: the app's joining crates on gpui's
//! executor (`termfiles-jobs`), whose tests run every job in an order they
//! decide, and a core's own tests in place, by [`Job::run`].

use flume::{Receiver, Sender};

/// A blocking function, to be run off the UI thread, finding a `D`.
pub struct Job<D>(Box<dyn FnOnce() -> D + Send>);

impl<D> Job<D> {
    /// Do the work, blocking until it is done.
    pub fn run(self) -> D {
        (self.0)()
    }
}

/// Where a core queues its jobs.
pub struct Jobs<D>(Sender<Job<D>>);

impl<D> Clone for Jobs<D> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<D> Jobs<D> {
    /// Queue `work`, to be run off the UI thread. Once all the queues are
    /// dropped, whoever runs them stops.
    pub fn start(&self, work: impl FnOnce() -> D + Send + 'static) {
        // Nobody runs them any more only when the app is going.
        let _ = self.0.send(Job(Box::new(work)));
    }
}

/// A queue of jobs, and where they come out to be run.
pub fn jobs<D>() -> (Jobs<D>, Receiver<Job<D>>) {
    let (queue, out) = flume::unbounded();
    (Jobs(queue), out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_queued_comes_out_to_be_run() {
        let (jobs, out) = jobs();
        jobs.start(|| 2 + 2);
        let found: Vec<i32> = out.try_iter().map(Job::run).collect();
        assert_eq!(found, [4]);
        drop(jobs);
        assert!(out.recv().is_err(), "no queue is left");
    }
}
