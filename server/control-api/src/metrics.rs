//! 进程内指标：固定标签、Prometheus 文本格式。
//!
//! 控制面流量很小，手写注册表比引入全局 recorder 更可控：每个 `AppState`
//! 一份，测试之间天然隔离，也不会把用户、机器或网络标识带进 label。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const BUCKETS: [f64; 10] = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0];
const BUCKET_LABELS: [&str; 10] = [
    "0.005", "0.01", "0.025", "0.05", "0.1", "0.25", "0.5", "1", "2.5", "5",
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct HttpKey {
    method: &'static str,
    route: String,
    status: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct DurationKey {
    method: &'static str,
    route: String,
}

#[derive(Debug, Default)]
struct Histogram {
    buckets: [u64; BUCKETS.len()],
    count: u64,
    sum: f64,
}

impl Histogram {
    fn observe(&mut self, seconds: f64) {
        for (i, bound) in BUCKETS.iter().enumerate() {
            if seconds <= *bound {
                self.buckets[i] += 1;
            }
        }
        self.count += 1;
        self.sum += seconds;
    }
}

pub struct Metrics {
    started: Instant,
    requests: Mutex<BTreeMap<HttpKey, u64>>,
    durations: Mutex<BTreeMap<DurationKey, Histogram>>,
    in_flight: AtomicI64,
    sse_connections: AtomicI64,
    sse_lagged: AtomicU64,
    login: Mutex<BTreeMap<&'static str, u64>>,
    register: Mutex<BTreeMap<&'static str, u64>>,
    rate_limited: Mutex<BTreeMap<&'static str, u64>>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

impl Metrics {
    pub fn uptime_secs(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            requests: Mutex::new(BTreeMap::new()),
            durations: Mutex::new(BTreeMap::new()),
            in_flight: AtomicI64::new(0),
            sse_connections: AtomicI64::new(0),
            sse_lagged: AtomicU64::new(0),
            login: Mutex::new(BTreeMap::new()),
            register: Mutex::new(BTreeMap::new()),
            rate_limited: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn request_started(&self) {
        self.in_flight.fetch_add(1, Ordering::Relaxed);
    }

    pub fn request_finished(&self) {
        self.in_flight.fetch_sub(1, Ordering::Relaxed);
    }

    /// 记录一次已完成的 HTTP 请求。route 必须是路由模板，不是真实路径。
    pub fn observe_http(
        &self,
        method: &'static str,
        route: &str,
        status: u16,
        elapsed: Duration,
    ) {
        let request_key = HttpKey {
            method,
            route: route.to_string(),
            status,
        };
        if let Ok(mut map) = self.requests.lock() {
            *map.entry(request_key).or_insert(0) += 1;
        }
        let duration_key = DurationKey {
            method,
            route: route.to_string(),
        };
        if let Ok(mut map) = self.durations.lock() {
            map.entry(duration_key)
                .or_default()
                .observe(elapsed.as_secs_f64());
        }
    }

    pub fn sse_connected(&self) {
        self.sse_connections.fetch_add(1, Ordering::Relaxed);
    }

    pub fn sse_disconnected(&self) {
        self.sse_connections.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn sse_lagged(&self) {
        self.sse_lagged.fetch_add(1, Ordering::Relaxed);
    }

    /// 长连接只计请求数，不进入耗时直方图（否则会记录成小时级请求）。
    pub fn observe_http_stream(&self, method: &'static str, route: &str, status: u16) {
        let key = HttpKey {
            method,
            route: route.to_string(),
            status,
        };
        if let Ok(mut map) = self.requests.lock() {
            *map.entry(key).or_insert(0) += 1;
        }
    }

    pub fn inc_login(&self, result: &'static str) {
        inc_map(&self.login, result);
    }

    pub fn inc_register(&self, result: &'static str) {
        inc_map(&self.register, result);
    }

    pub fn inc_rate_limited(&self, kind: &'static str) {
        inc_map(&self.rate_limited, kind);
    }

    pub fn render(&self, active_sessions: Option<u64>) -> String {
        let mut out = String::with_capacity(2048);
        out.push_str("# HELP control_api_info 控制面构建信息\n");
        out.push_str("# TYPE control_api_info gauge\n");
        out.push_str(&format!(
            "control_api_info{{version=\"{}\"}} 1\n",
            escape_label(crate::SERVICE_VERSION)
        ));
        out.push_str("# HELP control_api_uptime_seconds 进程运行秒数\n");
        out.push_str("# TYPE control_api_uptime_seconds gauge\n");
        out.push_str(&format!(
            "control_api_uptime_seconds {:.3}\n",
            self.started.elapsed().as_secs_f64()
        ));
        out.push_str("# HELP control_api_sse_connections 当前 SSE 连接数\n");
        out.push_str("# TYPE control_api_sse_connections gauge\n");
        out.push_str(&format!(
            "control_api_sse_connections {}\n",
            self.sse_connections.load(Ordering::Relaxed).max(0)
        ));
        out.push_str("# HELP control_api_sse_lagged_total SSE 订阅者落后被丢弃事件次数\n");
        out.push_str("# TYPE control_api_sse_lagged_total counter\n");
        out.push_str(&format!(
            "control_api_sse_lagged_total {}\n",
            self.sse_lagged.load(Ordering::Relaxed)
        ));
        out.push_str("# HELP control_api_http_requests_in_flight 正在处理的请求数\n");
        out.push_str("# TYPE control_api_http_requests_in_flight gauge\n");
        out.push_str(&format!(
            "control_api_http_requests_in_flight {}\n",
            self.in_flight.load(Ordering::Relaxed).max(0)
        ));
        if let Some(active) = active_sessions {
            out.push_str("# HELP control_api_active_sessions 有效控制面会话数\n");
            out.push_str("# TYPE control_api_active_sessions gauge\n");
            out.push_str(&format!("control_api_active_sessions {active}\n"));
        }

        out.push_str("# HELP control_api_http_requests_total HTTP 请求数\n");
        out.push_str("# TYPE control_api_http_requests_total counter\n");
        if let Ok(map) = self.requests.lock() {
            for (key, count) in map.iter() {
                out.push_str(&format!(
                    "control_api_http_requests_total{{method=\"{}\",route=\"{}\",status=\"{}\"}} {}\n",
                    key.method,
                    escape_label(&key.route),
                    key.status,
                    count
                ));
            }
        }

        out.push_str(
            "# HELP control_api_http_request_duration_seconds HTTP 请求耗时（秒）\n",
        );
        out.push_str("# TYPE control_api_http_request_duration_seconds histogram\n");
        if let Ok(map) = self.durations.lock() {
            for (key, hist) in map.iter() {
                for (i, le) in BUCKET_LABELS.iter().enumerate() {
                    out.push_str(&format!(
                        "control_api_http_request_duration_seconds_bucket{{method=\"{}\",route=\"{}\",le=\"{}\"}} {}\n",
                        key.method,
                        escape_label(&key.route),
                        le,
                        hist.buckets[i]
                    ));
                }
                out.push_str(&format!(
                    "control_api_http_request_duration_seconds_bucket{{method=\"{}\",route=\"{}\",le=\"+Inf\"}} {}\n",
                    key.method,
                    escape_label(&key.route),
                    hist.count
                ));
                out.push_str(&format!(
                    "control_api_http_request_duration_seconds_sum{{method=\"{}\",route=\"{}\"}} {}\n",
                    key.method,
                    escape_label(&key.route),
                    hist.sum
                ));
                out.push_str(&format!(
                    "control_api_http_request_duration_seconds_count{{method=\"{}\",route=\"{}\"}} {}\n",
                    key.method,
                    escape_label(&key.route),
                    hist.count
                ));
            }
        }

        render_counter(&mut out, "control_api_login_attempts_total", "登录尝试数", &self.login);
        render_counter(
            &mut out,
            "control_api_register_attempts_total",
            "注册尝试数",
            &self.register,
        );
        render_counter(
            &mut out,
            "control_api_rate_limited_total",
            "被限流拒绝的请求数",
            &self.rate_limited,
        );
        out
    }
}

fn inc_map(map: &Mutex<BTreeMap<&'static str, u64>>, key: &'static str) {
    if let Ok(mut map) = map.lock() {
        *map.entry(key).or_insert(0) += 1;
    }
}

fn render_counter(
    out: &mut String,
    name: &str,
    help: &str,
    map: &Mutex<BTreeMap<&'static str, u64>>,
) {
    out.push_str(&format!("# HELP {name} {help}\n"));
    out.push_str(&format!("# TYPE {name} counter\n"));
    if let Ok(map) = map.lock() {
        for (key, value) in map.iter() {
            out.push_str(&format!(
                "{name}{{result=\"{}\"}} {}\n",
                escape_label(key),
                value
            ));
        }
    }
}

/// Prometheus label 值转义：反斜杠、双引号与换行。
fn escape_label(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_keeps_cumulative_buckets_and_sum() {
        let metrics = Metrics::new();
        metrics.observe_http("GET", "/api/health", 200, Duration::from_millis(3));
        metrics.observe_http("GET", "/api/health", 200, Duration::from_millis(120));
        let text = metrics.render(Some(2));
        assert!(text.contains(
            "control_api_http_requests_total{method=\"GET\",route=\"/api/health\",status=\"200\"} 2"
        ));
        // 3ms 只在 le>=0.005 的桶里；120ms 只在 le>=0.25 的桶里。
        assert!(text.contains(
            "control_api_http_request_duration_seconds_bucket{method=\"GET\",route=\"/api/health\",le=\"0.005\"} 1"
        ));
        assert!(text.contains(
            "control_api_http_request_duration_seconds_bucket{method=\"GET\",route=\"/api/health\",le=\"0.25\"} 2"
        ));
        assert!(text.contains(
            "control_api_http_request_duration_seconds_count{method=\"GET\",route=\"/api/health\"} 2"
        ));
        assert!(text.contains("control_api_active_sessions 2"));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn labels_are_escaped_and_fixed_result_counters_render() {
        let metrics = Metrics::new();
        metrics.observe_http("POST", "/api/quote\"\\\n", 500, Duration::from_millis(1));
        metrics.inc_login("bad_credentials");
        metrics.inc_rate_limited("login");
        let text = metrics.render(None);
        assert!(text.contains("route=\"/api/quote\\\"\\\\\\n\""));
        assert!(text.contains("control_api_login_attempts_total{result=\"bad_credentials\"} 1"));
        assert!(text.contains("control_api_rate_limited_total{result=\"login\"} 1"));
    }
}
