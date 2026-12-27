//! Fixed-capacity live MiB/s throughput tracker for MetaPouch operations.

use std::collections::VecDeque;

const MAX_SAMPLES: usize = 120;

/// Fixed-capacity ring buffer tracking live and peak MiB/s throughput.
#[derive(Default)]
pub struct ThroughputChart {
    samples: VecDeque<f64>,
    peak: f64,
}

impl ThroughputChart {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.peak = 0.0;
    }

    pub fn push(&mut self, mb_s: f64) {
        if !mb_s.is_finite() || mb_s < 0.0 {
            return;
        }
        if self.samples.len() >= MAX_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(mb_s);
        if mb_s > self.peak {
            self.peak = mb_s;
        }
    }

    #[must_use]
    pub fn peak(&self) -> f64 {
        self.peak
    }
}
