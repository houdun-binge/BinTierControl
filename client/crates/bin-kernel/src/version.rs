//! 版本语义。
//!
//! 只接受 `数字(.数字)*` 形式（如 `2.6.4`），按数字段比较——字符串比较会把
//! `2.10.0` 判成小于 `2.6.4`，是版本判断的经典事故。

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{KernelError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct KernelVersion(String);

impl KernelVersion {
    /// 解析并**规范化**：数字段去前导零，至少补齐三段。
    ///
    /// 规范化是 `Eq` / `Ord` / `Hash` 三者一致的前提——否则 `2.6` 与 `2.6.0`
    /// 会出现「比较相等但 `==` 为假」的契约违背，进而污染 `BTreeMap` 与排序。
    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        if s.is_empty() || s.len() > 32 {
            return Err(KernelError::InvalidVersion(s.to_string()));
        }

        let mut parts: Vec<String> = Vec::new();
        for part in s.split('.') {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(KernelError::InvalidVersion(s.to_string()));
            }
            let n: u64 = part
                .parse()
                .map_err(|_| KernelError::InvalidVersion(s.to_string()))?;
            parts.push(n.to_string());
        }
        if parts.is_empty() {
            return Err(KernelError::InvalidVersion(s.to_string()));
        }
        while parts.len() < 3 {
            parts.push("0".to_string());
        }
        // 第三段之后的尾随 0 没有语义：2.7.1.0 必须与 2.7.1 相等，否则
        // `Eq` / `Hash` / 目录名会与固定的 2.7.1 分叉，门禁可被绕过。
        while parts.len() > 3 && parts.last().is_some_and(|p| p == "0") {
            parts.pop();
        }

        Ok(Self(parts.join(".")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 客户端唯一支持的 EasyTier 版本（2.7.1）。
    pub fn required() -> Self {
        Self::parse(bin_config::REQUIRED_KERNEL_VERSION)
            .expect("REQUIRED_KERNEL_VERSION must be a valid kernel version")
    }

    /// 是否为客户端唯一支持的版本。
    pub fn is_supported(&self) -> bool {
        self == &Self::required()
    }

    /// 数字段比较；缺省段视为 0，因此 `2.6` == `2.6.0`。
    fn numeric_segments(&self) -> impl Iterator<Item = u64> + '_ {
        self.0.split('.').map(|p| p.parse::<u64>().unwrap_or(0))
    }
}

impl PartialOrd for KernelVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for KernelVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        let mut a = self.numeric_segments();
        let mut b = other.numeric_segments();
        loop {
            match (a.next(), b.next()) {
                (None, None) => return Ordering::Equal,
                (x, y) => {
                    let x = x.unwrap_or(0);
                    let y = y.unwrap_or(0);
                    match x.cmp(&y) {
                        Ordering::Equal => continue,
                        other => return other,
                    }
                }
            }
        }
    }
}

impl fmt::Display for KernelVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for KernelVersion {
    type Err = KernelError;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

impl TryFrom<String> for KernelVersion {
    type Error = KernelError;

    fn try_from(value: String) -> Result<Self> {
        Self::parse(&value)
    }
}

impl From<KernelVersion> for String {
    fn from(v: KernelVersion) -> Self {
        v.0
    }
}

impl AsRef<str> for KernelVersion {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_ordering_not_lexicographic() {
        let a = KernelVersion::parse("2.6.4").unwrap();
        let b = KernelVersion::parse("2.10.0").unwrap();
        assert!(b > a, "2.10.0 must be greater than 2.6.4");
    }

    #[test]
    fn missing_segment_counts_as_zero() {
        assert_eq!(
            KernelVersion::parse("2.6").unwrap(),
            KernelVersion::parse("2.6.0").unwrap()
        );
    }

    #[test]
    fn rejects_garbage() {
        for bad in ["", "2.6.x", "2..6", "v2.6.4", "2.6.4-beta"] {
            assert!(
                KernelVersion::parse(bad).is_err(),
                "`{bad}` should be rejected"
            );
        }
        assert!(KernelVersion::parse(" 2.6.4 ").is_ok(), "trim is allowed");
    }

    #[test]
    fn serde_roundtrip_is_transparent() {
        let v = KernelVersion::parse("2.6.4").unwrap();
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(json, "\"2.6.4\"");
        let back: KernelVersion = serde_json::from_str(&json).unwrap();
        assert_eq!(back, v);
    }

    #[test]
    fn serde_rejects_invalid() {
        assert!(serde_json::from_str::<KernelVersion>("\"2.6.beta\"").is_err());
    }

    #[test]
    fn trailing_zero_segments_are_normalized() {
        assert_eq!(
            KernelVersion::parse("2.7.1.0").unwrap(),
            KernelVersion::parse("2.7.1").unwrap()
        );
        assert_eq!(
            KernelVersion::parse("2.7.1.0.0").unwrap().as_str(),
            "2.7.1"
        );
        assert_eq!(
            KernelVersion::parse("2.7.1.1").unwrap().as_str(),
            "2.7.1.1"
        );
    }

    #[test]
    fn only_required_version_is_supported() {
        for v in ["2.7.1", "2.7.1.0", " 2.7.1 "] {
            assert!(KernelVersion::parse(v).unwrap().is_supported(), "{v}");
        }
        for v in ["2.6.4", "2.7.0", "2.7.2", "2.10.1"] {
            assert!(!KernelVersion::parse(v).unwrap().is_supported(), "{v}");
        }
        assert_eq!(
            KernelVersion::required().as_str(),
            bin_config::REQUIRED_KERNEL_VERSION
        );
    }
}
