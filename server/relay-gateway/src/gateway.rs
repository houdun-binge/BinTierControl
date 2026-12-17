use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::net::{lookup_host, TcpListener, TcpStream};
use tokio::io::AsyncWriteExt;
use tokio::sync::{watch, Mutex, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use url::{Host, Url};

use crate::clock::Clock;
use crate::ledger::QuotaLedger;
use crate::limiter::RateLimiterRegistry;
use crate::relay::{
    relay_connection, ActiveConnectionGuard, GatewayStats, RejectReason, RelayContext,
};
use crate::store::{PolicyCache, RelayRoute, RelayStore, RoomKey};

#[derive(Debug, Clone)]
pub struct GatewayOptions {
    pub reconcile_interval: Duration,
    pub leader_lease: Duration,
    pub max_connections_per_room: usize,
    pub max_total_connections: usize,
    pub max_pending_connections: usize,
    pub connect_timeout: Duration,
    pub first_byte_timeout: Duration,
    pub idle_timeout: Duration,
}

impl Default for GatewayOptions {
    fn default() -> Self {
        Self {
            reconcile_interval: Duration::from_millis(500),
            leader_lease: Duration::from_secs(10),
            max_connections_per_room: 512,
            max_total_connections: 8_192,
            max_pending_connections: 4_096,
            connect_timeout: Duration::from_secs(5),
            first_byte_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(300),
        }
    }
}

impl GatewayOptions {
    fn validate(&self) -> anyhow::Result<()> {
        if self.reconcile_interval.is_zero() {
            anyhow::bail!("reconcile_interval 必须大于 0");
        }
        if self.leader_lease < Duration::from_millis(100) {
            anyhow::bail!("leader_lease 不能小于 100 毫秒");
        }
        if self.max_connections_per_room == 0 || self.max_total_connections == 0 {
            anyhow::bail!("连接上限必须大于 0");
        }
        if self.max_connections_per_room > self.max_total_connections {
            anyhow::bail!("单房间连接上限不能大于全局连接上限");
        }
        if self.max_pending_connections == 0 {
            anyhow::bail!("等待首包连接上限必须大于 0");
        }
        if self.connect_timeout.is_zero() {
            anyhow::bail!("connect_timeout 必须大于 0");
        }
        if self.first_byte_timeout.is_zero() {
            anyhow::bail!("first_byte_timeout 必须大于 0");
        }
        if self.idle_timeout.is_zero() {
            anyhow::bail!("idle_timeout 必须大于 0");
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct GatewayHealth {
    leader: AtomicBool,
    ready: AtomicBool,
    desired_routes: AtomicU64,
    active_listeners: AtomicU64,
    reconcile_failures: AtomicU64,
    listener_start_failures: AtomicU64,
    last_reconcile_unix_secs: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatewayHealthSnapshot {
    pub leader: bool,
    pub ready: bool,
    pub desired_routes: u64,
    pub active_listeners: u64,
    pub reconcile_failures: u64,
    pub listener_start_failures: u64,
    pub last_reconcile_unix_secs: u64,
}

impl GatewayHealth {
    pub fn snapshot(&self) -> GatewayHealthSnapshot {
        GatewayHealthSnapshot {
            leader: self.leader.load(Ordering::Relaxed),
            ready: self.ready.load(Ordering::Relaxed),
            desired_routes: self.desired_routes.load(Ordering::Relaxed),
            active_listeners: self.active_listeners.load(Ordering::Relaxed),
            reconcile_failures: self.reconcile_failures.load(Ordering::Relaxed),
            listener_start_failures: self.listener_start_failures.load(Ordering::Relaxed),
            last_reconcile_unix_secs: self.last_reconcile_unix_secs.load(Ordering::Relaxed),
        }
    }

    fn record_reconcile_failure(&self) {
        self.reconcile_failures.fetch_add(1, Ordering::Relaxed);
        self.ready.store(false, Ordering::Relaxed);
    }

    fn record_listener_start_failure(&self) {
        self.listener_start_failures
            .fetch_add(1, Ordering::Relaxed);
    }

    fn finish_reconcile(
        &self,
        leader: bool,
        ready: bool,
        desired_routes: u64,
        active_listeners: u64,
    ) {
        self.leader.store(leader, Ordering::Relaxed);
        self.ready.store(ready, Ordering::Relaxed);
        self.desired_routes
            .store(desired_routes, Ordering::Relaxed);
        self.active_listeners
            .store(active_listeners, Ordering::Relaxed);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        self.last_reconcile_unix_secs
            .store(now, Ordering::Relaxed);
    }
}

struct ConnectionPermits {
    _global: OwnedSemaphorePermit,
    _room: OwnedSemaphorePermit,
}

struct ConnectionLimits {
    global: Arc<Semaphore>,
    rooms: Mutex<HashMap<RoomKey, Arc<Semaphore>>>,
    per_room: usize,
}

impl ConnectionLimits {
    fn new(per_room: usize, total: usize) -> Self {
        Self {
            global: Arc::new(Semaphore::new(total)),
            rooms: Mutex::new(HashMap::new()),
            per_room,
        }
    }

    async fn try_acquire(&self, room: &RoomKey) -> Option<ConnectionPermits> {
        let global = self.global.clone().try_acquire_owned().ok()?;
        let room_semaphore = {
            let mut rooms = self.rooms.lock().await;
            rooms
                .entry(room.clone())
                .or_insert_with(|| Arc::new(Semaphore::new(self.per_room)))
                .clone()
        };
        let room = room_semaphore.try_acquire_owned().ok()?;
        Some(ConnectionPermits {
            _global: global,
            _room: room,
        })
    }

    async fn retain_rooms(&self, active_rooms: &HashSet<RoomKey>) {
        let per_room = self.per_room;
        self.rooms
            .lock()
            .await
            .retain(|room, semaphore| {
                active_rooms.contains(room) || semaphore.available_permits() < per_room
            });
    }
}

struct RunningListener {
    route: RelayRoute,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

pub struct RelayGateway {
    store: Arc<RelayStore>,
    ledger: Arc<QuotaLedger>,
    policies: PolicyCache,
    rates: RateLimiterRegistry,
    options: GatewayOptions,
    stats: Arc<GatewayStats>,
    limits: Arc<ConnectionLimits>,
    pending: Arc<Semaphore>,
    health: Arc<GatewayHealth>,
    instance_id: String,
    clock: Arc<dyn Clock>,
}

impl RelayGateway {
    pub fn new(
        store: Arc<RelayStore>,
        ledger: Arc<QuotaLedger>,
        policies: PolicyCache,
        clock: Arc<dyn Clock>,
        options: GatewayOptions,
        stats: Arc<GatewayStats>,
    ) -> Self {
        let rates = RateLimiterRegistry::new(clock.clone());
        let limits = Arc::new(ConnectionLimits::new(
            options.max_connections_per_room,
            options.max_total_connections,
        ));
        let pending = Arc::new(Semaphore::new(options.max_pending_connections));
        Self {
            store,
            ledger,
            policies,
            rates,
            options,
            stats,
            limits,
            pending,
            health: Arc::new(GatewayHealth::default()),
            instance_id: uuid::Uuid::new_v4().to_string(),
            clock,
        }
    }

    pub fn health(&self) -> Arc<GatewayHealth> {
        self.health.clone()
    }

    pub async fn run(
        self,
        mut shutdown: watch::Receiver<bool>,
    ) -> anyhow::Result<()> {
        self.options.validate()?;
        let mut listeners: HashMap<String, RunningListener> = HashMap::new();
        let renew_interval = (self.options.leader_lease / 4)
            .max(Duration::from_millis(50))
            .min(Duration::from_secs(2));
        let mut reconcile_tick = tokio::time::interval(self.options.reconcile_interval);
        reconcile_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut renew_tick = tokio::time::interval(renew_interval);
        renew_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut is_leader = false;
        loop {
            tokio::select! {
                biased;
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                _ = renew_tick.tick() => {
                    let now_ms = i64::try_from(self.clock.now_millis()).unwrap_or(i64::MAX);
                    let lease_ms = i64::try_from(self.options.leader_lease.as_millis())
                        .unwrap_or(i64::MAX);
                    match self
                        .store
                        .acquire_or_renew_leader(&self.instance_id, now_ms, lease_ms)
                        .await
                    {
                        Ok(true) => {
                            is_leader = true;
                        }
                        Ok(false) => {
                            is_leader = false;
                            stop_all_listeners(&mut listeners).await;
                            self.rates.retain_rooms(&HashSet::new()).await;
                            self.limits.retain_rooms(&HashSet::new()).await;
                            self.health.finish_reconcile(false, false, 0, 0);
                        }
                        Err(_) => {
                            is_leader = false;
                            stop_all_listeners(&mut listeners).await;
                            self.rates.retain_rooms(&HashSet::new()).await;
                            self.limits.retain_rooms(&HashSet::new()).await;
                            self.health.record_reconcile_failure();
                            self.health.finish_reconcile(false, false, 0, 0);
                            tracing::warn!(
                                event = "relay_leader_lease_failed",
                                "中继网关领导租约续约失败，已停止监听"
                            );
                        }
                    }
                }
                _ = reconcile_tick.tick(), if is_leader => {
                    self.reconcile(&mut listeners).await;
                }
            }
        }
        for (_, listener) in listeners {
            let _ = listener.stop.send(true);
            listener.task.abort();
            let _ = listener.task.await;
        }
        if is_leader {
            if self.store.release_leader(&self.instance_id).await.is_err() {
                tracing::warn!(
                    event = "relay_leader_release_failed",
                    "中继网关领导租约释放失败"
                );
            }
        }
        Ok(())
    }

    async fn reconcile(&self, listeners: &mut HashMap<String, RunningListener>) {
        let mut policy_ok = true;
        if self.policies.refresh_from(&self.store).await.is_err() {
            policy_ok = false;
            self.health.record_reconcile_failure();
            tracing::warn!(
                event = "relay_policy_refresh_failed",
                "中继策略刷新失败，已清空策略快照"
            );
        }
        let routes = match self.store.list_active_routes().await {
            Ok(routes) => routes,
            Err(_) => {
                stop_all_listeners(listeners).await;
                self.rates.retain_rooms(&HashSet::new()).await;
                self.limits.retain_rooms(&HashSet::new()).await;
                self.health.record_reconcile_failure();
                self.health.finish_reconcile(true, false, 0, 0);
                tracing::warn!(event = "relay_route_query_failed", "中继路由查询失败");
                return;
            }
        };
        let desired: HashMap<String, RelayRoute> = routes
            .into_iter()
            .map(|route| (route.route_id.clone(), route))
            .collect();
        let desired_total = desired.len() as u64;
        let active_rooms = desired.values().map(|route| route.room.clone()).collect();
        self.rates.retain_rooms(&active_rooms).await;
        self.limits.retain_rooms(&active_rooms).await;
        let stale: Vec<String> = listeners
            .iter()
            .filter(|(id, listener)| {
                desired
                    .get(*id)
                    .map(|route| !same_route(route, &listener.route))
                    .unwrap_or(true)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for route_id in stale {
            if let Some(listener) = listeners.remove(&route_id) {
                let _ = listener.stop.send(true);
                listener.task.abort();
                let _ = listener.task.await;
                tracing::info!(route_id = %route_id, "受管中继监听已停止");
            }
        }
        let mut listener_failures = 0usize;
        for (route_id, route) in desired {
            if listeners.contains_key(&route_id) {
                continue;
            }
            let context = RelayContext {
                room: route.room.clone(),
                ledger: self.ledger.clone(),
                policies: self.policies.clone(),
                rates: self.rates.clone(),
            };
            let limits = self.limits.clone();
            let pending = self.pending.clone();
            let connect_timeout = self.options.connect_timeout;
            let first_byte_timeout = self.options.first_byte_timeout;
            let idle_timeout = self.options.idle_timeout;
            match TcpListener::bind((route.bind_host.as_str(), route.bind_port)).await {
                Ok(listener) => {
                    let task_route = route.clone();
                    let stats = self.stats.clone();
                    let (stop_tx, stop_rx) = watch::channel(false);
                    let task = tokio::spawn(async move {
                        accept_loop(
                            listener,
                            task_route,
                            context,
                            stats,
                            limits,
                            pending,
                            connect_timeout,
                            first_byte_timeout,
                            idle_timeout,
                            stop_rx,
                        )
                        .await;
                    });
                    tracing::info!(route_id = %route_id, "受管中继监听已启动");
                    listeners.insert(
                        route_id,
                        RunningListener {
                            route,
                            stop: stop_tx,
                            task,
                        },
                    );
                }
                Err(err) => {
                    listener_failures += 1;
                    self.health.record_listener_start_failure();
                    tracing::warn!(
                        route_id = %route_id,
                        error_kind = ?err.kind(),
                        "受管中继监听启动失败，将在下一轮重试"
                    );
                }
            }
        }
        let active_listeners = listeners.len() as u64;
        let ready = policy_ok
            && listener_failures == 0
            && active_listeners == desired_total;
        self.health
            .finish_reconcile(true, ready, desired_total, active_listeners);
    }
}

async fn stop_all_listeners(listeners: &mut HashMap<String, RunningListener>) {
    for (_, listener) in listeners.drain() {
        let _ = listener.stop.send(true);
        listener.task.abort();
        let _ = listener.task.await;
    }
}

fn same_route(left: &RelayRoute, right: &RelayRoute) -> bool {
    left.room == right.room
        && left.node_id == right.node_id
        && left.bind_host == right.bind_host
        && left.bind_port == right.bind_port
        && left.upstream_endpoint == right.upstream_endpoint
}

async fn accept_loop(
    listener: TcpListener,
    route: RelayRoute,
    context: RelayContext,
    stats: Arc<GatewayStats>,
    limits: Arc<ConnectionLimits>,
    pending: Arc<Semaphore>,
    connect_timeout: Duration,
    first_byte_timeout: Duration,
    idle_timeout: Duration,
    mut route_stop: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            biased;
            changed = route_stop.changed() => {
                if changed.is_err() || *route_stop.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => match accepted {
                Ok((mut client, _)) => {
                    let Ok(pending_permit) = pending.clone().try_acquire_owned() else {
                        stats.rejected(RejectReason::PendingLimit);
                        let _ = client.shutdown().await;
                        continue;
                    };
                    let route = route.clone();
                    let context = context.clone();
                    let stats = stats.clone();
                    let limits = limits.clone();
                    let mut connection_stop = route_stop.clone();
                    tokio::spawn(async move {
                        let first_byte = wait_for_first_byte(
                            &client,
                            first_byte_timeout,
                            &mut connection_stop,
                        )
                        .await;
                        drop(pending_permit);
                        match first_byte {
                            FirstByte::Data => {}
                            FirstByte::TimedOut => {
                                stats.rejected(RejectReason::FirstByteTimeout);
                                let _ = client.shutdown().await;
                                return;
                            }
                            FirstByte::Closed | FirstByte::Stopped => return,
                        }
                        let Some(permits) = limits.try_acquire(&route.room).await else {
                            stats.rejected(RejectReason::ConnectionLimit);
                            let _ = client.shutdown().await;
                            return;
                        };
                        tokio::select! {
                            biased;
                            changed = connection_stop.changed() => {
                                let _ = changed;
                            }
                            _ = handle_connection(
                                client,
                                route,
                                context,
                                stats,
                                connect_timeout,
                                idle_timeout,
                            ) => {}
                        }
                        drop(permits);
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        route_id = %route.route_id,
                        error_kind = ?err.kind(),
                        "受管中继接受连接失败"
                    );
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    }
}

enum FirstByte {
    Data,
    Closed,
    Stopped,
    TimedOut,
}

async fn wait_for_first_byte(
    client: &TcpStream,
    timeout: Duration,
    stop: &mut watch::Receiver<bool>,
) -> FirstByte {
    if *stop.borrow() {
        return FirstByte::Stopped;
    }
    let wait_for_data = async {
        loop {
            if *stop.borrow() {
                return FirstByte::Stopped;
            }
            let mut probe = [0_u8; 1];
            tokio::select! {
                biased;
                changed = stop.changed() => {
                    if changed.is_err() || *stop.borrow() {
                        return FirstByte::Stopped;
                    }
                }
                peeked = client.peek(&mut probe) => {
                    return match peeked {
                        Ok(0) | Err(_) => FirstByte::Closed,
                        Ok(_) => FirstByte::Data,
                    };
                }
            }
        }
    };
    match tokio::time::timeout(timeout, wait_for_data).await {
        Ok(outcome) => outcome,
        Err(_) => FirstByte::TimedOut,
    }
}

async fn handle_connection(
    mut client: TcpStream,
    route: RelayRoute,
    context: RelayContext,
    stats: Arc<GatewayStats>,
    connect_timeout: Duration,
    idle_timeout: Duration,
) {
    stats.accepted();
    let Some(policy) = context.policies.get(&route.room).await else {
        stats.rejected(RejectReason::PolicyMissing);
        let _ = client.shutdown().await;
        return;
    };
    if policy.validate().is_err() {
        stats.rejected(RejectReason::InvalidPolicy);
        let _ = client.shutdown().await;
        return;
    }
    let upstream = match tokio::time::timeout(
        connect_timeout,
        connect_upstream(&route.upstream_endpoint),
    )
    .await
    {
        Ok(Ok(stream)) => stream,
        Ok(Err(_)) | Err(_) => {
            stats.upstream_failed();
            let _ = client.shutdown().await;
            tracing::warn!(
                route_id = %route.route_id,
                event = "relay_upstream_connect_failed",
                "受管中继上游连接失败"
            );
            return;
        }
    };
    let _active = ActiveConnectionGuard::start(&stats);
    let outcome = relay_connection(client, upstream, context, idle_timeout).await;
    match outcome {
        Ok(outcome) => stats.completed(&outcome),
        Err(crate::relay::RelayError::IdleTimeout) => {}
        Err(_) => {
            tracing::warn!(
                route_id = %route.route_id,
                event = "relay_connection_failed",
                "受管中继连接异常结束"
            );
        }
    }
}

async fn connect_upstream(raw: &str) -> Result<TcpStream, EndpointError> {
    let url = Url::parse(raw).map_err(|_| EndpointError::Invalid)?;
    if !url.scheme().eq_ignore_ascii_case("tcp")
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(EndpointError::Invalid);
    }
    let port = url.port().ok_or(EndpointError::Invalid)?;
    let addresses: Vec<SocketAddr> = match url.host().ok_or(EndpointError::Invalid)? {
        Host::Ipv4(address) => vec![SocketAddr::new(address.into(), port)],
        Host::Ipv6(address) => vec![SocketAddr::new(address.into(), port)],
        Host::Domain(domain) => lookup_host((domain, port))
            .await
            .map_err(|_| EndpointError::Resolve)?
            .collect(),
    };
    if addresses.is_empty() {
        return Err(EndpointError::Resolve);
    }
    let mut last = None;
    for address in addresses {
        match TcpStream::connect(address).await {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(_) => last = Some(()),
        }
    }
    let _ = last;
    Err(EndpointError::Connect)
}

enum EndpointError {
    Invalid,
    Resolve,
    Connect,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn active_room_permit_survives_transient_route_removal() {
        let limits = ConnectionLimits::new(1, 4);
        let room = RoomKey {
            user_id: 1,
            network_id: "room-1".to_string(),
        };
        let first = limits.try_acquire(&room).await.unwrap();

        limits.retain_rooms(&HashSet::new()).await;
        assert!(
            limits.try_acquire(&room).await.is_none(),
            "仍持有连接许可的房间不能因瞬间撤路而获得第二份额度"
        );

        drop(first);
        limits.retain_rooms(&HashSet::new()).await;
        assert!(limits.try_acquire(&room).await.is_some());
    }
}
