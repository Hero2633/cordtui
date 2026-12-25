//! 核心领域模型、错误类型与统一端口抽象（CoreBackend / ProfileStore）。
//! 本 crate 严禁引入任何网络传输、文件系统实现或终端 UI 依赖。

pub mod backend;
pub mod error;
pub mod mock;
pub mod model;
pub mod profile;
pub mod stats;
pub mod sysproxy;

pub use backend::{BackendCapabilities, CoreBackend, StreamEvent, StreamSubscription};
pub use error::BackendError;
pub use mock::{
    MockBackend, MockCall, MockProfileStore, MockSnapshot, MockSystemProxyController,
    SystemProxyCall,
};
pub use model::*;
pub use profile::{ProfileEntry, ProfileStore, ProfileValidationReport, ValidationWarning};
pub use stats::*;
pub use sysproxy::{SystemProxyController, SystemProxyStatus};
