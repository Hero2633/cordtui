//! 核心领域模型、错误类型与统一端口抽象（CoreBackend / ProfileStore）。
//! 本 crate 严禁引入任何网络传输、文件系统实现或终端 UI 依赖。

pub mod backend;
pub mod backup;
pub mod compatibility;
pub mod config_override;
pub mod daemon_proto;
pub mod error;
pub mod mock;
pub mod model;
pub mod profile;
pub mod release;
pub mod stats;
pub mod sysproxy;

pub use backend::{BackendCapabilities, CoreBackend, StreamEvent, StreamSubscription};
pub use backup::{
    BackupExportReport, BackupExportRequest, BackupInspectReport, BackupRestoreReport,
    BackupRestoreRequest, BackupScope, RestoreStrategy,
};
pub use config_override::{
    ConfigOverrideSaveResult, ConfigOverrides, DnsOverrides, GeneralOverrides, NetworkOverrides,
    NtpOverrides, SnifferOverrides, TunOverrides, format_masked_auth_list, mask_auth_entry,
    redact_auth_secrets, validate_port_conflicts,
};
pub use daemon_proto::{
    CTL_PROTOCOL_VERSION, CtlEnvelope, CtlError, CtlMessage, CtlRequest, CtlResponse,
    CtlStreamEvent, CtlStreamFrame, CtlStreamKind,
};
pub use error::BackendError;
pub use mock::{
    MockBackend, MockCall, MockProfileStore, MockSnapshot, MockSystemProxyController,
    SystemProxyCall,
};
pub use model::*;
pub use profile::{
    AgeKeyPatch, BindingImpact, NodeBinding, NodeMatch, NodeSource, NodeSourcePage, NodeSync,
    NodeSyncEdit, NodeSyncImpact, NodeSyncReport, NodeSyncResult, NodeSyncStats, NodeSyncView,
    ProfileEntry, ProfileExportResult, ProfilePatch, ProfilePreview, ProfileStore,
    ProfileUpdateBatch, ProfileUpdateResult, ProfileValidationReport, ValidationWarning,
};
pub use stats::*;
pub use sysproxy::{SystemProxyController, SystemProxyStatus};
