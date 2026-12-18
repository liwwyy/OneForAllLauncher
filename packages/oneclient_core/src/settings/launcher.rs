use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use oneclient_cluster::GameSettingsProfile;

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ViewLayout {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum LaunchBehaviour {
    #[default]
    KeepVisible,
    HideWhilePlaying,
    CloseLauncher,
}

impl LaunchBehaviour {
    pub const ALL: [Self; 3] = [
        Self::KeepVisible,
        Self::HideWhilePlaying,
        Self::CloseLauncher,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::KeepVisible => "Keep visible",
            Self::HideWhilePlaying => "Hide while playing",
            Self::CloseLauncher => "Close completely",
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ViewState {
    pub layout: ViewLayout,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub filters: BTreeMap<String, String>,
}

pub const CURRENT_SETTINGS_VERSION: u32 = 3;

const LEGACY_DEFAULT_MEM_MAX: u32 = 4096;

const PRE_V3_MIN_DEFAULT_MEM_MAX: u32 = 2048;

/// Newest game log lines kept in memory for the live log view, `0` keeps the
/// whole session. The full log is always on disk either way
pub const DEFAULT_LIVE_LOG_LINES: usize = 20_000;

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct LauncherSettings {
    pub settings_version: u32,
    pub log_debug: bool,
    pub auto_update: bool,
    pub crash_reporting: bool,
    pub discord_enabled: bool,
    pub max_concurrent_requests: usize,
    pub global_game_settings: GameSettingsProfile,
    pub allow_parallel_running_clusters: bool,
    pub launch_behaviour: LaunchBehaviour,
    pub open_game_log_on_launch: bool,
    pub live_log_lines: usize,
    pub run_in_background: bool,
    pub show_tray_icon: bool,
    pub dynamic_background_enabled: bool,
    pub start_maximized: bool,
    /// Windows only: `None` detects whether the GPU needs the frame-style workaround,
    /// `Some(true)`/`Some(false)` forces it on or off
    pub window_frame_fix: Option<bool>,
    pub animations_enabled: bool,
    pub theme: String,
    pub accent_color: Option<String>,
    pub language: Option<String>,
    pub view_states: BTreeMap<String, ViewState>,
    pub seen_onboarding: bool,
    pub skip_microsoft_java: bool,
    pub microsoft_java_migrated: bool,
    pub accepted_tos_version: u32,
    pub accepted_privacy_version: u32,
    pub declined_tos: bool,
    #[serde(default)]
    pub oneforall_consent: OneForAllConsent,
    pub seen_versions: Vec<String>,
    pub seen_changelog_version: Option<String>,
    pub acknowledged_disable_warnings: Vec<String>,
    pub pending_release_migrations: Vec<String>,
    pub modrinth_api_key: Option<String>,
    pub curseforge_api_key: Option<String>,
    pub custom_api_endpoint: Option<String>,
    pub custom_meta_url_base: Option<String>,
    pub custom_plus_endpoint: Option<String>,
    pub nightly_bundles: bool,
    pub cloud_sync: Option<bool>,
    pub data_dir: Option<PathBuf>,
    /// Resolved onboarding selection, kept separately from later moves.
    pub game_library_reset_dir: Option<PathBuf>,
    /// A selected/shared library must never be offered as disposable move leftovers.
    pub reused_data_dir: bool,
    pub previous_data_dir: Option<PathBuf>,
}

impl LauncherSettings {
    pub fn view_state(&self, key: &str) -> ViewState {
        self.view_states.get(key).cloned().unwrap_or_default()
    }

    pub fn set_view_state(&mut self, key: impl Into<String>, state: ViewState) {
        self.view_states.insert(key.into(), state);
    }
}

impl LauncherSettings {
    /// Brings a file written by an older launcher up to the current defaults
    pub fn migrate(&mut self) {
        if self.settings_version < 2 {
            // Had no toggle so a saved `false` was never the user's choice
            // dedicated clusters plus one shared cluster may now run together
            self.allow_parallel_running_clusters = true;
        }
        if self.settings_version < 3 {
            self.forget_stored_default_memory(pre_v3_stored_default(
                oneclient_common::total_ram_mb(),
            ));
        }
        self.settings_version = CURRENT_SETTINGS_VERSION;
    }

    fn forget_stored_default_memory(&mut self, default_mb: u32) {
        let mem_max = &mut self.global_game_settings.mem_max;
        if matches!(*mem_max, Some(mb) if mb == LEGACY_DEFAULT_MEM_MAX || mb == default_mb) {
            *mem_max = None;
        }
    }
}

fn pre_v3_stored_default(total_mb: u32) -> u32 {
    oneclient_common::default_mem_max_for_total(total_mb).max(PRE_V3_MIN_DEFAULT_MEM_MAX)
}

impl Default for LauncherSettings {
    fn default() -> Self {
        Self {
            settings_version: CURRENT_SETTINGS_VERSION,
            log_debug: false,
            auto_update: false, // Users opt in during onboarding or in Launcher settings.
            crash_reporting: true,
            discord_enabled: true,
            max_concurrent_requests: 25,
            global_game_settings: GameSettingsProfile::default_global_profile(),
            allow_parallel_running_clusters: true,
            launch_behaviour: LaunchBehaviour::default(),
            open_game_log_on_launch: true,
            live_log_lines: DEFAULT_LIVE_LOG_LINES,
            // Mac apps stay in the Dock when their window closes
            run_in_background: cfg!(target_os = "macos"),
            show_tray_icon: true,
            dynamic_background_enabled: true,
            start_maximized: false,
            window_frame_fix: None,
            animations_enabled: true,
            theme: "dark".to_string(),
            accent_color: None,
            language: None,
            view_states: BTreeMap::new(),
            seen_onboarding: false,
            skip_microsoft_java: false,
            microsoft_java_migrated: false,
            accepted_tos_version: 0,
            accepted_privacy_version: 0,
            declined_tos: false,
            oneforall_consent: OneForAllConsent::default(),
            seen_versions: Vec::new(),
            seen_changelog_version: None,
            acknowledged_disable_warnings: Vec::new(),
            pending_release_migrations: Vec::new(),
            modrinth_api_key: None,
            curseforge_api_key: None,
            custom_api_endpoint: None,
            custom_meta_url_base: None,
            custom_plus_endpoint: None,
            nightly_bundles: false,
            cloud_sync: None,
            data_dir: None,
            game_library_reset_dir: None,
            reused_data_dir: false,
            previous_data_dir: None,
        }
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn upgrades_keep_the_existing_fork_library_including_custom_locations() {
        let own: LauncherSettings =
            serde_json::from_str(r#"{"seen_onboarding":true,"data_dir":null}"#).unwrap();
        assert!(own.data_dir.is_none());
        assert!(!own.reused_data_dir);
        let custom: LauncherSettings =
            serde_json::from_str(r#"{"seen_onboarding":true,"data_dir":"/old/fork-library"}"#)
                .unwrap();
        assert_eq!(
            custom.data_dir.as_deref(),
            Some(std::path::Path::new("/old/fork-library"))
        );
        assert!(!custom.reused_data_dir);
    }

    #[test]
    fn retired_preview_setting_is_ignored_on_upgrade() {
        let settings: LauncherSettings =
            serde_json::from_str(r#"{"preview_compatibility":true,"auto_update":false}"#).unwrap();
        assert!(!settings.auto_update);
        assert!(
            serde_json::to_value(settings)
                .unwrap()
                .get("preview_compatibility")
                .is_none()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn migrated(mem_max: Option<u32>, default_mb: u32) -> Option<u32> {
        let mut settings = LauncherSettings::default();
        settings.global_game_settings.mem_max = mem_max;
        settings.forget_stored_default_memory(default_mb);
        settings.global_game_settings.mem_max
    }

    #[test]
    fn only_a_stored_default_heap_is_cleared() {
        assert_eq!(migrated(Some(4096), 3072), None);
        assert_eq!(migrated(Some(3072), 3072), None);
        assert_eq!(migrated(Some(6144), 3072), Some(6144));
    }

    #[test]
    fn a_pre_v3_small_machine_default_is_cleared() {
        assert_eq!(pre_v3_stored_default(3987), 2048);
        assert_eq!(migrated(Some(2048), pre_v3_stored_default(3987)), None);
        assert_eq!(
            migrated(Some(1536), pre_v3_stored_default(3987)),
            Some(1536)
        );
        assert_eq!(pre_v3_stored_default(16290), 4096);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OneForAllConsent {
    #[default]
    Unreviewed,
    Accepted {
        terms: u32,
        privacy: u32,
    },
    Declined,
}

impl OneForAllConsent {
    pub fn needs_review(self, terms: u32, privacy: u32) -> bool {
        match self {
            Self::Unreviewed => true,
            Self::Accepted {
                terms: saved_terms,
                privacy: saved_privacy,
            } => saved_terms < terms || saved_privacy < privacy,
            Self::Declined => false,
        }
    }
}

#[cfg(test)]
mod provider_consent_tests {
    use super::*;

    #[test]
    fn older_settings_preserve_official_acceptance_and_leave_oneforall_unreviewed() {
        let settings: LauncherSettings =
            serde_json::from_str(r#"{"accepted_tos_version":4,"accepted_privacy_version":2}"#)
                .unwrap();
        assert_eq!(settings.accepted_tos_version, 4);
        assert_eq!(settings.accepted_privacy_version, 2);
        assert_eq!(settings.oneforall_consent, OneForAllConsent::Unreviewed);
        assert!(settings.oneforall_consent.needs_review(1, 1));
        let accepted = OneForAllConsent::Accepted {
            terms: 2,
            privacy: 1,
        };
        assert!(!accepted.needs_review(2, 1));
        assert!(accepted.needs_review(2, 2));
        assert!(accepted.needs_review(3, 1));
        assert!(!OneForAllConsent::Declined.needs_review(3, 2));
    }
}
