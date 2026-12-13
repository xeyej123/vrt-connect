pub mod auto_select;
pub mod backend;
pub mod config_gen;
pub mod latency;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod local_network;
pub mod metrics;
pub mod probe;
pub mod process;
pub mod split;
#[cfg(windows)]
pub mod tun;

pub use backend::{BackendError, CoreKind, CoreManager, RunningCore};
pub use config_gen::{GenError, generate_singbox_config, generate_xray_config};
pub use split::{CompiledSplit, compile_split_rules};
