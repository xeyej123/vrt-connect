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

/// Numeric version key used to pick the newest core directory. Lexicographic
/// sorting would put `1.9.0` above `1.14.6`, which silently selects an older
/// core after a version-number width change.
pub(crate) fn version_key(version: &str) -> Vec<u64> {
    version
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::version_key;

    #[test]
    fn version_keys_compare_numerically() {
        assert!(version_key("1.14.6") > version_key("1.9.9"));
        assert!(version_key("26.11.9") > version_key("9.99.99"));
        assert!(version_key("1.14.10") > version_key("1.14.6"));
        assert_eq!(version_key("1.14.6"), vec![1, 14, 6]);
    }
}
