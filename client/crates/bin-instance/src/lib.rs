//! 实例编排：创建、启动、停止、状态。

pub mod center_api;
pub mod elevated;
pub mod error;
pub mod manager;
pub mod sse;

pub use center_api::{
    BlockedDeviceInfo, CenterDeviceInfo, CenterServiceInfo, CreatedRoomInvite, DeviceRoomInfo,
    EventStreamEnd, EventStreamError,
    FriendInfo,
    FriendRequestInfo, FriendSharedRoom, FriendsInfo, InviteUseInfo, RoomInfo, RoomInviteInfo,
    ProfileInfo, ProfileTierInfo,
    RoomMemberInfo, RoomMemberUpdateOutcome, RoomMembersInfo, RoomServerGroupInfo,
    RotateSecretOutcome, SecurityInfo, SecurityLoginInfo,
    SecuritySessionInfo, ServerGroupInfo, ShareResyncOutcome,
    ServiceDraft,
};
pub use elevated::run_elevated_helper_if_requested;
pub use error::{InstanceError, Result};
pub use manager::{
    detect_subnet_conflicts, CenterNetwork, CenterRoomNetwork, CenterStatus, CenterSupervise,
    InstanceManager, RunningInfo, TopologySample, TrafficSource,
};
