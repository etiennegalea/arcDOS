use std::sync::{Arc, Mutex};

use super::semantic::EmbeddingKind;

#[derive(Clone, Copy, Default)]
pub(super) struct Snapshot {
    pub scanning: bool,
    pub pending_items: u64,
    pub completed_items: u64,
    pub total_items: u64,
    pub semantic_active: bool,
    pub retrying: bool,
}

#[derive(Default)]
struct State {
    snapshot: Snapshot,
    document_retrying: bool,
    observer_failed: bool,
    index_failed: bool,
    counter_failed: bool,
    backfill_failed: bool,
    document_generation: u64,
    semantic: [Option<SemanticProgress>; 2],
}

#[derive(Default)]
struct SemanticProgress {
    active: bool,
    retrying: bool,
    generation: u64,
}

// Updated by background workers. Reading status never acquires the catalog lock
// or performs filesystem/model work, regardless of the number of browsers.
#[derive(Clone)]
pub(super) struct IndexingProgress(Arc<Mutex<State>>);

impl IndexingProgress {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            snapshot: Snapshot {
                scanning: true,
                ..Default::default()
            },
            ..Default::default()
        })))
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        Snapshot {
            semantic_active: state.semantic.iter().flatten().any(|progress| {
                progress.active || progress.generation != state.document_generation
            }),
            retrying: state.document_retrying
                || state.observer_failed
                || state.index_failed
                || state.counter_failed
                || state.backfill_failed
                || state
                    .semantic
                    .iter()
                    .flatten()
                    .any(|progress| progress.retrying),
            ..state.snapshot
        }
    }

    pub fn scanning(&self, scanning: bool) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .snapshot
            .scanning = scanning;
    }

    pub fn observer_failed(&self, failed: bool) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .observer_failed = failed;
    }

    pub fn index_failed(&self, failed: bool) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .index_failed = failed;
    }

    pub fn counter_failed(&self, failed: bool) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .counter_failed = failed;
    }

    pub fn backfill_failed(&self, failed: bool) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .backfill_failed = failed;
    }

    pub fn document_committed(&self) {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        state.document_generation = state.document_generation.wrapping_add(1);
    }

    pub fn documents(&self, total: u64, pending: u64, waiting: bool) {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if (state.snapshot.total_items, state.snapshot.pending_items) != (total, pending.min(total))
        {
            state.document_generation = state.document_generation.wrapping_add(1);
        }
        state.snapshot.total_items = total;
        state.snapshot.pending_items = pending.min(total);
        state.snapshot.completed_items = total.saturating_sub(pending);
        state.document_retrying = waiting;
    }

    pub fn semantic(&self, kind: EmbeddingKind, active: bool, retrying: bool) {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let progress = state.semantic[kind as usize].get_or_insert_with(Default::default);
        progress.active = active;
        progress.retrying = retrying;
    }

    pub fn semantic_disabled(&self, kind: EmbeddingKind) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .semantic[kind as usize] = None;
    }

    pub fn semantic_failed(&self, kind: EmbeddingKind) {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(progress) = &mut state.semantic[kind as usize] {
            progress.active = true;
            progress.retrying = true;
        }
    }

    pub fn document_generation(&self) -> u64 {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .document_generation
    }

    pub fn semantic_pass_complete(&self, kind: EmbeddingKind, generation: u64) {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        state.semantic[kind as usize]
            .get_or_insert_with(Default::default)
            .generation = generation;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_verification_stays_idle_but_an_old_pass_cannot_acknowledge_new_documents() {
        let progress = IndexingProgress::new();
        progress.documents(100, 0, false);
        progress.scanning(false);
        progress.semantic(EmbeddingKind::Text, false, false);
        let verified = progress.document_generation();
        progress.semantic_pass_complete(EmbeddingKind::Text, verified);
        assert!(!progress.snapshot().semantic_active);
        // A metadata change observed after the semantic pass began needs a new
        // complete pass, even if its native indexing has already finished.
        progress.documents(100, 1, false);
        progress.documents(100, 0, false);
        progress.document_committed();
        progress.semantic_pass_complete(EmbeddingKind::Text, verified);
        progress.semantic(EmbeddingKind::Text, false, false);
        assert!(progress.snapshot().semantic_active);
        progress.semantic_pass_complete(EmbeddingKind::Text, progress.document_generation());
        assert!(!progress.snapshot().semantic_active);
        progress.document_committed();
        progress.semantic_pass_complete(EmbeddingKind::Text, verified);
        assert!(
            progress.snapshot().semantic_active,
            "a same-count commit cannot hide behind sampled totals"
        );
    }

    #[test]
    fn pending_retries_and_independent_workers_never_report_completion_early() {
        let progress = IndexingProgress::new();
        assert!(progress.snapshot().scanning);
        progress.documents(10, 4, false);
        progress.scanning(false);
        let snapshot = progress.snapshot();
        assert_eq!(
            (
                snapshot.total_items,
                snapshot.completed_items,
                snapshot.pending_items
            ),
            (10, 6, 4)
        );
        progress.semantic(EmbeddingKind::Text, true, true);
        progress.documents(10, 0, false);
        assert!(progress.snapshot().semantic_active);
        assert!(progress.snapshot().retrying);
        progress.documents(11, 1, true);
        progress.semantic(EmbeddingKind::Text, false, false);
        assert!(progress.snapshot().retrying);
        assert_eq!(progress.snapshot().completed_items, 10);
        progress.documents(11, 0, false);
        progress.semantic_pass_complete(EmbeddingKind::Text, progress.document_generation());
        assert!(!progress.snapshot().retrying);
        assert!(!progress.snapshot().semantic_active);
        progress.backfill_failed(true);
        progress.observer_failed(false);
        progress.documents(11, 0, false);
        assert!(
            progress.snapshot().retrying,
            "a successful scan cannot clear a failed extraction backfill"
        );
        progress.backfill_failed(false);
        assert!(!progress.snapshot().retrying);
    }
}
