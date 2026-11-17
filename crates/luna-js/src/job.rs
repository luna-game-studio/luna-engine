//! The job queue: the promise jobs a runtime keeps until its embedder drains them, and the
//! host hooks for a job queued and for a rejection nothing handles.

use std::collections::{HashSet, VecDeque};

use crate::builtins::promise::Reaction;
use crate::heap::{Ref, Value};
use crate::runtime::{Exception, Room, Runtime};

/// The bytes a queued job is counted as, the same on every target.
const JOB_BYTES: u64 = 64;
/// How many more jobs the queue's room is made for each time it grows.
const JOBS_PER_ROOM: u64 = 1024;

/// A job waiting in the queue.
pub(crate) enum Job {
    /// ECMA-262's NewPromiseReactionJob: the reaction, whether the promise was rejected,
    /// and its result.
    Reaction(Reaction, bool, Value),
    /// NewPromiseResolveThenableJob: the promise to resolve, the thenable and its `then`.
    Thenable {
        promise: Value,
        thenable: Value,
        then: Value,
    },
    /// HostEnqueueFinalizationRegistryCleanupJob's job: the registry.
    Cleanup(Value),
    /// What an `import()` does once its module and those it imports are loaded: links and
    /// evaluates the module, then settles the promise with its namespace.
    Import { promise: Value, module: Value },
    /// What an `import()` does when a module it needs failed to load: rejects the promise.
    ImportFailed { promise: Value, reason: Value },
}

/// What HostPromiseRejectionTracker tells the host about a promise.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejection {
    /// It was rejected with no handler: ECMA-262's "reject".
    Unhandled,
    /// A handler was added after it was rejected: "handle".
    Handled,
}

/// The host's hook told of rejections.
type RejectionHook = Box<dyn FnMut(&Value, Rejection)>;

/// The queue and the host's hooks.
#[derive(Default)]
pub(crate) struct Jobs {
    queue: VecDeque<Job>,
    /// The promises rejected with no handler, in order, which the host is told of when a
    /// drain ends: those of them in `pending`, which none was added to since.
    unhandled: Vec<Value>,
    /// The bits of the promises of `unhandled` still without a handler.
    pending: HashSet<u64>,
    /// The queue counted against the memory cap, in steps of [`JOBS_PER_ROOM`].
    room: Option<Ref<Room>>,
    queued: Option<Box<dyn FnMut()>>,
    rejection: Option<RejectionHook>,
}

impl Runtime {
    /// Calls `hook` each time a job is queued, so that the embedder knows to drain.
    pub fn on_job_queued(&mut self, hook: impl FnMut() + 'static) {
        self.jobs.queued = Some(Box::new(hook));
    }

    /// Calls `hook` when a promise is rejected with no handler, and when one is added to a
    /// promise rejected without one.
    pub fn on_rejection(&mut self, hook: impl FnMut(&Value, Rejection) + 'static) {
        self.jobs.rejection = Some(Box::new(hook));
    }

    /// Whether a job waits.
    pub fn has_jobs(&self) -> bool {
        !self.jobs.queue.is_empty()
    }

    /// Runs the queued jobs in the order they were queued, promise jobs and the cleanup jobs
    /// of finalization registries alike, as official QuickJS does, and those they queue,
    /// until none is left. Stops at what ends a job: a limit, or an exception a job does not
    /// catch, which then fails the drain and leaves the rest queued. A drain that empties the
    /// queue tells the host of each promise rejected with no handler that none was added to
    /// since, once.
    /// What a `WeakRef` kept is let go when the script before the drain ends and when each
    /// job ends. The `Atomics.waitAsync` waits notified or timed out since are settled
    /// before the first job and after each.
    pub fn run_jobs(&mut self) -> Result<(), Exception> {
        self.end_job();
        self.take_settlements();
        while let Some(job) = self.jobs.queue.pop_front() {
            if self.jobs.queue.is_empty() {
                self.jobs.room = None;
            }
            let ran = match job {
                Job::Reaction(reaction, rejected, argument) => {
                    self.run_reaction(reaction, rejected, argument)
                }
                Job::Thenable {
                    promise,
                    thenable,
                    then,
                } => self.resolve_thenable(&promise, &thenable, &then),
                Job::Cleanup(registry) => self.cleanup(&registry),
                Job::Import { promise, module } => self.finish_import(&promise, &module),
                Job::ImportFailed { promise, reason } => {
                    self.reject_promise(&promise, reason);
                    Ok(())
                }
            };
            let ran = self.settle(ran.map(|()| Value::UNDEFINED));
            self.end_job();
            ran?;
            self.take_settlements();
        }
        self.report_unhandled();
        Ok(())
    }

    /// Tells the host of each promise still rejected with no handler.
    fn report_unhandled(&mut self) {
        let unhandled = std::mem::take(&mut self.jobs.unhandled);
        let pending = std::mem::take(&mut self.jobs.pending);
        if pending.is_empty() {
            return;
        }
        let unhandled = unhandled
            .into_iter()
            .filter(|p| pending.contains(&p.bits()));
        let mut host = std::mem::replace(&mut self.host, Box::new(crate::embed::NoHost));
        for promise in unhandled {
            if let Some((crate::PromiseState::Rejected, reason)) = self.promise_state(&promise) {
                host.unhandled_rejection(self, &promise, &reason);
            }
        }
        self.host = host;
    }

    /// Ends a job: lets go what it kept, and queues the cleanup jobs of what died.
    fn end_job(&mut self) {
        self.clear_kept();
        self.forget_the_dead();
    }

    pub(crate) fn enqueue(&mut self, job: Job) {
        self.jobs.queue.push_back(job);
        self.queued();
    }

    /// Puts back first `job`, which a limit kept from starting, so that it runs first once
    /// the queue is drained again.
    pub(crate) fn requeue(&mut self, job: Job) {
        self.jobs.queue.push_front(job);
        self.queued();
    }

    /// Takes room for the queue as it is now, and tells the host a job is queued.
    fn queued(&mut self) {
        let need = self.jobs.queue.len() as u64 * JOB_BYTES;
        if self
            .jobs
            .room
            .as_ref()
            .is_none_or(|room| room.bytes() < need)
        {
            self.jobs.room = None;
            match self.room(need + JOBS_PER_ROOM * JOB_BYTES) {
                Ok(room) => self.jobs.room = Some(room),
                // The next charge ends the call.
                Err(_) => self.out_of_room = true,
            }
        }
        if let Some(mut hook) = self.jobs.queued.take() {
            hook();
            self.jobs.queued.get_or_insert(hook);
        }
    }

    /// ECMA-262's HostPromiseRejectionTracker.
    pub(crate) fn track_rejection(&mut self, promise: &Value, operation: Rejection) {
        match operation {
            Rejection::Unhandled => {
                self.jobs.pending.insert(promise.bits());
                self.jobs.unhandled.push(promise.clone());
            }
            Rejection::Handled => {
                let jobs = &mut self.jobs;
                jobs.pending.remove(&promise.bits());
                // Let go of the handled ones once they are half the list: linear in all.
                if jobs.pending.len() * 2 < jobs.unhandled.len() {
                    let pending = &jobs.pending;
                    jobs.unhandled.retain(|p| pending.contains(&p.bits()));
                }
            }
        }
        if let Some(mut hook) = self.jobs.rejection.take() {
            hook(promise, operation);
            self.jobs.rejection.get_or_insert(hook);
        }
    }
}
