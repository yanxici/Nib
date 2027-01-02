use std::collections::VecDeque;
use std::time::Duration;
use web_time::Instant;

use super::auto_close::AutoClosedPairs;
use crate::input::change::Change;

use super::cursor::CursorSelection;

const MAX_UNDO_TRANSACTIONS: usize = 1000;
const MAX_CHANGES_PER_TRANSACTION: usize = 1000;
pub(super) const MAX_UNDO_BYTES: usize = 32 * 1024 * 1024;

fn change_bytes(change: &Change) -> usize {
    change.old_text.len().saturating_add(change.new_text.len())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditIntent {
    Typing,
    Backspace,
    DeleteForward,
    Atomic,
}

#[derive(Debug)]
struct UndoTransaction {
    intent: EditIntent,
    changes: Vec<Change>,
    /// How many changes the most recently appended batch contributed. A batch
    /// is one logical edit with one change per cursor. Only a following batch
    /// of the same length can coalesce into this transaction.
    last_batch_len: usize,
    /// How many changes were recorded into this transaction. A run of
    /// single-cursor keystrokes is merged into one change, so this, not
    /// `changes.len()`, decides when the transaction is full.
    recorded_changes: usize,
    /// Total UTF-8 byte length of `old_text + new_text` across `changes`.
    bytes: usize,
    /// The cursors as they stood before this transaction, restored on undo.
    selections_before: Option<Vec<CursorSelection>>,
    /// The cursors as they stood after it, restored on redo.
    selections_after: Option<Vec<CursorSelection>>,
    auto_closed_pairs_before: Option<AutoClosedPairs>,
    auto_closed_pairs_after: Option<AutoClosedPairs>,
}

/// A batch of changes being collected between `begin_transaction` and the
/// matching `commit_transaction`.
#[derive(Debug)]
struct PendingTransaction {
    intent: EditIntent,
    changes: Vec<Change>,
    selections_before: Option<Vec<CursorSelection>>,
    selections_after: Option<Vec<CursorSelection>>,
    auto_closed_pairs_before: Option<AutoClosedPairs>,
    auto_closed_pairs_after: Option<AutoClosedPairs>,
}

/// One transaction handed back to be replayed, with the cursors to restore
/// once the changes have been applied.
pub(crate) struct Replay {
    pub(super) changes: Vec<Change>,
    pub(super) selections: Option<Vec<CursorSelection>>,
    pub(super) auto_closed_pairs: Option<AutoClosedPairs>,
}

/// Coordinates undo and redo as explicit editing transactions.
///
/// Each edit first creates a transaction. Compatible adjacent transactions
/// may then coalesce until an explicit boundary is encountered. Callers that
/// perform one logical edit through several changes (IME composition, and any
/// multi-cursor edit) bracket those changes with `begin_transaction` and
/// `commit_transaction`. The bracket nests, so an outer caller can group
/// several already-bracketed edits into one undo entry.
#[derive(Debug)]
pub(crate) struct UndoManager {
    undo_transactions: VecDeque<UndoTransaction>,
    redo_transactions: Vec<UndoTransaction>,
    undo_bytes: usize,
    redo_bytes: usize,
    max_undo_bytes: usize,
    enabled: bool,
    ignoring: bool,
    transaction_depth: usize,
    pending: Option<PendingTransaction>,
    pending_intent: Option<EditIntent>,
    coalescing_boundary: bool,
    last_changed_at: Option<Instant>,
    group_interval: Option<Duration>,
}

impl UndoManager {
    pub(super) fn new() -> Self {
        Self {
            undo_transactions: VecDeque::new(),
            redo_transactions: Vec::new(),
            undo_bytes: 0,
            redo_bytes: 0,
            max_undo_bytes: MAX_UNDO_BYTES,
            enabled: true,
            ignoring: false,
            transaction_depth: 0,
            pending: None,
            pending_intent: None,
            coalescing_boundary: false,
            last_changed_at: None,
            group_interval: None,
        }
    }

    #[cfg(test)]
    fn with_max_bytes(max_undo_bytes: usize) -> Self {
        Self {
            max_undo_bytes,
            ..Self::new()
        }
    }

    fn evict_excess_undo(&mut self, incoming_bytes: usize) {
        while self.undo_bytes.saturating_add(incoming_bytes) > self.max_undo_bytes
            && let Some(evicted) = self.undo_transactions.pop_front()
        {
            self.undo_bytes = self.undo_bytes.saturating_sub(evicted.bytes);
        }
    }

    pub(super) fn set_group_interval(&mut self, interval: Duration) {
        self.group_interval = Some(interval);
    }

    /// The intent requested for the next recorded change, taken by the edit
    /// that records it.
    pub(super) fn take_pending_intent(&mut self) -> Option<EditIntent> {
        self.pending_intent.take()
    }

    /// Request the intent to record the next change with.
    pub(super) fn set_pending_intent(&mut self, intent: EditIntent) {
        self.pending_intent = Some(intent);
    }

    pub(super) fn record_transaction(&mut self, change: Change, intent: EditIntent) -> bool {
        if self.is_ignoring() {
            return false;
        }
        if change.token_delta.is_none()
            && change.old_range == change.new_range
            && change.old_text == change.new_text
        {
            self.break_transaction_coalescing();
            return false;
        }

        match self.pending.as_mut() {
            Some(pending) => pending.changes.push(change),
            None => self.push_batch(vec![change], intent),
        }
        true
    }

    /// Open a transaction whose changes commit as one atomic undo entry.
    pub(super) fn begin_transaction(&mut self) {
        self.begin_transaction_with(EditIntent::Atomic);
    }

    /// Open a transaction that commits with `intent`, so a following batch of
    /// the same intent and shape can coalesce into it. Multi-cursor typing uses
    /// this to group a burst of keystrokes the way single-cursor typing does.
    ///
    /// Only the outermost bracket decides the intent. A nested
    /// `begin_transaction` merely keeps the batch open.
    pub(super) fn begin_transaction_with(&mut self, intent: EditIntent) {
        self.transaction_depth += 1;
        if self.transaction_depth == 1 {
            self.pending = Some(PendingTransaction {
                intent,
                changes: Vec::new(),
                selections_before: None,
                selections_after: None,
                auto_closed_pairs_before: None,
                auto_closed_pairs_after: None,
            });
        }
    }

    pub(super) fn commit_transaction(&mut self) {
        if self.transaction_depth == 0 {
            return;
        }

        self.transaction_depth -= 1;
        if self.transaction_depth > 0 {
            return;
        }

        let Some(pending) = self.pending.take() else {
            return;
        };
        // A composition that ends where it started (typed then canceled) leaves
        // the document untouched and must not become an undo entry.
        if pending.changes.is_empty() || is_noop_batch(&pending.changes) {
            return;
        }
        self.push_batch(pending.changes, pending.intent);
        if let Some(before) = pending.selections_before {
            self.record_selections_before(before);
        }
        if let Some(after) = pending.selections_after {
            self.record_selections_after(after);
        }
        // These snapshots were recorded with the edits. Commit them even when
        // replay has just enabled ignoring to flush an open IME transaction.
        if let Some(transaction) = self.undo_transactions.back_mut() {
            if let Some(before) = pending.auto_closed_pairs_before {
                transaction.auto_closed_pairs_before.get_or_insert(before);
            }
            if let Some(after) = pending.auto_closed_pairs_after {
                transaction.auto_closed_pairs_after = Some(after);
            }
        }
    }

    /// Push one logical edit, which is one or more changes in application
    /// order, onto the undo stack.
    fn push_batch(&mut self, changes: Vec<Change>, intent: EditIntent) {
        if changes.is_empty() {
            return;
        }

        self.redo_transactions.clear();
        self.redo_bytes = 0;
        let batch_bytes = changes
            .iter()
            .map(change_bytes)
            .fold(0usize, usize::saturating_add);
        if batch_bytes > self.max_undo_bytes {
            // An oversized single edit (e.g. a huge replace_all) must not pin
            // twice the file size in memory; drop prior history so undo stays
            // consistent with the new document state.
            self.undo_transactions.clear();
            self.undo_bytes = 0;
            self.coalescing_boundary = true;
            self.last_changed_at = Some(Instant::now());
            return;
        }

        let group_interval_elapsed = self.group_interval.is_some_and(|interval| {
            self.last_changed_at
                .is_some_and(|last_changed_at| last_changed_at.elapsed() > interval)
        });
        let can_coalesce = !self.coalescing_boundary
            && !group_interval_elapsed
            && intent != EditIntent::Atomic
            && self.undo_transactions.back().is_some_and(|previous| {
                previous.intent == intent
                    && previous.last_batch_len == changes.len()
                    && previous.recorded_changes + changes.len() <= MAX_CHANGES_PER_TRANSACTION
                    && previous.bytes.saturating_add(batch_bytes) <= self.max_undo_bytes
                    && is_adjacent_batch(intent, previous.trailing_batch(), &changes)
            });
        self.last_changed_at = Some(Instant::now());

        if can_coalesce {
            let previous = self
                .undo_transactions
                .back_mut()
                .expect("coalescing requires a previous transaction");
            previous.last_batch_len = changes.len();
            previous.recorded_changes += changes.len();
            // Adjacent single-cursor keystrokes form one contiguous insertion.
            // Keep it as one change so undo and redo replay it as a single
            // edit rather than once per keystroke.
            if intent == EditIntent::Typing
                && let [change] = changes.as_slice()
                && let Some(last) = previous.changes.last_mut()
            {
                let old_item_bytes = change_bytes(last);
                last.new_text
                    .truncate(change.old_range.start - last.new_range.start);
                last.new_text.push_str(&change.new_text);
                last.new_range.end = change.new_range.end;
                let new_item_bytes = change_bytes(last);
                previous.bytes = previous
                    .bytes
                    .saturating_sub(old_item_bytes)
                    .saturating_add(new_item_bytes);
                self.undo_bytes = self
                    .undo_bytes
                    .saturating_sub(old_item_bytes)
                    .saturating_add(new_item_bytes);
                self.evict_excess_undo(0);
                return;
            }
            previous.changes.extend(changes);
            previous.bytes = previous.bytes.saturating_add(batch_bytes);
            self.undo_bytes = self.undo_bytes.saturating_add(batch_bytes);
            self.evict_excess_undo(0);
            return;
        }

        self.evict_excess_undo(batch_bytes);
        if self.undo_transactions.len() >= MAX_UNDO_TRANSACTIONS
            && let Some(evicted) = self.undo_transactions.pop_front()
        {
            self.undo_bytes = self.undo_bytes.saturating_sub(evicted.bytes);
        }
        self.undo_transactions.push_back(UndoTransaction {
            intent,
            last_batch_len: changes.len(),
            recorded_changes: changes.len(),
            bytes: batch_bytes,
            changes,
            selections_before: None,
            selections_after: None,
            auto_closed_pairs_before: None,
            auto_closed_pairs_after: None,
        });
        self.undo_bytes = self.undo_bytes.saturating_add(batch_bytes);
        self.coalescing_boundary = intent == EditIntent::Atomic;
    }

    /// Record the cursors around the transaction being built, or around the
    /// most recent one when no bracket is open.
    ///
    /// A transaction keeps the cursors it was entered with, so a coalescing
    /// burst of keystrokes still undoes to where the burst began.
    pub(super) fn record_selections(
        &mut self,
        before: Vec<CursorSelection>,
        after: Vec<CursorSelection>,
    ) {
        if self.is_ignoring() {
            return;
        }
        self.record_selections_before(before);
        self.record_selections_after(after);
    }

    pub(super) fn record_auto_closed_pairs(
        &mut self,
        before: AutoClosedPairs,
        after: AutoClosedPairs,
    ) {
        if self.is_ignoring() {
            return;
        }
        if let Some(pending) = self.pending.as_mut() {
            pending.auto_closed_pairs_before.get_or_insert(before);
        } else if let Some(transaction) = self.undo_transactions.back_mut() {
            transaction.auto_closed_pairs_before.get_or_insert(before);
        }
        self.record_auto_closed_pairs_after(after);
    }

    pub(super) fn record_auto_closed_pairs_after(&mut self, after: AutoClosedPairs) {
        if self.is_ignoring() {
            return;
        }
        if let Some(pending) = self.pending.as_mut() {
            pending.auto_closed_pairs_after = Some(after);
        } else if let Some(transaction) = self.undo_transactions.back_mut() {
            transaction.auto_closed_pairs_after = Some(after);
        }
    }

    fn record_selections_before(&mut self, before: Vec<CursorSelection>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.selections_before.get_or_insert(before);
        } else if let Some(transaction) = self.undo_transactions.back_mut() {
            transaction.selections_before.get_or_insert(before);
        }
    }

    fn record_selections_after(&mut self, after: Vec<CursorSelection>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.selections_after = Some(after);
        } else if let Some(transaction) = self.undo_transactions.back_mut() {
            transaction.selections_after = Some(after);
        }
    }

    /// True while a `begin_transaction` bracket is collecting changes.
    pub(super) fn has_open_transaction(&self) -> bool {
        self.transaction_depth > 0
    }

    pub(super) fn break_transaction_coalescing(&mut self) {
        // While a batch is open the boundary applies to that batch, so never
        // close a bracket the caller still owns.
        if self.transaction_depth == 0 {
            self.commit_all_transactions();
        }
        self.coalescing_boundary = true;
    }

    /// Close every open bracket, committing whatever they collected.
    fn commit_all_transactions(&mut self) {
        if self.transaction_depth == 0 {
            return;
        }
        self.transaction_depth = 1;
        self.commit_transaction();
    }

    pub(super) fn ignoring(&self) -> bool {
        self.ignoring
    }

    pub(super) fn is_ignoring(&self) -> bool {
        self.ignoring || !self.enabled
    }

    /// Disabling history discards both stacks and any open transaction.
    pub(super) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.clear();
        }
    }

    pub(super) fn set_ignoring(&mut self, ignoring: bool) {
        self.ignoring = ignoring;
        if ignoring {
            self.commit_all_transactions();
        }
    }

    /// Toggle `ignoring` without closing or committing open undo/IME transactions.
    pub(crate) fn set_ignoring_without_commit(&mut self, ignoring: bool) {
        self.ignoring = ignoring;
    }

    pub(super) fn clear(&mut self) {
        self.undo_transactions.clear();
        self.redo_transactions.clear();
        self.undo_bytes = 0;
        self.redo_bytes = 0;
        self.transaction_depth = 0;
        self.pending = None;
        self.pending_intent = None;
        self.coalescing_boundary = false;
        self.last_changed_at = None;
    }

    pub(super) fn undo(&mut self) -> Option<Replay> {
        self.commit_all_transactions();
        let transaction = self.undo_transactions.pop_back()?;
        self.undo_bytes = self.undo_bytes.saturating_sub(transaction.bytes);
        self.redo_bytes = self.redo_bytes.saturating_add(transaction.bytes);
        let replay = Replay {
            changes: transaction.changes.iter().rev().cloned().collect(),
            selections: transaction.selections_before.clone(),
            auto_closed_pairs: transaction.auto_closed_pairs_before.clone(),
        };
        self.redo_transactions.push(transaction);
        self.coalescing_boundary = true;
        self.last_changed_at = None;
        Some(replay)
    }

    pub(super) fn redo(&mut self) -> Option<Replay> {
        self.commit_all_transactions();
        let transaction = self.redo_transactions.pop()?;
        self.redo_bytes = self.redo_bytes.saturating_sub(transaction.bytes);
        self.undo_bytes = self.undo_bytes.saturating_add(transaction.bytes);
        let replay = Replay {
            changes: transaction.changes.clone(),
            selections: transaction.selections_after.clone(),
            auto_closed_pairs: transaction.auto_closed_pairs_after.clone(),
        };
        self.undo_transactions.push_back(transaction);
        self.coalescing_boundary = true;
        self.last_changed_at = None;
        Some(replay)
    }

    #[cfg(test)]
    pub(super) fn has_undos(&self) -> bool {
        !self.undo_transactions.is_empty()
    }

    #[cfg(test)]
    pub(super) fn undo_count(&self) -> usize {
        self.undo_transactions.len()
    }
}

impl UndoTransaction {
    /// The changes contributed by the most recent batch, which are the ones a
    /// following batch has to be adjacent to.
    fn trailing_batch(&self) -> &[Change] {
        &self.changes[self.changes.len() - self.last_batch_len..]
    }
}

/// True when a chain of changes that each rewrite the region the previous one
/// produced leaves the document exactly as it was found.
///
/// Changes that do not form such a chain (multi-cursor batches, for one) always
/// report `false`, so this only ever collapses the single-region case.
fn is_noop_batch(changes: &[Change]) -> bool {
    if changes.iter().any(|c| c.token_delta.is_some()) {
        return false;
    }
    let Some(first) = changes.first() else {
        return true;
    };

    let mut last = first;
    for change in &changes[1..] {
        if last.new_range.start != change.old_range.start
            || last.new_range.end != change.old_range.end
        {
            return false;
        }
        last = change;
    }

    first.old_range.start == last.new_range.start
        && first.old_range.end == last.new_range.end
        && first.old_text == last.new_text
}

/// True when every change in `current` continues the change at the same
/// position in `previous`, so the two batches are one editing gesture.
///
/// A batch applies from the highest offset down, so each of its changes is
/// still to be shifted by the ones that follow it before the next batch, made
/// against the settled document, can line up with it.
fn is_adjacent_batch(intent: EditIntent, previous: &[Change], current: &[Change]) -> bool {
    if previous.len() != current.len() {
        return false;
    }

    let mut shifts = vec![0isize; previous.len()];
    let mut shift = 0isize;
    for (index, change) in previous.iter().enumerate().rev() {
        shifts[index] = shift;
        shift += change.new_text.len() as isize - change.old_text.len() as isize;
    }

    previous
        .iter()
        .zip(current)
        .zip(shifts)
        .all(|((previous, current), shift)| is_adjacent(intent, &previous.shifted(shift), current))
}

fn is_adjacent(intent: EditIntent, previous: &Change, current: &Change) -> bool {
    if previous.token_delta.is_some() || current.token_delta.is_some() {
        return false;
    }
    match intent {
        EditIntent::Typing => {
            previous.old_range.is_empty()
                && !previous.new_text.contains(['\n', '\r'])
                && !current.new_text.contains(['\n', '\r'])
                && previous.new_range.start <= current.old_range.start
                && previous.new_range.end == current.old_range.end
        }
        EditIntent::Backspace => {
            previous.new_text.is_empty()
                && current.new_text.is_empty()
                && current.old_range.end == previous.old_range.start
        }
        EditIntent::DeleteForward => {
            previous.new_text.is_empty()
                && current.new_text.is_empty()
                && current.old_range.start == previous.old_range.start
        }
        EditIntent::Atomic => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typing_change(offset: usize, text: &str) -> Change {
        let end = offset + text.len();
        Change::new(offset..offset, "", offset..end, text)
    }

    #[test]
    fn adjacent_typing_transactions_coalesce() {
        let mut manager = UndoManager::new();
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        manager.record_transaction(typing_change(1, "b"), EditIntent::Typing);

        // The run is kept as one insertion, so undo replays a single change.
        assert_eq!(manager.undo().unwrap().changes, [typing_change(0, "ab")]);
        assert!(manager.undo().is_none());
    }

    #[test]
    fn group_interval_coalesces_typing_within_the_interval() {
        let mut manager = UndoManager::new();
        manager.set_group_interval(Duration::from_secs(60));
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        manager.record_transaction(typing_change(1, "b"), EditIntent::Typing);

        assert_eq!(manager.undo().unwrap().changes, [typing_change(0, "ab")]);
        assert!(manager.undo().is_none());
    }

    #[test]
    fn typing_after_the_group_interval_starts_a_new_transaction() {
        let mut manager = UndoManager::new();
        manager.set_group_interval(Duration::from_secs(1));
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        manager.last_changed_at = Some(Instant::now() - Duration::from_secs(2));
        manager.record_transaction(typing_change(1, "b"), EditIntent::Typing);

        assert_eq!(manager.undo().unwrap().changes, [typing_change(1, "b")]);
        assert_eq!(manager.undo().unwrap().changes, [typing_change(0, "a")]);
        assert!(manager.undo().is_none());
    }

    #[test]
    fn explicit_transaction_collects_multiple_changes() {
        let mut manager = UndoManager::new();
        manager.begin_transaction();
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        manager.record_transaction(typing_change(1, "b"), EditIntent::Typing);
        manager.commit_transaction();

        // One undo entry that replays its changes in reverse application
        // order.
        let transaction = manager.undo().unwrap().changes;
        assert_eq!(transaction.len(), 2);
        assert_eq!(transaction[0].new_text, "b");
        assert_eq!(transaction[1].new_text, "a");
        assert!(manager.undo().is_none());
    }

    #[test]
    fn nested_transactions_commit_as_one_entry() {
        let mut manager = UndoManager::new();
        manager.begin_transaction();
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        manager.begin_transaction();
        manager.record_transaction(typing_change(1, "b"), EditIntent::Typing);
        manager.commit_transaction();
        // The inner bracket does not close the transaction.
        assert!(!manager.has_undos());
        manager.record_transaction(typing_change(2, "c"), EditIntent::Typing);
        manager.commit_transaction();

        assert_eq!(manager.undo().unwrap().changes.len(), 3);
        assert!(manager.undo().is_none());
    }

    #[test]
    fn batches_of_the_same_shape_and_intent_coalesce() {
        let mut manager = UndoManager::new();

        // Two cursors typing "a" then "b", as a multi-cursor keystroke burst.
        // A batch applies from the highest offset down, and the second burst
        // sees the offsets the first one left behind.
        manager.begin_transaction_with(EditIntent::Typing);
        manager.record_transaction(typing_change(5, "a"), EditIntent::Typing);
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        manager.commit_transaction();
        manager.begin_transaction_with(EditIntent::Typing);
        manager.record_transaction(typing_change(7, "b"), EditIntent::Typing);
        manager.record_transaction(typing_change(1, "b"), EditIntent::Typing);
        manager.commit_transaction();

        assert_eq!(manager.undo().unwrap().changes.len(), 4);
        assert!(manager.undo().is_none());
    }

    #[test]
    fn a_batch_does_not_coalesce_into_a_differently_shaped_one() {
        let mut manager = UndoManager::new();

        manager.begin_transaction_with(EditIntent::Typing);
        manager.record_transaction(typing_change(5, "a"), EditIntent::Typing);
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        manager.commit_transaction();
        // One cursor left: a single change cannot continue a two-cursor batch.
        manager.record_transaction(typing_change(1, "b"), EditIntent::Typing);

        assert_eq!(manager.undo().unwrap().changes.len(), 1);
        assert_eq!(manager.undo().unwrap().changes.len(), 2);
    }

    #[test]
    fn an_atomic_batch_never_coalesces() {
        let mut manager = UndoManager::new();

        manager.begin_transaction();
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        manager.commit_transaction();
        manager.record_transaction(typing_change(1, "b"), EditIntent::Typing);

        assert_eq!(manager.undo().unwrap().changes.len(), 1);
        assert_eq!(manager.undo().unwrap().changes.len(), 1);
    }

    #[test]
    fn limits_the_number_of_retained_transactions() {
        let mut manager = UndoManager::new();

        for offset in 0..1_100 {
            manager.record_transaction(typing_change(offset, "a"), EditIntent::Atomic);
        }

        for _ in 0..MAX_UNDO_TRANSACTIONS {
            assert!(manager.undo().is_some());
        }
        assert!(manager.undo().is_none());
    }

    #[test]
    fn splits_a_coalesced_transaction_before_its_change_list_grows_too_large() {
        let mut manager = UndoManager::new();

        for offset in 0..1_100 {
            manager.record_transaction(typing_change(offset, "a"), EditIntent::Typing);
        }

        // Each run is merged into one insertion, but the split still happens
        // after the same number of keystrokes.
        assert_eq!(
            manager.undo().unwrap().changes,
            [typing_change(MAX_CHANGES_PER_TRANSACTION, &"a".repeat(100))]
        );
        assert_eq!(
            manager.undo().unwrap().changes,
            [typing_change(0, &"a".repeat(MAX_CHANGES_PER_TRANSACTION))]
        );
        assert!(manager.undo().is_none());
    }

    #[test]
    fn default_undo_byte_budget_is_32_mib() {
        assert_eq!(MAX_UNDO_BYTES, 32 * 1024 * 1024);
    }

    #[test]
    fn evicts_oldest_transactions_to_stay_within_byte_budget() {
        let mut manager = UndoManager::with_max_bytes(25);
        manager.record_transaction(typing_change(0, "1234567890"), EditIntent::Atomic); // 10
        manager.record_transaction(typing_change(10, "abcdefghij"), EditIntent::Atomic); // 20
        assert_eq!(manager.undo_bytes, 20);
        assert_eq!(manager.undo_count(), 2);

        // Adding 10 bytes exceeds 25 -> evicts the oldest entry.
        manager.record_transaction(typing_change(20, "0123456789"), EditIntent::Atomic);
        assert_eq!(manager.undo_bytes, 20);
        assert_eq!(manager.undo_count(), 2);

        // Undo moves bytes to redo, redo moves them back with no drift.
        assert_eq!(manager.undo().unwrap().changes[0].new_text, "0123456789");
        assert_eq!(manager.undo_bytes, 10);
        assert_eq!(manager.redo_bytes, 10);
        assert_eq!(manager.redo().unwrap().changes[0].new_text, "0123456789");
        assert_eq!(manager.undo_bytes, 20);
        assert_eq!(manager.redo_bytes, 0);
        assert_eq!(manager.undo().unwrap().changes[0].new_text, "0123456789");
        assert_eq!(manager.undo().unwrap().changes[0].new_text, "abcdefghij");
        assert!(manager.undo().is_none());
        assert_eq!(manager.undo_bytes, 0);
    }

    #[test]
    fn oversized_single_transaction_drops_history_instead_of_pinning_memory() {
        let mut manager = UndoManager::with_max_bytes(16);
        manager.record_transaction(typing_change(0, "hello"), EditIntent::Atomic);
        assert_eq!(manager.undo_count(), 1);

        let big = Change::new(0..5, "hello", 0..32, &"x".repeat(32));
        manager.record_transaction(big, EditIntent::Atomic);
        assert_eq!(manager.undo_count(), 0);
        assert_eq!(manager.undo_bytes, 0);
        assert_eq!(manager.redo_bytes, 0);
        assert!(manager.undo().is_none());
    }

    #[test]
    fn coalesced_typing_tracks_byte_budget_without_drift_or_underflow() {
        // Coalescing within transaction cap evicts the older atomic entry.
        let mut manager = UndoManager::with_max_bytes(12);
        manager.record_transaction(typing_change(0, "12345"), EditIntent::Atomic); // 5
        manager.record_transaction(typing_change(5, "abcd"), EditIntent::Typing); // 9
        manager.record_transaction(typing_change(9, "efgh"), EditIntent::Typing); // merges to 8, total 13 > 12 -> evicts "12345"
        assert_eq!(manager.undo_bytes, 8);
        assert_eq!(manager.undo_count(), 1);
        assert_eq!(manager.undo().unwrap().changes[0].new_text, "abcdefgh");
        assert!(manager.undo().is_none());
        assert_eq!(manager.undo_bytes, 0);

        // Coalescing that would push the current transaction over budget splits instead.
        let mut split_mgr = UndoManager::with_max_bytes(10);
        split_mgr.record_transaction(typing_change(0, "abcdef"), EditIntent::Typing); // 6
        split_mgr.record_transaction(typing_change(6, "ghijk"), EditIntent::Typing); // 6 + 5 = 11 > 10 -> split & evict "abcdef"
        assert_eq!(split_mgr.undo_bytes, 5);
        assert_eq!(split_mgr.undo_count(), 1);
        assert_eq!(split_mgr.undo().unwrap().changes[0].new_text, "ghijk");
        assert_eq!(split_mgr.undo_bytes, 0);
    }

    #[test]
    fn set_ignoring_without_commit_keeps_open_transaction_alive() {
        let mut manager = UndoManager::new();
        manager.begin_transaction();
        manager.record_transaction(typing_change(0, "a"), EditIntent::Typing);
        assert!(manager.has_open_transaction());
        assert!(!manager.has_undos());

        manager.set_ignoring_without_commit(true);
        assert!(manager.has_open_transaction());
        assert!(!manager.has_undos());
        assert!(!manager.record_transaction(typing_change(1, "X"), EditIntent::Atomic));

        manager.set_ignoring_without_commit(false);
        assert!(manager.has_open_transaction());
        assert!(manager.record_transaction(typing_change(1, "b"), EditIntent::Typing));
        manager.commit_transaction();

        let tx = manager.undo().unwrap().changes;
        assert_eq!(tx.len(), 2);
        assert_eq!(tx[0].new_text, "b");
        assert_eq!(tx[1].new_text, "a");
        assert!(manager.undo().is_none());
    }
}
