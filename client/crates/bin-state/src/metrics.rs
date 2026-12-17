//! 实时指标环形缓冲。
//!
//! 1Hz 采样、容量 300（5 分钟窗口）。只做「存 + 算速率」，不做绘图。

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

pub const DEFAULT_CAPACITY: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MetricsTick {
    /// 采样时刻（Unix 毫秒）。
    pub at_ms: u64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Rate {
    pub tx_bps: u64,
    pub rx_bps: u64,
}

#[derive(Debug, Clone)]
pub struct MetricsRing {
    capacity: usize,
    buf: VecDeque<MetricsTick>,
}

impl MetricsRing {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(2),
            buf: VecDeque::with_capacity(capacity.max(2)),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn push(&mut self, tick: MetricsTick) {
        if self.buf.len() == self.capacity {
            self.buf.pop_front();
        }
        self.buf.push_back(tick);
    }

    pub fn last(&self) -> Option<&MetricsTick> {
        self.buf.back()
    }

    pub fn iter(&self) -> impl Iterator<Item = &MetricsTick> {
        self.buf.iter()
    }

    /// 最近两个采样的瞬时速率。计数器回退（实例重启）时返回 0 而不是天文数字。
    pub fn latest_rate(&self) -> Rate {
        if self.buf.len() < 2 {
            return Rate::default();
        }
        let prev = &self.buf[self.buf.len() - 2];
        let last = &self.buf[self.buf.len() - 1];
        let dt_ms = last.at_ms.saturating_sub(prev.at_ms);
        if dt_ms == 0 {
            return Rate::default();
        }
        let factor = 1000.0 / dt_ms as f64;
        let tx = last.tx_bytes.saturating_sub(prev.tx_bytes);
        let rx = last.rx_bytes.saturating_sub(prev.rx_bytes);
        Rate {
            tx_bps: (tx as f64 * factor) as u64,
            rx_bps: (rx as f64 * factor) as u64,
        }
    }

    /// 窗口内平均延迟（忽略缺失采样）。
    pub fn avg_latency(&self) -> Option<f64> {
        let mut sum = 0.0;
        let mut n = 0usize;
        for t in &self.buf {
            if let Some(v) = t.latency_ms {
                if v.is_finite() && v >= 0.0 {
                    sum += v;
                    n += 1;
                }
            }
        }
        if n == 0 {
            None
        } else {
            Some(sum / n as f64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(at_ms: u64, tx: u64, rx: u64) -> MetricsTick {
        MetricsTick {
            at_ms,
            tx_bytes: tx,
            rx_bytes: rx,
            latency_ms: None,
        }
    }

    #[test]
    fn ring_drops_oldest() {
        let mut r = MetricsRing::new(3);
        for i in 0..5 {
            r.push(tick(i * 1000, 0, 0));
        }
        assert_eq!(r.len(), 3);
        assert_eq!(r.last().unwrap().at_ms, 4000);
    }

    #[test]
    fn rate_uses_delta_over_time() {
        let mut r = MetricsRing::new(10);
        r.push(tick(0, 0, 0));
        r.push(tick(1000, 2048, 1024));
        let rate = r.latest_rate();
        assert_eq!(rate.tx_bps, 2048);
        assert_eq!(rate.rx_bps, 1024);
    }

    #[test]
    fn rate_handles_counter_reset() {
        let mut r = MetricsRing::new(10);
        r.push(tick(0, 100_000, 100_000));
        r.push(tick(1000, 10, 10));
        let rate = r.latest_rate();
        assert_eq!(rate.tx_bps, 0, "must not underflow on restart");
    }

    #[test]
    fn rate_is_zero_with_single_sample() {
        let mut r = MetricsRing::new(10);
        r.push(tick(0, 100, 100));
        assert_eq!(r.latest_rate(), Rate::default());
    }

    #[test]
    fn avg_latency_ignores_missing() {
        let mut r = MetricsRing::new(10);
        r.push(MetricsTick {
            at_ms: 0,
            tx_bytes: 0,
            rx_bytes: 0,
            latency_ms: Some(10.0),
        });
        r.push(tick(1000, 0, 0));
        r.push(MetricsTick {
            at_ms: 2000,
            tx_bytes: 0,
            rx_bytes: 0,
            latency_ms: Some(20.0),
        });
        assert_eq!(r.avg_latency(), Some(15.0));
    }
}
