//! Progress bars and job/scan time estimates.

use super::super::PergoApp;
use pergo_core::base::util;
use pergo_core::messages::{ItemState, Mode};
use std::time::Instant;

impl PergoApp {
    /// True while a job or scan is running (drives the progress ticker).
    pub(in crate::gui) fn progress_active(&self) -> bool {
        self.is_busy()
            || self.mode == Mode::Scanning
            || self.installed_scanning
            || self.disk.scanning
            || !self.disk.loading_cache.is_empty()
    }

    /// Record a completed step/item/scan duration sample (EMA-smoothed)
    /// under `key`. The config write is deferred: `drain` saves once when
    /// the app goes idle, instead of writing the whole config per sample.
    pub(super) fn record_duration(&mut self, key: &str, millis: u64) {
        if millis == 0 {
            return;
        }
        let entry = self
            .config
            .task_durations
            .entry(key.to_string())
            .or_insert(millis);
        *entry = (*entry as f32 * 0.6 + millis as f32 * 0.4).round() as u64;
        self.durations_dirty = true;
    }

    /// Write duration samples recorded since the last save, if any.
    pub(super) fn save_durations(&mut self) {
        if self.durations_dirty {
            self.durations_dirty = false;
            self.config.save();
        }
    }

    fn expected_duration(&self, key: &str) -> Option<u64> {
        self.config.task_durations.get(key).copied()
    }

    pub(super) fn step_key(&self) -> String {
        format!("step:{:?}", self.job)
    }

    /// Estimated fraction for one job item identified by (source, id).
    /// Returns (`fraction`, `has_history`): with history the fraction tracks the
    /// expected duration, without it it is the indeterminate creep.
    pub(in crate::gui) fn item_estimate(&self, source: &str, id: &str) -> (f32, bool) {
        let expected = self.expected_duration(&format!("item:{:?}:{}", self.job, source));
        let elapsed = if self
            .item_key
            .as_ref()
            .is_some_and(|(s, i)| s == source && i == id)
        {
            self.item_started
                .map_or(0, |t| t.elapsed().as_millis() as u64)
        } else {
            0
        };
        (
            util::estimated_fraction(elapsed, expected),
            expected.is_some(),
        )
    }

    /// Estimated fraction for the currently running item, when it reports
    /// no fraction of its own. `(fraction, has_history)`.
    pub(in crate::gui) fn current_item_estimate(&self) -> Option<(f32, bool)> {
        let item = self.current_job_item()?;
        match item.state {
            ItemState::Running(Some(f)) => Some((f.clamp(0.0, 1.0), true)),
            ItemState::Running(None) => Some(self.item_estimate(&item.source, &item.id)),
            _ => None,
        }
    }

    /// Interpolated fraction of the current updates-scan step.
    fn scan_step_partial(
        started_at: Option<Instant>,
        step_started: Option<Instant>,
        done: usize,
        expected: Option<u64>,
    ) -> f32 {
        let Some(step_start) = step_started else {
            return 0.0;
        };
        let expected = expected.or_else(|| {
            started_at
                .filter(|_| done > 0)
                .map(|start| (start.elapsed().as_millis() as u64) / done as u64)
        });
        util::estimated_fraction(step_start.elapsed().as_millis() as u64, expected)
    }

    /// Updates-scan progress including the current source's estimated share.
    pub(in crate::gui) fn scan_frac(&self) -> f32 {
        let (cur, tot) = self.scan_progress;
        if tot == 0 {
            return 0.0;
        }
        let partial = Self::scan_step_partial(
            self.upd_scan_started,
            self.upd_step_started,
            cur,
            self.expected_duration("scan-updates"),
        );
        ((cur as f32 + partial) / tot as f32).clamp(0.0, 1.0)
    }

    /// Installed-scan progress including the current source's estimated share.
    pub(in crate::gui) fn installed_scan_frac(&self) -> f32 {
        let (cur, tot) = self.installed_progress;
        if tot == 0 {
            return 0.0;
        }
        let partial = Self::scan_step_partial(
            self.inst_scan_started,
            self.inst_step_started,
            cur,
            self.expected_duration("scan-installed"),
        );
        ((cur as f32 + partial) / tot as f32).clamp(0.0, 1.0)
    }

    /// Overall job progress (0.0..=1.0), including the part of the step or
    /// package that is running now, estimated from elapsed time when the
    /// worker reports no fraction of its own.
    pub(in crate::gui) fn overall_frac(&self) -> f32 {
        let (cur, tot) = self.progress;
        if tot == 0 {
            return 0.0;
        }
        let partial = if let Some(item) = self.current_job_item() {
            match item.state {
                ItemState::Running(Some(f)) => f.clamp(0.0, 1.0),
                ItemState::Running(None) => self.item_estimate(&item.source, &item.id).0,
                _ => 0.0,
            }
        } else if let Some(started) = self.step_started {
            util::estimated_fraction(
                started.elapsed().as_millis() as u64,
                self.expected_duration(&self.step_key()),
            )
        } else {
            0.0
        };
        ((cur as f32 + partial) / tot as f32).clamp(0.0, 1.0)
    }
}
