//! A reader that follows a set of Change Logs: it owns the cursors, dedupes what it reports,
//! and says when it has to look at everything again.

use std::collections::HashSet;

use crate::component::ComponentId;
use crate::entity::Entity;
use crate::registry::{BlobId, ChangeCursor, ChangeKind, Registry};

/// Which Change Log a reader follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeLogKey {
    Component(ComponentId),
    Blob(BlobId),
}

/// What a poll found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Poll<T> {
    /// The feed was not following its logs yet, or a log dropped entries the feed had not read:
    /// the caller has to look at every entity it cares about.
    Missed,
    /// Nothing was logged since the last poll.
    Nothing,
    /// The changes since the last poll.
    Changed(T),
}

/// Follows the Change Logs a caller names on its first poll.
#[derive(Default)]
pub struct ChangeFeed {
    cursors: Option<Vec<ChangeCursor>>,
}

impl ChangeFeed {
    /// The entities changed since the last poll, each once, in log order. `logs` names the
    /// Change Logs to follow; it is asked on the first poll and again after a log dropped entries
    /// the feed had not read, so it must be cheap and idempotent.
    pub fn poll(
        &mut self,
        registry: &mut Registry,
        logs: impl FnOnce(&mut Registry) -> Vec<ChangeLogKey>,
    ) -> Poll<Vec<Entity>> {
        let poll = self.read(registry, logs, |registry, cursors| {
            let mut all = Vec::new();
            for c in cursors.iter_mut() {
                all.extend_from_slice(registry.read_changes(c)?);
            }
            Some(all)
        });
        match poll {
            Poll::Changed(all) => {
                let mut seen = HashSet::with_capacity(all.len());
                Poll::Changed(all.into_iter().filter(|e| seen.insert(*e)).collect())
            }
            other => other,
        }
    }

    /// The changes since the last poll with their kinds, in log order; an entity that changed
    /// several times appears once per change, so a reader sees every transition.
    pub fn poll_kinds(
        &mut self,
        registry: &mut Registry,
        logs: impl FnOnce(&mut Registry) -> Vec<ChangeLogKey>,
    ) -> Poll<Vec<(Entity, ChangeKind)>> {
        self.read(registry, logs, |registry, cursors| {
            let mut all = Vec::new();
            for c in cursors.iter_mut() {
                all.extend(registry.read_change_kinds(c)?);
            }
            Some(all)
        })
    }

    /// Reads every log through `read`, restarts the cursors when one of them dropped entries,
    /// and reports an empty read as [`Poll::Nothing`].
    fn read<T>(
        &mut self,
        registry: &mut Registry,
        logs: impl FnOnce(&mut Registry) -> Vec<ChangeLogKey>,
        read: impl FnOnce(&Registry, &mut [ChangeCursor]) -> Option<Vec<T>>,
    ) -> Poll<Vec<T>> {
        let Some(mut cursors) = self.cursors.take() else {
            self.start(registry, logs);
            return Poll::Missed;
        };
        let read = read(registry, &mut cursors);
        self.cursors = Some(cursors);
        match read {
            None => {
                self.start(registry, logs);
                Poll::Missed
            }
            Some(items) if items.is_empty() => Poll::Nothing,
            Some(items) => Poll::Changed(items),
        }
    }

    /// Starts the cursors at each log's end now: nothing counts as changed yet, whatever
    /// happened before. Use it when a reader has just built the whole state it follows.
    pub fn start(
        &mut self,
        registry: &mut Registry,
        logs: impl FnOnce(&mut Registry) -> Vec<ChangeLogKey>,
    ) {
        self.cursors = Some(
            logs(registry)
                .into_iter()
                .map(|key| match key {
                    ChangeLogKey::Component(id) => registry.track_changes(id),
                    ChangeLogKey::Blob(id) => registry.track_blob_changes(id),
                })
                .collect(),
        );
    }
}
