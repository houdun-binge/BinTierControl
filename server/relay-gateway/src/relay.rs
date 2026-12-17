use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::watch;

use crate::ledger::QuotaLedger;
use crate::limiter::{RateDirection, RateLimiterRegistry};
use crate::policy::{RoomPolicy, MAX_CHUNK_BYTES};
use crate::store::{PolicyCache, RoomKey};

#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    #[error("中继连接 I/O 失败")]
    Io(#[from] io::Error),
    #[error("额度账本不可用")]
    Ledger(#[from] sqlx::Error),
    #[error("房间强制策略不存在")]
    PolicyMissing,
    #[error("房间强制策略无效")]
    InvalidPolicy,
    #[error("连接空闲超时")]
    IdleTimeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayOutcome {
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub quota_blocked: bool,
}

#[derive(Clone)]
pub struct RelayContext {
    pub room: RoomKey,
    pub ledger: Arc<QuotaLedger>,
    pub policies: PolicyCache,
    pub rates: RateLimiterRegistry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    ConnectionLimit,
    PendingLimit,
    PolicyMissing,
    InvalidPolicy,
    FirstByteTimeout,
}

#[derive(Default)]
pub struct GatewayStats {
    accepted_connections: AtomicU64,
    active_connections: AtomicU64,
    rejected_connections: AtomicU64,
    rejected_connection_limit: AtomicU64,
    rejected_pending_limit: AtomicU64,
    rejected_policy_missing: AtomicU64,
    rejected_invalid_policy: AtomicU64,
    rejected_first_byte_timeout: AtomicU64,
    upstream_failures: AtomicU64,
    completed_connections: AtomicU64,
    quota_blocked_connections: AtomicU64,
    uploaded_bytes: AtomicU64,
    downloaded_bytes: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatewayStatsSnapshot {
    pub accepted_connections: u64,
    pub active_connections: u64,
    pub rejected_connections: u64,
    pub rejected_connection_limit: u64,
    pub rejected_pending_limit: u64,
    pub rejected_policy_missing: u64,
    pub rejected_invalid_policy: u64,
    pub rejected_first_byte_timeout: u64,
    pub upstream_failures: u64,
    pub completed_connections: u64,
    pub quota_blocked_connections: u64,
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
}

impl GatewayStats {
    pub fn snapshot(&self) -> GatewayStatsSnapshot {
        GatewayStatsSnapshot {
            accepted_connections: self.accepted_connections.load(Ordering::Relaxed),
            active_connections: self.active_connections.load(Ordering::Relaxed),
            rejected_connections: self.rejected_connections.load(Ordering::Relaxed),
            rejected_connection_limit: self
                .rejected_connection_limit
                .load(Ordering::Relaxed),
            rejected_pending_limit: self.rejected_pending_limit.load(Ordering::Relaxed),
            rejected_policy_missing: self
                .rejected_policy_missing
                .load(Ordering::Relaxed),
            rejected_invalid_policy: self.rejected_invalid_policy.load(Ordering::Relaxed),
            rejected_first_byte_timeout: self
                .rejected_first_byte_timeout
                .load(Ordering::Relaxed),
            upstream_failures: self.upstream_failures.load(Ordering::Relaxed),
            completed_connections: self.completed_connections.load(Ordering::Relaxed),
            quota_blocked_connections: self
                .quota_blocked_connections
                .load(Ordering::Relaxed),
            uploaded_bytes: self.uploaded_bytes.load(Ordering::Relaxed),
            downloaded_bytes: self.downloaded_bytes.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn accepted(&self) {
        self.accepted_connections.fetch_add(1, Ordering::Relaxed);
    }

    fn started(&self) {
        self.active_connections.fetch_add(1, Ordering::Relaxed);
    }

    fn finished(&self) {
        self.active_connections.fetch_sub(1, Ordering::Relaxed);
    }

    pub(crate) fn rejected(&self, reason: RejectReason) {
        self.rejected_connections.fetch_add(1, Ordering::Relaxed);
        match reason {
            RejectReason::ConnectionLimit => {
                self.rejected_connection_limit.fetch_add(1, Ordering::Relaxed);
            }
            RejectReason::PendingLimit => {
                self.rejected_pending_limit.fetch_add(1, Ordering::Relaxed);
            }
            RejectReason::PolicyMissing => {
                self.rejected_policy_missing.fetch_add(1, Ordering::Relaxed);
            }
            RejectReason::InvalidPolicy => {
                self.rejected_invalid_policy.fetch_add(1, Ordering::Relaxed);
            }
            RejectReason::FirstByteTimeout => {
                self.rejected_first_byte_timeout
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub(crate) fn upstream_failed(&self) {
        self.upstream_failures.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn completed(&self, outcome: &RelayOutcome) {
        self.completed_connections.fetch_add(1, Ordering::Relaxed);
        self.uploaded_bytes
            .fetch_add(outcome.uploaded_bytes, Ordering::Relaxed);
        self.downloaded_bytes
            .fetch_add(outcome.downloaded_bytes, Ordering::Relaxed);
        if outcome.quota_blocked {
            self.quota_blocked_connections
                .fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub(crate) struct ActiveConnectionGuard {
    stats: Arc<GatewayStats>,
}

impl ActiveConnectionGuard {
    pub(crate) fn start(stats: &Arc<GatewayStats>) -> Self {
        stats.started();
        Self {
            stats: stats.clone(),
        }
    }
}

impl Drop for ActiveConnectionGuard {
    fn drop(&mut self) {
        self.stats.finished();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Upload,
    Download,
}

impl Direction {
    fn rate(self, policy: &RoomPolicy) -> Option<u64> {
        match self {
            Self::Upload => policy.upload_bps,
            Self::Download => policy.download_bps,
        }
    }
}

enum PumpOutcome {
    Eof,
    Cancelled,
    QuotaBlocked,
}

pub async fn relay_connection(
    client: TcpStream,
    upstream: TcpStream,
    context: RelayContext,
    idle_timeout: Duration,
) -> Result<RelayOutcome, RelayError> {
    let _ = client.set_nodelay(true);
    let _ = upstream.set_nodelay(true);
    let (client_read, client_write) = client.into_split();
    let (upstream_read, upstream_write) = upstream.into_split();
    let (stop_tx, stop_rx) = watch::channel(false);
    let (activity_tx, mut activity_rx) = watch::channel(());

    let mut upload = Box::pin(pump(
        client_read,
        upstream_write,
        Direction::Upload,
        context.clone(),
        stop_tx.clone(),
        stop_rx.clone(),
        activity_tx.clone(),
    ));
    let mut download = Box::pin(pump(
        upstream_read,
        client_write,
        Direction::Download,
        context,
        stop_tx.clone(),
        stop_rx,
        activity_tx,
    ));

    let mut upload_result = None;
    let mut download_result = None;
    let idle_sleep = tokio::time::sleep(idle_timeout);
    tokio::pin!(idle_sleep);
    let mut idle_timed_out = false;
    while upload_result.is_none() || download_result.is_none() {
        tokio::select! {
            biased;
            result = &mut upload, if upload_result.is_none() => {
                if fatal_pump_result(&result) {
                    let _ = stop_tx.send(true);
                }
                upload_result = Some(result);
            }
            result = &mut download, if download_result.is_none() => {
                if fatal_pump_result(&result) {
                    let _ = stop_tx.send(true);
                }
                download_result = Some(result);
            }
            changed = activity_rx.changed(), if !idle_timed_out => {
                if changed.is_ok() {
                    idle_sleep
                        .as_mut()
                        .reset(tokio::time::Instant::now() + idle_timeout);
                }
            }
            _ = &mut idle_sleep, if !idle_timed_out => {
                let _ = stop_tx.send(true);
                idle_timed_out = true;
            }
        }
    }
    if idle_timed_out {
        return Err(RelayError::IdleTimeout);
    }

    let upload_result = upload_result.expect("上行任务必须结束");
    let download_result = download_result.expect("下行任务必须结束");
    let (upload_bytes, upload_blocked) = match upload_result {
        Ok((PumpOutcome::Eof | PumpOutcome::Cancelled, bytes)) => (bytes, false),
        Ok((PumpOutcome::QuotaBlocked, bytes)) => (bytes, true),
        Err(err) => return Err(err),
    };
    let (download_bytes, download_blocked) = match download_result {
        Ok((PumpOutcome::Eof | PumpOutcome::Cancelled, bytes)) => (bytes, false),
        Ok((PumpOutcome::QuotaBlocked, bytes)) => (bytes, true),
        Err(err) => return Err(err),
    };
    Ok(RelayOutcome {
        uploaded_bytes: upload_bytes,
        downloaded_bytes: download_bytes,
        quota_blocked: upload_blocked || download_blocked,
    })
}

fn fatal_pump_result(
    result: &Result<(PumpOutcome, u64), RelayError>,
) -> bool {
    match result {
        Ok((PumpOutcome::Eof | PumpOutcome::Cancelled, _)) => false,
        Ok((PumpOutcome::QuotaBlocked, _)) | Err(_) => true,
    }
}

async fn pump(
    reader: OwnedReadHalf,
    mut writer: OwnedWriteHalf,
    direction: Direction,
    context: RelayContext,
    stop: watch::Sender<bool>,
    mut cancel: watch::Receiver<bool>,
    activity: watch::Sender<()>,
) -> Result<(PumpOutcome, u64), RelayError> {
    let mut buffer = vec![0_u8; MAX_CHUNK_BYTES];
    let rate_direction = match direction {
        Direction::Upload => RateDirection::Upload,
        Direction::Download => RateDirection::Download,
    };
    let limiter = context.rates.limiter(&context.room, rate_direction).await;
    let mut forwarded = 0_u64;
    loop {
        if *cancel.borrow() {
            return Ok((PumpOutcome::Cancelled, forwarded));
        }
        tokio::select! {
            biased;
            changed = cancel.changed() => {
                if changed.is_err() || *cancel.borrow() {
                    return Ok((PumpOutcome::Cancelled, forwarded));
                }
            }
            ready = reader.readable() => {
                ready?;
            }
        }
        let read = match reader.try_read(&mut buffer) {
            Ok(0) => {
                let _ = writer.shutdown().await;
                return Ok((PumpOutcome::Eof, forwarded));
            }
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => continue,
            Err(err) => return Err(err.into()),
        };
        let Some(policy) = context.policies.get(&context.room).await else {
            let _ = stop.send(true);
            return Err(RelayError::PolicyMissing);
        };
        if policy.validate().is_err() {
            let _ = stop.send(true);
            return Err(RelayError::InvalidPolicy);
        }
        if !wait_for_rate(
            &limiter,
            direction.rate(&policy),
            read as u64,
            &mut cancel,
        )
        .await?
        {
            return Ok((PumpOutcome::Cancelled, forwarded));
        }
        let decision = context.ledger.consume(&context.room, &policy, read as u64).await?;
        let allowed = decision.allowed_bytes as usize;
        if allowed > 0 {
            if !write_all_cancellable(&writer, &buffer[..allowed], &mut cancel).await? {
                return Ok((PumpOutcome::Cancelled, forwarded));
            }
            forwarded = forwarded.saturating_add(allowed as u64);
            activity.send_modify(|_| {});
        }
        if decision.exhausted {
            let _ = stop.send(true);
            return Ok((PumpOutcome::QuotaBlocked, forwarded));
        }
    }
}

async fn wait_for_rate(
    limiter: &crate::limiter::AdaptiveRateLimiter,
    rate_bps: Option<u64>,
    bytes: u64,
    cancel: &mut watch::Receiver<bool>,
) -> Result<bool, RelayError> {
    loop {
        if *cancel.borrow() {
            return Ok(false);
        }
        match limiter.try_acquire(rate_bps, bytes).await {
            Ok(()) => return Ok(true),
            Err(wait_ms) => {
                let sleep = Duration::from_millis(wait_ms.clamp(1, 250));
                tokio::select! {
                    biased;
                    changed = cancel.changed() => {
                        if changed.is_err() || *cancel.borrow() {
                            return Ok(false);
                        }
                    }
                    _ = tokio::time::sleep(sleep) => {}
                }
            }
        }
    }
}

async fn write_all_cancellable(
    writer: &OwnedWriteHalf,
    data: &[u8],
    cancel: &mut watch::Receiver<bool>,
) -> Result<bool, io::Error> {
    let mut offset = 0usize;
    while offset < data.len() {
        if *cancel.borrow() {
            return Ok(false);
        }
        tokio::select! {
            biased;
            changed = cancel.changed() => {
                if changed.is_err() || *cancel.borrow() {
                    return Ok(false);
                }
            }
            ready = writer.writable() => {
                ready?;
            }
        }
        match writer.try_write(&data[offset..]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => offset += n,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}
