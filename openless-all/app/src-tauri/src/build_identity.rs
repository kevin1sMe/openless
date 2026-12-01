//! Installation namespaces are fixed in the binary, independent of launch environment.
#[cfg(target_os = "macos")]
mod mac_identity {
    // Only the explicit local packaging script sets these build-time values.
    pub const DIRECTORY: &str = match option_env!("OPENLESS_SPEAKER_LAB_DIRECTORY") {
        Some(v) => v,
        None => "OpenLess",
    };
    pub const BUNDLE_ID: &str = match option_env!("OPENLESS_SPEAKER_LAB_BUNDLE_ID") {
        Some(v) => v,
        None => "com.openless.app",
    };
    pub const SIWC_SERVICE: &str = match option_env!("OPENLESS_SPEAKER_LAB_CREDENTIAL_SERVICE") {
        Some(v) => v,
        None => "com.openless.app.siwc",
    };
}
#[cfg(target_os = "macos")]
pub(crate) use mac_identity::{BUNDLE_ID, DIRECTORY, SIWC_SERVICE};
#[cfg(not(target_os = "macos"))]
pub(crate) const DIRECTORY: &str = "OpenLess";
#[cfg(not(target_os = "macos"))]
pub(crate) const BUNDLE_ID: &str = "com.openless.app";
#[cfg(not(target_os = "macos"))]
pub(crate) const SIWC_SERVICE: &str = "com.openless.app.siwc";

// Temporary product hold. Keep native window, shortcut and request gates aligned.
pub(crate) fn ask_anything_available() -> bool {
    ask_anything_available_for_version(
        env!("CARGO_PKG_VERSION_PRE"),
        env!("CARGO_PKG_VERSION")
            .split_once('+')
            .map_or("", |(_, build)| build),
    )
}

pub(crate) fn ask_anything_available_for_version(_prerelease: &str, _build: &str) -> bool {
    false
}

pub(crate) fn platform_capabilities() -> openless_core::PlatformCapabilities {
    openless_core::PlatformCapabilities::current()
}

#[cfg(test)]
mod tests {
    #[test]
    fn ask_anything_is_temporarily_disabled_in_every_channel() {
        for (prerelease, build) in [
            ("dev.noask.1", ""), ("Beta.2", "build.noask.20261123"),
            ("", ""), ("Dev.1", ""), ("dev.1", ""), ("Beta.2", "build.20261123"),
        ] {
            assert!(!super::ask_anything_available_for_version(prerelease, build));
        }
    }
}
