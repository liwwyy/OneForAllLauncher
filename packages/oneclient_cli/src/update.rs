use std::time::Duration;

use cargo_packager_updater::{Config, Error, Update, UpdaterBuilder, WindowsConfig};
use oneclient_java::{HostArch, HostOs, HostTarget};

pub const UPDATER_PUBKEY: &str = include_str!("../../oneclient_app/assets/updater.pub");
pub const UPDATER_ENDPOINT: &str =
    "https://github.com/OneForAllLauncher/OneForAllLauncher/releases/latest/download/latest.json";
pub const LEGACY_UPDATER_ENDPOINT: &str =
    "https://github.com/liwwyy/OneForAllLauncher/releases/latest/download/latest.json";
pub const RELEASES_URL: &str =
    "https://github.com/OneForAllLauncher/OneForAllLauncher/releases/latest";

pub fn can_self_update() -> bool {
    if cfg!(debug_assertions) {
        return false;
    }

    if [
        "ONEFORALL_DISABLE_AUTOUPDATE",
        "ONECLIENT_DISABLE_AUTOUPDATE",
    ]
    .iter()
    .any(|key| std::env::var_os(key).is_some_and(|value| value.eq_ignore_ascii_case("1")))
    {
        return false;
    }

    #[cfg(target_os = "linux")]
    {
        std::env::var_os("APPIMAGE").is_some()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

pub fn check_for_update() -> anyhow::Result<Option<Update>> {
    let current: cargo_packager_updater::semver::Version = env!("CARGO_PKG_VERSION").parse()?;
    let config = Config {
        endpoints: vec![UPDATER_ENDPOINT.parse()?, LEGACY_UPDATER_ENDPOINT.parse()?],
        pubkey: UPDATER_PUBKEY.trim().into(),
        // The NSIS installer recreates the desktop and start menu shortcuts on every passive
        // install unless told not to, which brings back a shortcut the user deleted
        windows: Some(WindowsConfig {
            installer_args: Some(vec!["/NS".into()]),
            ..Default::default()
        }),
    };
    let builder =
        || UpdaterBuilder::new(current.clone(), config.clone()).timeout(Duration::from_secs(30));
    let mut update = if let Some(target) =
        native_update_target(HostTarget::CURRENT, HostTarget::native().arch)
    {
        match builder().target(target).build()?.check() {
            Err(Error::TargetNotFound(_)) => {
                tracing::info!(
                    target,
                    "release has no native build, keeping this architecture"
                );
                builder().build()?.check()?
            }
            result => result?,
        }
    } else {
        builder().build()?.check()?
    };
    if let Some(update) = &mut update {
        // Large packages need more time than the small metadata request.
        update.timeout = Some(Duration::from_secs(30 * 60));
    }
    Ok(update)
}

fn native_update_target(built_for: HostTarget, native: HostArch) -> Option<&'static str> {
    match (built_for.os, built_for.arch, native) {
        (HostOs::Windows, HostArch::X86_64, HostArch::Aarch64) => Some("windows-aarch64"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_emulated_windows_x64_build_moves_to_arm64() {
        let target = |os, arch, native| native_update_target(HostTarget { arch, os }, native);
        let (x64, arm64) = (HostArch::X86_64, HostArch::Aarch64);

        assert_eq!(target(HostOs::Windows, x64, arm64), Some("windows-aarch64"));
        assert_eq!(target(HostOs::Windows, x64, x64), None);
        assert_eq!(target(HostOs::Windows, arm64, arm64), None);
        assert_eq!(target(HostOs::MacOs, x64, arm64), None);
    }
}
