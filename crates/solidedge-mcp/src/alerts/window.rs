// SPDX-License-Identifier: MIT OR Apache-2.0
//! The parts of the guard that talk to Solid Edge, all on tokio's blocking pool.
//!
//! - [`Switch`]: reading and setting `DisplayAlerts`; the backend, or a fake in tests.
//! - [`AlertsState`]: the turns of the write calls, and whether a restore is owed.
//! - [`restore`] and [`turn_off`]: one set and one read back each.
//! - [`OffWindow`]: the span of a call with alerts off. One blocking task turns them off, waits
//!   until the call ends and turns them on again. It waits on a channel whose sender the call
//!   holds, so the call ending normally, returning early, being cancelled or panicking all wake
//!   it the same way, and the restore cannot be skipped. The task also holds the call's turn
//!   until alerts are on again, so no other write call runs while they are off.
//! - [`restore_on_exit`]: the best-effort restore when the server shuts down.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock, oneshot};

use super::guard::{AlertsArg, Fix};
use super::text;
use crate::backend::{Backend, BackendError};

/// Reading and setting `DisplayAlerts`. Calls block; the guard makes them on the blocking pool.
pub(crate) trait Switch: Send + Sync {
    /// Whether alerts are on, without attaching: `None` when not attached.
    fn read(&self) -> Result<Option<bool>, BackendError>;
    /// Turn alerts on or off.
    fn write(&self, on: bool) -> Result<(), BackendError>;
    /// How long a call waits for its turn: one call timeout.
    fn wait_limit(&self) -> Duration;
}

/// The [`Switch`] of a [`Backend`].
#[derive(Debug)]
pub(crate) struct BackendSwitch(pub(crate) Arc<dyn Backend>);

impl Switch for BackendSwitch {
    fn read(&self) -> Result<Option<bool>, BackendError> {
        self.0.alerts()
    }

    fn write(&self, on: bool) -> Result<(), BackendError> {
        self.0.set_alerts(on)
    }

    fn wait_limit(&self) -> Duration {
        self.0.call_timeout()
    }
}

/// What the guard keeps between calls: whose turn it is, and whether a restore is owed (one
/// failed and no read has shown alerts on since).
#[derive(Debug, Default)]
pub(crate) struct AlertsState {
    turns: Arc<RwLock<()>>,
    owed: AtomicBool,
}

impl AlertsState {
    /// Whether a restore failed and no read has shown alerts on since.
    pub(crate) fn is_owed(&self) -> bool {
        self.owed.load(Ordering::SeqCst)
    }

    /// Remember how a restore went.
    pub(crate) fn record(&self, fix: &Fix) {
        match fix {
            Fix::Untouched => {}
            Fix::Restored => self.owed.store(false, Ordering::SeqCst),
            Fix::Failed(_) => self.owed.store(true, Ordering::SeqCst),
        }
    }

    /// A read showed alerts on: nothing is owed.
    pub(crate) fn settle(&self) {
        self.owed.store(false, Ordering::SeqCst);
    }

    /// A call's turn: shared with the other calls that leave alerts on, alone for a call that
    /// turns them off. Waits at most `limit`.
    ///
    /// # Errors
    ///
    /// The refusal text when the turn did not come in time.
    pub(crate) async fn take_turn(&self, ask: AlertsArg, limit: Duration) -> Result<Turn, String> {
        let turns = Arc::clone(&self.turns);
        match ask {
            AlertsArg::On => match tokio::time::timeout(limit, turns.read_owned()).await {
                Ok(shared) => Ok(Turn { _shared: Some(shared), _alone: None }),
                Err(_) => Err(text::BUSY_WITH_ALERTS_OFF.to_owned()),
            },
            AlertsArg::Off => match tokio::time::timeout(limit, turns.write_owned()).await {
                Ok(alone) => Ok(Turn { _shared: None, _alone: Some(alone) }),
                Err(_) => Err(text::BUSY_WITH_OTHERS.to_owned()),
            },
        }
    }
}

/// A write call's turn, given back when dropped.
pub(crate) struct Turn {
    _shared: Option<OwnedRwLockReadGuard<()>>,
    _alone: Option<OwnedRwLockWriteGuard<()>>,
}

/// Run `work` with the switch on tokio's blocking pool and wait for it; `None` when the task
/// stopped (panicked).
pub(crate) async fn blocking<T: Send + 'static>(
    switch: &Arc<dyn Switch>,
    work: impl FnOnce(&dyn Switch) -> T + Send + 'static,
) -> Option<T> {
    let switch = Arc::clone(switch);
    tokio::task::spawn_blocking(move || work(switch.as_ref())).await.ok()
}

/// Turn alerts on and read them back.
pub(crate) fn restore(switch: &dyn Switch) -> Fix {
    if let Err(error) = switch.write(true) {
        return Fix::Failed(text::reason(&error));
    }
    match switch.read() {
        Ok(Some(true)) => Fix::Restored,
        Ok(Some(false)) => Fix::Failed(text::STILL_OFF.to_owned()),
        Ok(None) => Fix::Failed(text::NOT_ATTACHED.to_owned()),
        Err(error) => Fix::Failed(text::reason(&error)),
    }
}

/// Why alerts are not off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotOff {
    /// Why, for the refusal.
    pub(crate) reason: String,
    /// Whether the set was sent (then a restore follows, as it may have taken).
    pub(crate) sent: bool,
}

/// Turn alerts off and read them back.
///
/// # Errors
///
/// Why they are not off.
pub(crate) fn turn_off(switch: &dyn Switch) -> Result<(), NotOff> {
    if let Err(error) = switch.write(false) {
        // Only a Solid Edge that is not running surely took nothing; a timeout or a failure
        // may have turned alerts off, so the restore runs.
        let sent = !text::is_not_running(&error);
        return Err(NotOff { reason: text::reason(&error), sent });
    }
    let reason = match switch.read() {
        Ok(Some(false)) => return Ok(()),
        Ok(Some(true)) => text::STILL_ON.to_owned(),
        Ok(None) => text::NOT_ATTACHED.to_owned(),
        Err(error) => text::reason(&error),
    };
    Err(NotOff { reason, sent: true })
}

/// What the blocking task of an [`OffWindow`] owns.
struct Keeper {
    switch: Arc<dyn Switch>,
    state: Arc<AlertsState>,
    _turn: Turn,
}

/// The channels between an [`OffWindow`] and its task, the task's ends.
struct Ends {
    turned: oneshot::Sender<Result<(), NotOff>>,
    done: oneshot::Receiver<()>,
    restored: oneshot::Sender<Fix>,
}

impl Keeper {
    /// Turn alerts off, wait until the call ends (or is dropped), turn them on again. A
    /// restore whose answer nobody waits for any more is reported on stderr when it fails.
    fn run(self, ends: Ends) {
        let off = turn_off(self.switch.as_ref());
        let (is_off, sent) = match &off {
            Ok(()) => (true, true),
            Err(not) => (false, not.sent),
        };
        // The call may be gone already; the restore below runs either way.
        let _ = ends.turned.send(off);
        if is_off {
            // Woken by `OffWindow::close`, or by its sender being dropped with the call.
            let _ = ends.done.blocking_recv();
        }
        let fix = if sent { restore(self.switch.as_ref()) } else { Fix::Untouched };
        self.state.record(&fix);
        if let Err(Fix::Failed(why)) = ends.restored.send(fix) {
            text::warn(&text::not_restored(&why));
        }
    }
}

/// The span of a call with alerts off (see the module notes).
#[derive(Debug)]
pub(crate) struct OffWindow {
    done: oneshot::Sender<()>,
    restored: oneshot::Receiver<Fix>,
}

/// Why a window did not open: alerts are not off, and what the clean-up restore found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotOpened {
    /// Why alerts are not off.
    pub(crate) reason: String,
    /// The restore after a set that was sent but not confirmed; untouched otherwise.
    pub(crate) cleanup: Fix,
}

impl OffWindow {
    /// Start the task with the call's `turn` and wait until alerts are off.
    ///
    /// # Errors
    ///
    /// When they could not be turned off; the call must then not run.
    pub(crate) async fn open(
        switch: Arc<dyn Switch>,
        state: Arc<AlertsState>,
        turn: Turn,
    ) -> Result<Self, NotOpened> {
        let (turned, turned_rx) = oneshot::channel();
        let (done, done_rx) = oneshot::channel();
        let (restored_tx, restored) = oneshot::channel();
        let keeper = Keeper { switch, state: Arc::clone(&state), _turn: turn };
        let ends = Ends { turned, done: done_rx, restored: restored_tx };
        // Detached on purpose: the task outlives this future when the call is dropped.
        drop(tokio::task::spawn_blocking(move || keeper.run(ends)));
        match turned_rx.await {
            Ok(Ok(())) => Ok(Self { done, restored }),
            Ok(Err(not)) => {
                drop(done);
                Err(NotOpened { reason: not.reason, cleanup: received(restored, &state).await })
            }
            Err(_) => {
                state.record(&Fix::Failed(text::STOPPED.to_owned()));
                Err(NotOpened { reason: text::STOPPED.to_owned(), cleanup: Fix::Untouched })
            }
        }
    }

    /// The call ended: turn alerts on again and say how that went.
    pub(crate) async fn close(self, state: &AlertsState) -> Fix {
        let Self { done, restored } = self;
        // The task may have stopped; then `received` says so.
        let _ = done.send(());
        received(restored, state).await
    }
}

/// The task's restore, or a failure when the task stopped without one.
async fn received(restored: oneshot::Receiver<Fix>, state: &AlertsState) -> Fix {
    match restored.await {
        Ok(fix) => fix,
        Err(_) => {
            let fix = Fix::Failed(text::STOPPED.to_owned());
            state.record(&fix);
            fix
        }
    }
}

/// Turn alerts on when they are off, as the server shuts down cleanly. Best effort: it waits
/// at most one call timeout, never attaches (a backend that is not attached has nothing to
/// turn on), and a failure is a warning on stderr.
pub(crate) async fn restore_on_exit(backend: Arc<dyn Backend>) {
    let limit = backend.call_timeout();
    let work = tokio::task::spawn_blocking(move || ensure_on(backend.as_ref()));
    let why = match tokio::time::timeout(limit, work).await {
        Ok(Ok(Ok(()))) => return,
        Ok(Ok(Err(why))) => why,
        Ok(Err(_)) => text::STOPPED.to_owned(),
        Err(_) => format!("no answer within {} ms", limit.as_millis()),
    };
    text::warn(&format!("DisplayAlerts could not be turned back on at shutdown ({why})."));
}

/// Turn alerts on when a read shows them off.
fn ensure_on(backend: &dyn Backend) -> Result<(), String> {
    match backend.alerts() {
        Ok(Some(false)) => backend.set_alerts(true).map_err(|e| text::reason(&e)),
        Ok(Some(true) | None) => Ok(()),
        Err(error) if text::is_gone(&error) => Ok(()),
        Err(error) => Err(text::reason(&error)),
    }
}
