//! test262's agents, `$262.agent`: scripts that run on threads of their own, each in a
//! runtime of its own with its own fuel and its own terminator, as official QuickJS's
//! run-test262 runs them. The main script starts them, broadcasts a shared buffer to them
//! and reads what they report; when it ends, every agent still running is stopped and
//! joined, so that no thread outlives its test.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{Host, SystemClock, text};
use crate::builtins::arg;
use crate::embed::SharedBytes;
use crate::heap::{Accounted, Kind, Ref, References, Trace, Tracer, Value};
use crate::limits::Terminator;
use crate::object::{Call, Completion, Descriptor, Flags, NativeFn};
use crate::runtime::Runtime;

/// How long a blocked agent or main thread waits before it looks again whether it was
/// stopped.
const POLL: Duration = Duration::from_millis(10);

/// The most bytes of reports nobody has read yet: a report past them is a `RangeError`.
const REPORT_BYTES: usize = 16 << 20;

/// The agents of one test, and what passes between them and the main script.
#[derive(Default)]
pub(crate) struct Agents {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    agents: Vec<Slot>,
    /// What agents reported, the oldest first, and its bytes.
    reports: VecDeque<String>,
    reported: usize,
    threads: Vec<JoinHandle<()>>,
    /// Whether the main script ended: an agent that starts after stops at once.
    closing: bool,
}

/// An agent started.
#[derive(Default)]
struct Slot {
    /// What was broadcast to it and it has not taken yet.
    pending: Option<(SharedBytes, i32)>,
    running: bool,
    stop: Option<Terminator>,
}

impl Agents {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Stops every agent, and waits for their threads to end.
    pub(crate) fn close(&self) {
        let threads = {
            let mut state = self.lock();
            state.closing = true;
            state
                .agents
                .iter()
                .flat_map(|slot| &slot.stop)
                .for_each(Terminator::stop);
            self.changed.notify_all();
            std::mem::take(&mut state.threads)
        };
        for thread in threads {
            let _ = thread.join();
        }
    }

    /// Stops every agent without waiting for them.
    fn stop(&self) {
        let state = self.lock();
        state
            .agents
            .iter()
            .flat_map(|slot| &slot.stop)
            .for_each(Terminator::stop);
    }
}

/// Stops a test's main runtime and its agents when it runs too long: a wait no agent will
/// notify blocks for ever otherwise. Ends when dropped.
pub(crate) struct Watchdog(Option<(Sender<()>, JoinHandle<()>)>);

impl Watchdog {
    pub(crate) fn start(main: Terminator, agents: Arc<Agents>, limit: Duration) -> Watchdog {
        let (ended, end) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            if end.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
                main.stop();
                agents.stop();
            }
        });
        Watchdog(Some((ended, thread)))
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        if let Some((ended, thread)) = self.0.take() {
            drop(ended);
            let _ = thread.join();
        }
    }
}

/// What the functions of a runtime's `$262.agent` share: the test's agents, which agent the
/// runtime is, if it is one, and the function its `receiveBroadcast` was given.
struct Role {
    agents: Arc<Agents>,
    index: Option<usize>,
    callback: RefCell<Value>,
}

impl Accounted for Role {
    const SIZE: u64 = 72;
}

impl Trace for Role {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.callback.borrow());
    }
}

/// The test's agents, and which agent the calling runtime is.
fn role(call: &Call<'_>) -> (Arc<Agents>, Option<usize>) {
    let role: Ref<Role> = call
        .data
        .to_ref()
        .expect("an agent function's data is its role");
    let role = call.rt.heap.get(&role);
    (role.agents.clone(), role.index)
}

/// `$262.agent.start(source)`: runs the script on a new thread, in a new runtime.
fn start(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let (agents, index) = role(call);
    if index.is_some() {
        return Err(call.rt.type_error("an agent cannot start agents"));
    }
    let source = text(&call.rt.to_string(&arg(args, 0))?);
    let mut state = agents.lock();
    let index = state.agents.len();
    state.agents.push(Slot {
        running: true,
        ..Slot::default()
    });
    let shared = agents.clone();
    let thread = thread::Builder::new()
        .stack_size(super::test262::STACK)
        .spawn(move || run_agent(shared, index, source));
    match thread {
        Ok(thread) => state.threads.push(thread),
        Err(_) => {
            state.agents[index].running = false;
            drop(state);
            return Err(call.rt.type_error("no thread for the agent"));
        }
    }
    Ok(Value::UNDEFINED)
}

/// An agent's thread: its script, then its jobs, its waits and the broadcasts it asked for
/// with `receiveBroadcast`, until none is left or it is stopped.
fn run_agent(agents: Arc<Agents>, index: usize, source: String) {
    let mut host = Host::new();
    host.rt.set_host(Box::new(SystemClock::default()));
    host.rt.refuel(super::test262::FUEL);
    host.rt.set_can_block(true);
    host.install_262();
    let role = install(&mut host.rt, agents.clone(), Some(index));
    let stop = host.rt.terminator();
    {
        let mut state = agents.lock();
        state.agents[index].stop = Some(stop.clone());
        if state.closing {
            stop.stop();
        }
    }
    let stopped = || stop.0.load(std::sync::atomic::Ordering::Relaxed);
    let _ = host.rt.eval("agent.js", &source);
    while host.rt.run_jobs().is_ok() && !stopped() {
        let callback = host.rt.heap.get(&role).callback.replace(Value::UNDEFINED);
        if callback.is_undefined() {
            if !host.rt.has_waits() {
                break;
            }
            host.rt.wait_for_settlement(POLL);
            continue;
        }
        let Some((bytes, value)) = take_broadcast(&agents, index, &stopped) else {
            break;
        };
        let buffer = host.rt.shared_array_buffer(&bytes);
        let args = [Value::from(buffer), Value::int32(value)];
        let called = host.rt.call(&callback, &Value::UNDEFINED, &args);
        if called.is_err_and(|thrown| thrown.terminated.is_some()) {
            break;
        }
    }
    let mut state = agents.lock();
    let slot = &mut state.agents[index];
    slot.running = false;
    slot.pending = None;
    agents.changed.notify_all();
}

/// Waits for what is broadcast to the agent `index`: `None` once it is stopped.
fn take_broadcast(
    agents: &Agents,
    index: usize,
    stopped: &dyn Fn() -> bool,
) -> Option<(SharedBytes, i32)> {
    let mut state = agents.lock();
    loop {
        if let Some(pending) = state.agents[index].pending.take() {
            agents.changed.notify_all();
            return Some(pending);
        }
        if state.closing || stopped() {
            return None;
        }
        state = agents
            .changed
            .wait_timeout(state, POLL)
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
}

/// `$262.agent.broadcast(sab, value)`: gives every running agent the buffer and the number,
/// and waits until each has taken them.
fn broadcast(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let (agents, index) = role(call);
    if index.is_some() {
        return Err(call.rt.type_error("an agent cannot broadcast"));
    }
    let Some(bytes) = call.rt.shared_bytes(&arg(args, 0)) else {
        return Err(call.rt.type_error("broadcast needs a SharedArrayBuffer"));
    };
    let value = luna_js_num::to_int32(call.rt.to_number(&arg(args, 1))?);
    let stop = call.rt.terminator();
    let mut state = agents.lock();
    for slot in state.agents.iter_mut().filter(|slot| slot.running) {
        slot.pending = Some((bytes.clone(), value));
    }
    agents.changed.notify_all();
    while state.agents.iter().any(|slot| slot.pending.is_some()) {
        if stop.0.load(std::sync::atomic::Ordering::Relaxed) {
            drop(state);
            return call.rt.charge(0).map(|()| Value::UNDEFINED);
        }
        state = agents
            .changed
            .wait_timeout(state, POLL)
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
    Ok(Value::UNDEFINED)
}

/// `$262.agent.receiveBroadcast(callback)`: what the agent calls with the next broadcast.
fn receive_broadcast(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let (_, index) = role(call);
    let callback = arg(args, 0);
    if index.is_none() {
        return Err(call.rt.type_error("only an agent receives broadcasts"));
    }
    if !call.rt.is_callable(&callback) {
        return Err(call.rt.type_error("receiveBroadcast needs a function"));
    }
    let role: Ref<Role> = call
        .data
        .to_ref()
        .expect("an agent function's data is its role");
    call.rt.heap.get(&role).callback.replace(callback);
    Ok(Value::UNDEFINED)
}

/// `$262.agent.report(value)`: adds the value, as a string, to what the main script reads,
/// up to [`REPORT_BYTES`] unread.
fn report(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let (agents, _) = role(call);
    let report = text(&call.rt.to_string(&arg(args, 0))?);
    let mut state = agents.lock();
    if state.reported + report.len() > REPORT_BYTES {
        drop(state);
        return Err(call.rt.range_error("too many reports nobody read"));
    }
    state.reported += report.len();
    state.reports.push_back(report);
    Ok(Value::UNDEFINED)
}

/// `$262.agent.getReport()`: the oldest report not read yet, or `null`.
fn get_report(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    let (agents, _) = role(call);
    let report = {
        let mut state = agents.lock();
        let report = state.reports.pop_front();
        state.reported -= report.as_ref().map_or(0, String::len);
        report
    };
    Ok(match report {
        Some(report) => call.rt.string(&report).into(),
        None => Value::NULL,
    })
}

/// `$262.agent.leaving()`: nothing to do.
fn leaving(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    match role(call).1 {
        Some(_) => Ok(Value::UNDEFINED),
        None => Err(call.rt.type_error("only an agent leaves")),
    }
}

/// `$262.agent.sleep(ms)`: blocks the thread, until the runtime is stopped at the latest.
fn sleep(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let ms = luna_js_num::to_uint32(call.rt.to_number(&arg(args, 0))?);
    call.rt.sleep(f64::from(ms))?;
    Ok(Value::UNDEFINED)
}

/// `$262.agent.monotonicNow()`: the milliseconds since the first call in the process.
fn monotonic_now(_: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let since = EPOCH.get_or_init(Instant::now).elapsed();
    Ok(crate::builtins::number(since.as_millis() as f64))
}

/// Gives the runtime's `$262` its `agent`, of the main script when `index` is `None`.
fn install(rt: &mut Runtime, agents: Arc<Agents>, index: Option<usize>) -> Ref<Role> {
    let role = rt.heap.alloc(Role {
        agents,
        index,
        callback: RefCell::new(Value::UNDEFINED),
    });
    let agent = rt.new_object();
    let functions: [(&str, u32, NativeFn); 8] = [
        ("start", 1, start),
        ("getReport", 0, get_report),
        ("broadcast", 2, broadcast),
        ("report", 1, report),
        ("leaving", 0, leaving),
        ("receiveBroadcast", 1, receive_broadcast),
        ("sleep", 1, sleep),
        ("monotonicNow", 0, monotonic_now),
    ];
    let flags = Flags::WRITABLE.with(Flags::CONFIGURABLE);
    for (name, length, function) in functions {
        let function = rt.native_function(name, length, function, role.clone().into());
        let key = rt.name(name);
        let property = Descriptor::data(function.into(), flags);
        rt.define_own_property(&agent, &key, &property)
            .expect("an ordinary object takes a property");
    }
    let (global, key) = (rt.global(), rt.name("$262"));
    let host = rt.get(&global, key.atom(), &global.clone().into());
    let host = host.ok().and_then(|host| host.to_ref());
    let host = host.expect("the global $262 is an object");
    let key = rt.name("agent");
    let property = Descriptor::data(agent.into(), flags);
    rt.define_own_property(&host, &key, &property)
        .expect("an ordinary object takes a property");
    rt.forgive();
    role
}

impl Host {
    /// Waits for the runtime's pending `waitAsync` promises, running the jobs each queues,
    /// until none is pending or the runtime is stopped.
    pub(crate) fn drain_waits(&mut self) -> Result<(), crate::Exception> {
        while self.rt.has_waits() {
            match self.rt.wait_for_settlement(POLL) {
                true => self.rt.run_jobs()?,
                false => self.rt.charge(0)?,
            }
        }
        Ok(())
    }

    /// Gives `$262`, which [`Host::install_262`] made, its `agent`: the agents this runtime's
    /// script starts, which [`Agents::close`] stops.
    pub(crate) fn install_agents(&mut self) -> Arc<Agents> {
        let agents = Arc::new(Agents::default());
        install(&mut self.rt, agents.clone(), None);
        agents
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_nobody_reads_stop_at_a_bound() {
        let limits = crate::limits::Limits {
            fuel: crate::limits::Fuel::Units(2_000_000),
            ..Default::default()
        };
        let mut host = Host::with_limits(limits);
        host.install_262();
        let agents = host.install_agents();
        let source = "var n = 0;
                      try { for (;;) { $262.agent.report('x'.repeat(1 << 16)); n++; } }
                      catch (e) { print(e.constructor.name, n); }";
        host.run("test.js", source).unwrap();
        assert_eq!(host.take_output(), "RangeError 256\n");
        assert_eq!(agents.lock().reports.len(), 256);
    }
}
