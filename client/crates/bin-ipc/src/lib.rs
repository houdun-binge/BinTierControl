//! IPC 层：DTO、错误信封、事件、以及命令的实现体。
//!
//! 这一层**不依赖 Tauri**，因此可以：
//! - 被 `bintier-cli` 与桌面端共用（一套语义，不会两边跑偏）；
//! - 用普通 `cargo test` 覆盖，不需要起 webview。
//!
//! 桌面端只负责把这里的 `Backend` 方法包成 `#[tauri::command]`。

pub mod backend;
pub mod center_events;
pub mod center_history;
pub mod center_supervisor;
pub mod collector;
pub mod diagnostics;
pub mod notifications;
pub mod dispatch;
pub mod dto;
pub mod error;
pub mod events;
pub mod redact;
pub mod share;
pub mod tail;

pub use backend::{default_listeners, human_rate, Backend};
/// 内核下载进度负载（下载命令的进度事件 payload）。
pub use bin_kernel::KernelProgress;
pub use center_events::{
    CenterEventConfig, CenterEventSink, CenterEventStream, CENTER_EVENTS_BACKOFF,
    CENTER_EVENTS_IDLE, CENTER_EVENTS_STABLE_AFTER, CENTER_EVENTS_UNSUPPORTED_WAIT,
};
pub use center_history::{
    CenterHistoryRecorder, CENTER_EVENTS_FILE, CENTER_HISTORY_FILE, CENTER_HISTORY_KEEP_MS,
    CENTER_HISTORY_SAMPLE,
};
pub use center_supervisor::{CenterSupervisor, CENTER_SUPERVISOR_TICK};
pub use collector::{
    Collector, CollectorStats, EventSink, FnSink, Merger, StatsSnapshot, DEFAULT_MERGE_WINDOW,
    DEFAULT_TICK,
};
pub use diagnostics::{
    DiagnosticCheckView, DiagnosticReportView, DiagnosticStatus, DiagnosticSummaryView,
};
pub use dispatch::{dispatch, dispatch_str, COMMANDS};
pub use dto::{
    AclRuleView, AddServerInput, AddServiceInput, ApplyAclView, CenterAuthInput,
    CenterBlockedDeviceView, CenterCreatedRoomInviteView, CenterDeviceRoomView, CenterDeviceView,
    CenterFriendRequestView,
    CenterFriendSharedRoomView, CenterFriendView, CenterFriendsView, CenterHistoryEventView,
    CenterHistoryPointView, CenterHistoryRoomView, CenterHistoryView, CenterNetworkView,
    CenterProfileTierView, CenterProfileView,
    CenterRoomInviteUseView, CenterRoomInviteView, CenterRoomMemberUpdateView,
    CenterRoomMemberView, CenterRoomMembersView,
    CenterRoomNetworkView,
    CenterRoomView, CenterRotateSecretView, CenterSecurityLoginView, CenterSecuritySessionView,
    CenterServerGroupView,
    CenterShareResyncView,
    CenterSecurityView,
    CenterServiceInput, CenterServiceView, CenterView, ClearNotificationsView,
    CreateInstanceInput,
    NotificationSummaryView, NotificationView, NotificationsView, DashboardInstance, DashboardSampling, DashboardTotals, DashboardView,
    DiagnosticsView, DownloadKernelInput, ImportKernelInput, InstanceDetailView, InstanceView,
    KernelView, LogTail, MemberInviteView, MemberView, MetricsSample, MetricsView, NetworkView,
    NodeView, PreflightIssue, PreflightReport, PurgeEventsView, RemoteKernelView, RoutesView,
    RunningView, ServerView, ServiceView, SettingsView, ShareLinkView, SystemView, TimelineEntry,
    TopologyView, UpdateInstanceInput, UpdateServerInput, UpdateServiceInput, UpdateSettingsInput,
    UpsertAclRuleInput, UpsertMemberInput, UpsertNetworkInput, VerifyView,
};
pub use error::{code, IpcError};
pub use events::{AppEvent, CenterSyncTopic, EVENT_CHANNEL};
