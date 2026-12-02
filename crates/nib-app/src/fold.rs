use std::collections::HashSet;

use nib_syntax::{FoldRange, FoldResponse};

#[cfg(test)]
use nib_syntax::FoldKind;

#[derive(Default)]
pub struct FoldState {
    pub generation: u64,
    pub requested_revision: u64,
    pub loaded_revision: Option<u64>,
    pub pending: bool,
    pub parse_ms: f64,
    pub ranges: Vec<FoldRange>,
    pub collapsed: HashSet<usize>,
    pub serial: u64,
}

impl FoldState {
    pub fn apply(&mut self, response: FoldResponse, line_count: usize) {
        if response.generation != self.generation {
            return;
        }
        self.ranges = response
            .ranges
            .into_iter()
            .filter(|range| range.start_line < line_count && range.end_line < line_count)
            .collect();
        let starts: HashSet<usize> = self.ranges.iter().map(|range| range.start_line).collect();
        self.collapsed.retain(|line| starts.contains(line));
        self.loaded_revision = Some(response.revision);
        self.requested_revision = response.revision;
        self.pending = false;
        self.parse_ms = response.parse_ms;
        self.serial = self.serial.wrapping_add(1);
    }

    pub fn any_collapsed(&self) -> bool {
        !self.collapsed.is_empty()
    }

    pub fn range_starting_at(&self, line: usize) -> Option<&FoldRange> {
        let index = self.ranges.partition_point(|range| range.start_line < line);
        let first = self.ranges.get(index)?;
        if first.start_line != line {
            return None;
        }
        let mut best = first;
        for range in self.ranges[index + 1..].iter() {
            if range.start_line != line {
                break;
            }
            if range.end_line > best.end_line {
                best = range;
            }
        }
        Some(best)
    }

    pub fn is_collapsed(&self, line: usize) -> bool {
        self.collapsed.contains(&line)
    }

    pub fn toggle(&mut self, line: usize) -> bool {
        if self.range_starting_at(line).is_none() {
            return false;
        }
        if !self.collapsed.remove(&line) {
            self.collapsed.insert(line);
        }
        self.serial = self.serial.wrapping_add(1);
        true
    }

    pub fn collapse_all(&mut self) -> bool {
        let before = self.collapsed.len();
        self.collapsed
            .extend(self.ranges.iter().map(|range| range.start_line));
        let changed = self.collapsed.len() != before;
        if changed {
            self.serial = self.serial.wrapping_add(1);
        }
        changed
    }

    pub fn expand_all(&mut self) -> bool {
        let changed = !self.collapsed.is_empty();
        self.collapsed.clear();
        if changed {
            self.serial = self.serial.wrapping_add(1);
        }
        changed
    }

    /// Expand every range containing `line`, including its hidden tail.
    pub fn auto_expand(&mut self, line: usize) -> bool {
        let starts: Vec<usize> = self
            .collapsed
            .iter()
            .copied()
            .filter(|start| {
                self.range_starting_at(*start)
                    .is_some_and(|range| *start < line && line <= range.end_line)
            })
            .collect();
        let changed = !starts.is_empty();
        for start in starts {
            self.collapsed.remove(&start);
        }
        if changed {
            self.serial = self.serial.wrapping_add(1);
        }
        changed
    }

    pub fn hidden_lines(&self, line_count: usize) -> Vec<bool> {
        let mut hidden = vec![false; line_count];
        if self.collapsed.is_empty() {
            return hidden;
        }
        let mut intervals: Vec<(usize, usize)> = self
            .ranges
            .iter()
            .filter(|range| self.collapsed.contains(&range.start_line))
            .map(|range| (range.start_line, range.end_line))
            .collect();
        intervals.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(intervals.len());
        for (start, end) in intervals {
            if let Some(last) = merged.last_mut() {
                if start <= last.1 {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            merged.push((start, end));
        }
        for (start, end) in merged {
            let from = start.saturating_add(1).min(line_count);
            let to = end.saturating_add(1).min(line_count);
            hidden[from..to].fill(true);
        }
        hidden
    }

    pub fn is_current(&self, revision: u64) -> bool {
        self.loaded_revision == Some(revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> FoldState {
        FoldState {
            ranges: vec![
                FoldRange {
                    start_line: 1,
                    end_line: 4,
                    kind: FoldKind::Function,
                    depth: 0,
                },
                FoldRange {
                    start_line: 2,
                    end_line: 3,
                    kind: FoldKind::Block,
                    depth: 1,
                },
                FoldRange {
                    start_line: 7,
                    end_line: 9,
                    kind: FoldKind::Type,
                    depth: 0,
                },
            ],
            ..FoldState::default()
        }
    }

    #[test]
    fn collapsing_hides_tail_but_keeps_header() {
        let mut folds = state();
        assert!(folds.toggle(1));
        assert_eq!(
            folds.hidden_lines(11),
            vec![false, false, true, true, true, false, false, false, false, false, false]
        );
        assert!(folds.is_collapsed(1));
        assert!(folds.auto_expand(3));
        assert!(!folds.hidden_lines(11).into_iter().any(|hidden| hidden));
    }

    #[test]
    fn nested_and_adjacent_ranges_merge_without_hiding_visible_headers() {
        let mut folds = state();
        folds.collapsed.insert(1);
        folds.collapsed.insert(2);
        folds.collapsed.insert(7);
        let hidden = folds.hidden_lines(11);
        assert!(!hidden[1]);
        assert!(!hidden[7]);
        assert!(hidden[2] && hidden[3] && hidden[4]);
        assert!(hidden[8] && hidden[9]);
        assert_eq!(folds.collapsed.len(), 3);
        assert!(folds.expand_all());
        assert!(!folds.any_collapsed());
    }

    #[test]
    fn truly_adjacent_ranges_keep_the_next_header_visible() {
        let mut folds = FoldState {
            ranges: vec![
                FoldRange {
                    start_line: 1,
                    end_line: 3,
                    kind: FoldKind::Block,
                    depth: 0,
                },
                FoldRange {
                    start_line: 4,
                    end_line: 6,
                    kind: FoldKind::Block,
                    depth: 0,
                },
            ],
            ..FoldState::default()
        };
        folds.collapsed.insert(1);
        folds.collapsed.insert(4);
        let hidden = folds.hidden_lines(8);
        assert!(!hidden[1]);
        assert!(!hidden[4]);
        assert!(hidden[2] && hidden[3]);
        assert!(hidden[5] && hidden[6]);
    }

    #[test]
    fn duplicate_start_lines_use_the_longest_range() {
        let mut folds = FoldState {
            ranges: vec![
                FoldRange {
                    start_line: 2,
                    end_line: 3,
                    kind: FoldKind::Block,
                    depth: 0,
                },
                FoldRange {
                    start_line: 2,
                    end_line: 8,
                    kind: FoldKind::Block,
                    depth: 1,
                },
            ],
            ..FoldState::default()
        };
        folds.collapsed.insert(2);
        assert_eq!(
            folds.range_starting_at(2).map(|range| range.end_line),
            Some(8)
        );
        let hidden = folds.hidden_lines(10);
        assert!(hidden[3..=8].iter().all(|value| *value));
    }
}
