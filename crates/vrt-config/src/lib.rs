pub mod settings;
pub mod storage;

pub use settings::{
    AppSettings, CorePaths, DnsMode, DomainRouting, DomainRule, Language, RouteAction, RoutingMode,
    SplitMode, SplitRule, normalize_domain_suffix,
};
pub use storage::Storage;
