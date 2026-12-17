use serde::{Deserialize, Serialize};

pub const MIN_BURST_BYTES: u64 = 16 * 1024;
pub const MAX_BURST_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_CHUNK_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficPeriod {
    Daily,
    Monthly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverQuotaPolicy {
    Block,
}

impl Default for OverQuotaPolicy {
    fn default() -> Self {
        Self::Block
    }
}

fn default_version() -> u64 {
    1
}

fn default_over_quota() -> OverQuotaPolicy {
    OverQuotaPolicy::Block
}

/// 单个房间的强制策略。
///
/// 方向以房间成员为视角：
/// - `upload_bps`：成员 → 网关（发往其他成员）的聚合字节速率上限；
/// - `download_bps`：网关 → 成员的聚合字节速率上限；
/// - `quota_bytes`：一个周期内上行字节与下行字节之和的上限（中继流量按单向经过网关的字节计一次）。
///
/// 所有字段为 `None` 表示不限，与产品“初始默认没有任何限制”一致。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomPolicy {
    pub room_id: String,
    #[serde(default = "default_version")]
    pub version: u64,
    #[serde(default)]
    pub upload_bps: Option<u64>,
    #[serde(default)]
    pub download_bps: Option<u64>,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
    #[serde(default)]
    pub quota_period: Option<TrafficPeriod>,
    #[serde(default = "default_over_quota")]
    pub over_quota: OverQuotaPolicy,
}

impl RoomPolicy {
    pub fn unlimited(room_id: impl Into<String>) -> Self {
        Self {
            room_id: room_id.into(),
            version: default_version(),
            upload_bps: None,
            download_bps: None,
            quota_bytes: None,
            quota_period: None,
            over_quota: default_over_quota(),
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.room_id.trim().is_empty() {
            return Err("room_id 不能为空");
        }
        if self.upload_bps == Some(0) || self.download_bps == Some(0) {
            return Err("速率上限必须大于 0 字节每秒");
        }
        match (self.quota_bytes, self.quota_period) {
            (Some(0), _) => return Err("流量额度必须大于 0 字节"),
            (Some(bytes), None) => {
                let _ = bytes;
                return Err("设置流量额度时必须指定额度周期");
            }
            (Some(bytes), Some(_)) if bytes > i64::MAX as u64 => {
                return Err("流量额度超出 SQLite 整数上限");
            }
            (None, Some(_)) => return Err("未设置流量额度时不应指定额度周期"),
            _ => {}
        }
        Ok(())
    }
}

/// 令牌桶容量：1 秒流量，夹在 16 KiB..16 MiB 之间，避免小速率下过度突发与大速率下过大缓冲。
pub fn burst_bytes_for(rate_bps: u64) -> u64 {
    rate_bps.clamp(MIN_BURST_BYTES, MAX_BURST_BYTES)
}

/// 按 UTC 计算额度周期键：`DYYYY-MM-DD` / `MYYYY-MM`。
pub fn period_key(period: TrafficPeriod, unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    match period {
        TrafficPeriod::Daily => format!("D{year:04}-{month:02}-{day:02}"),
        TrafficPeriod::Monthly => format!("M{year:04}-{month:02}"),
    }
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn period_keys_follow_utc_boundaries() {
        assert_eq!(period_key(TrafficPeriod::Daily, 0), "D1970-01-01");
        assert_eq!(period_key(TrafficPeriod::Daily, 1_797_379_199), "D2026-12-15");
        assert_eq!(period_key(TrafficPeriod::Daily, 1_797_379_200), "D2026-12-16");
        assert_eq!(period_key(TrafficPeriod::Monthly, 1_797_379_200), "M2026-12");
        assert_eq!(period_key(TrafficPeriod::Monthly, 1_798_761_599), "M2026-12");
        assert_eq!(period_key(TrafficPeriod::Monthly, 1_798_761_600), "M2027-01");
    }

    #[test]
    fn policy_validation_rejects_ambiguous_or_unbounded_zero_values() {
        assert!(RoomPolicy::unlimited("room-1").validate().is_ok());
        let mut policy = RoomPolicy::unlimited("room-1");
        policy.upload_bps = Some(0);
        assert!(policy.validate().is_err());
        let mut policy = RoomPolicy::unlimited("room-1");
        policy.quota_bytes = Some(1024);
        assert!(policy.validate().is_err());
        policy.quota_period = Some(TrafficPeriod::Daily);
        assert!(policy.validate().is_ok());
        policy.quota_bytes = Some(0);
        assert!(policy.validate().is_err());
        let mut policy = RoomPolicy::unlimited("room-1");
        policy.quota_period = Some(TrafficPeriod::Monthly);
        assert!(policy.validate().is_err());
    }

    #[test]
    fn burst_is_one_second_of_tokens_clamped() {
        assert_eq!(burst_bytes_for(1_000), MIN_BURST_BYTES);
        assert_eq!(burst_bytes_for(65_536), 65_536);
        assert_eq!(burst_bytes_for(100 * 1024 * 1024), MAX_BURST_BYTES);
    }
}
