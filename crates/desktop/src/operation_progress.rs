//! Small presentation state machine: no inferred total, no fake completion,
//! no cancellation regression when a previously queued worker update arrives.
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Writing,
    Verifying,
    Finalizing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Report {
    pub phase: Phase,
    pub records: u64,
    pub total: Option<u64>,
}

impl Report {
    fn known_total(self) -> Option<u64> {
        self.total.filter(|&n| n > 0 && self.records <= n)
    }

    pub(crate) fn percent(self) -> Option<f32> {
        self.known_total()
            .map(|n| (100. * self.records as f64 / n as f64) as f32)
    }

    pub(crate) fn status(self) -> String {
        let phase = match self.phase {
            Phase::Writing => "Writing",
            Phase::Verifying => "Verifying",
            Phase::Finalizing => "Finalizing",
        };
        if let Some(total) = self.known_total() {
            format!("{phase} · {} of {total} records", self.records)
        } else {
            let unit = if self.records == 1 {
                "record"
            } else {
                "records"
            };
            format!("{phase} · {} {unit}", self.records)
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct OperationProgress {
    cancelling: bool,
    shown: Option<Report>,
    pending: Option<Report>,
    last_update: Duration,
}

impl OperationProgress {
    pub(crate) fn cancelling(&self) -> bool {
        self.cancelling
    }

    /// Returns true exactly once; the worker's terminal receipt, not the UI,
    /// establishes whether cancellation succeeded or completion won the race.
    pub(crate) fn request_cancel(&mut self) -> bool {
        if self.cancelling {
            return false;
        }
        self.cancelling = true;
        self.pending = None;
        true
    }

    pub(crate) fn percent(&self) -> Option<f32> {
        if self.cancelling {
            None
        } else {
            self.shown.and_then(Report::percent)
        }
    }

    /// Coalesce record updates, announcing at most once per second within a
    /// phase; phase changes are immediate. Flush a pending event on later
    /// polling ticks even when the worker has not emitted another event.
    pub(crate) fn tick(&mut self, next: Option<Report>, now: Duration) -> Option<String> {
        if self.cancelling {
            return None;
        }
        if let Some(report) = next {
            self.pending = Some(report);
        }
        let report = self.pending?;
        if self.shown == Some(report) {
            self.pending = None;
            return None;
        }
        let same_phase = self.shown.is_some_and(|p| p.phase == report.phase);
        if same_phase && now.saturating_sub(self.last_update) < Duration::from_secs(1) {
            return None;
        }
        self.pending = None;
        self.shown = Some(report);
        self.last_update = now;
        Some(report.status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn report(phase: Phase, records: u64, total: Option<u64>) -> Report {
        Report {
            phase,
            records,
            total,
        }
    }
    #[test]
    fn known_phase_counts_only_and_no_overrun_or_fake_completion() {
        assert_eq!(report(Phase::Writing, 1, None).percent(), None);
        assert_eq!(report(Phase::Verifying, 1, Some(0)).percent(), None);
        assert_eq!(report(Phase::Verifying, 5, Some(4)).percent(), None);
        assert_eq!(report(Phase::Verifying, 1, Some(4)).percent(), Some(25.));
        assert_eq!(report(Phase::Finalizing, 4, None).percent(), None);
    }
    #[test]
    fn progress_is_coalesced_and_phase_transition_is_immediate() {
        let mut p = OperationProgress::default();
        let ms = Duration::from_millis;
        assert_eq!(
            p.tick(Some(report(Phase::Writing, 1, None)), ms(0))
                .as_deref(),
            Some("Writing · 1 record")
        );
        assert!(
            p.tick(Some(report(Phase::Writing, 2, None)), ms(100))
                .is_none()
        );
        assert!(
            p.tick(Some(report(Phase::Writing, 3, None)), ms(200))
                .is_none()
        );
        assert_eq!(
            p.tick(None, ms(1000)).as_deref(),
            Some("Writing · 3 records")
        );
        assert!(p.tick(None, ms(1100)).is_none());
        assert_eq!(
            p.tick(Some(report(Phase::Verifying, 0, Some(3))), ms(1200))
                .as_deref(),
            Some("Verifying · 0 of 3 records")
        );
        assert_eq!(p.percent(), Some(0.));
    }
    #[test]
    fn cancel_latches_and_discards_current_late_and_pending_updates() {
        let mut p = OperationProgress::default();
        let ms = Duration::from_millis;
        p.tick(Some(report(Phase::Verifying, 1, Some(4))), ms(0));
        p.tick(Some(report(Phase::Verifying, 2, Some(4))), ms(100));
        assert!(p.request_cancel());
        assert!(!p.request_cancel());
        assert!(p.cancelling());
        assert_eq!(p.percent(), None);
        assert!(p.tick(None, ms(1100)).is_none());
        assert!(
            p.tick(Some(report(Phase::Finalizing, 4, None)), ms(1200))
                .is_none()
        );
        assert!(!OperationProgress::default().cancelling());
    }
}
