//! 崩溃重启退避。
//!
//! 纯函数，不碰进程/时钟，方便单测。策略：1s → 2s → 4s → 8s → 16s，
//! 第 5 次仍失败就置 `faulted(E2003)`，不再无限重启刷日志。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Restart,
    GiveUp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartDecision {
    pub action: Action,
    pub delay_ms: u64,
}

/// 一次崩溃后的完整处置：新的尝试计数 + 要不要重启、等多久。
///
/// ttempts 由调用方存进实例的运行记录里，界面拿它显示「第 N 次重启」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrashPlan {
    pub attempts: u32,
    pub decision: RestartDecision,
}

#[derive(Debug, Clone, Copy)]
pub struct BackoffPolicy {
    pub base_ms: u64,
    pub factor: u64,
    pub max_attempts: u32,
    pub max_ms: u64,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            base_ms: 1_000,
            factor: 2,
            max_attempts: 5,
            max_ms: 32_000,
        }
    }
}

impl BackoffPolicy {
    /// 第 `attempt` 次重启（从 0 计）前的等待时间。
    pub fn delay_ms(&self, attempt: u32) -> u64 {
        let mut delay = self.base_ms;
        let mut i = 0u32;
        while i < attempt {
            // 提前收敛，避免 attempt 极大时变成死循环。
            if delay >= self.max_ms {
                return self.max_ms;
            }
            delay = delay
                .saturating_mul(self.factor.max(1))
                .min(self.max_ms);
            i += 1;
        }
        delay.min(self.max_ms)
    }

    /// 连续崩溃 `attempts` 次后的决策。
    pub fn decide(&self, attempts: u32) -> RestartDecision {
        if attempts >= self.max_attempts {
            RestartDecision {
                action: Action::GiveUp,
                delay_ms: 0,
            }
        } else {
            RestartDecision {
                action: Action::Restart,
                delay_ms: self.delay_ms(attempts),
            }
        }
    }

    /// 进程稳定运行超过该时长后，重启计数归零。
    pub fn stability_window_ms(&self) -> u64 {
        // 稳定 60s 视为「这次崩溃与上次无关」
        60_000
    }

    /// 崩溃后的决策。
    ///
    /// ran_ms 是本次进程存活了多久：超过 [Self::stability_window_ms] 说明它
    /// 曾经正常工作过，前面的崩溃计数与这次无关，从 0 重新数——否则一个每天
    /// 崩一次的实例，第五天就会被判「连续崩溃」而放弃重启。
    pub fn plan_after_crash(&self, attempts: u32, ran_ms: u64) -> CrashPlan {
        let base = if ran_ms >= self.stability_window_ms() {
            0
        } else {
            attempts
        };
        let decision = self.decide(base);
        CrashPlan {
            attempts: if decision.action == Action::Restart {
                base + 1
            } else {
                base
            },
            decision,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_delays() {
        let p = BackoffPolicy::default();
        assert_eq!(p.delay_ms(0), 1_000);
        assert_eq!(p.delay_ms(1), 2_000);
        assert_eq!(p.delay_ms(2), 4_000);
        assert_eq!(p.delay_ms(3), 8_000);
        assert_eq!(p.delay_ms(4), 16_000);
    }

    #[test]
    fn delay_is_capped() {
        let p = BackoffPolicy {
            max_ms: 5_000,
            ..Default::default()
        };
        assert_eq!(p.delay_ms(3), 5_000);
        assert_eq!(p.delay_ms(99), 5_000);
    }

    #[test]
    fn gives_up_after_max_attempts() {
        let p = BackoffPolicy::default();
        assert_eq!(p.decide(4).action, Action::Restart);
        assert_eq!(p.decide(5).action, Action::GiveUp);
        assert_eq!(p.decide(5).delay_ms, 0);
    }

    #[test]
    fn no_overflow_on_large_attempt() {
        let p = BackoffPolicy::default();
        assert!(p.delay_ms(u32::MAX) <= p.max_ms);
    }

    #[test]
    fn crash_plan_counts_up_to_the_cap() {
        let p = BackoffPolicy::default();
        let mut attempts = 0;
        // 连续崩溃：1s、2s、4s、8s、16s，第 6 次崩溃才放弃。
        for (i, expect_ms) in [1_000u64, 2_000, 4_000, 8_000, 16_000].iter().enumerate() {
            let plan = p.plan_after_crash(attempts, 0);
            assert_eq!(plan.decision.action, Action::Restart, "第 {i} 次");
            assert_eq!(plan.decision.delay_ms, *expect_ms);
            assert_eq!(plan.attempts, attempts + 1);
            attempts = plan.attempts;
        }

        let plan = p.plan_after_crash(attempts, 0);
        assert_eq!(plan.decision.action, Action::GiveUp);
        assert_eq!(plan.attempts, attempts, "放弃时计数不再增长");
    }

    #[test]
    fn stable_run_resets_the_crash_streak() {
        let p = BackoffPolicy::default();
        // 已经连崩 4 次，但这次稳定跑了 10 分钟 —— 计数归零，重新从 1s 开始。
        let plan = p.plan_after_crash(4, p.stability_window_ms() + 600_000);
        assert_eq!(plan.decision.action, Action::Restart);
        assert_eq!(plan.decision.delay_ms, 1_000);
        assert_eq!(plan.attempts, 1);
    }
}
