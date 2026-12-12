//! Running a core's jobs on gpui's executor, and handing each result back
//! on the UI thread (see `termfiles-jobs-core`).
//!
//! gpui's, rather than a thread of the core's own, because gpui's tests
//! run its executor in an order they decide, and a thread of its own would
//! wake the UI at a moment they do not.

use std::rc::Rc;

use flume::Receiver;
use gpui::App;

pub use termfiles_jobs_core::{Job, Jobs, jobs};

/// Run each job coming out of `jobs` off the UI thread, as it comes, and
/// hand its result to `done` on the UI thread. Stops once the core's queues
/// are dropped, so it lasts as long as the core.
pub fn run_jobs<D: Send + 'static>(
    jobs: Receiver<Job<D>>,
    done: impl Fn(D, &mut App) + 'static,
    cx: &mut App,
) {
    let done = Rc::new(done);
    cx.spawn(async move |cx| {
        while let Ok(job) = jobs.recv_async().await {
            let work = cx.background_executor().spawn(async move { job.run() });
            let done = done.clone();
            cx.spawn(async move |cx| {
                let found = work.await;
                cx.update(|cx| done(found, cx));
            })
            .detach();
        }
    })
    .detach();
}
