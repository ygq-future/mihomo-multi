pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_USER_AGENT: &str = concat!("mihomo-multi/", env!("CARGO_PKG_VERSION"), " (clash.meta)");
/// Fallback Mihomo semver used in default subscription User-Agent when the local core version is unavailable.
pub const FALLBACK_MIHOMO_VERSION: &str = "1.19.23";
pub const GITHUB_OWNER: &str = "ygq-future";
pub const GITHUB_REPO: &str = "mihomo-multi";
