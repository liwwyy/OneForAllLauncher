use std::path::{Path, PathBuf};

use async_zip::base::read::seek::ZipFileReader;
use futures_lite::AsyncReadExt as _;
use oneclient_auth::MinecraftAccount;
use oneclient_common::{GameLoader, paths};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::compat::TokioAsyncReadCompatExt as _;

use super::{GameError, oneforall_release};

pub const DEFAULT_AUTH_URL: &str = "https://oneforall.tailbdaf19.ts.net:8443/authlib-injector";
pub const DEFAULT_PLUS_API: &str = "https://oneforall.tailbdaf19.ts.net";
const LEGACY_AUTH_URL: &str = "https://polycracked.taile52cd.ts.net:8443/authlib-injector";
const LEGACY_PLUS_API: &str = "https://polycracked.taile52cd.ts.net";
const REALMS_MAX_BYTES: usize = 1024 * 1024;
pub(super) const UNVERIFIED_REALMS: &str = "OneForAll cannot verify protection for this Minecraft version. Select another account to launch this instance.";
const GUARD_UNAVAILABLE: &str = "OneForAll could not prepare its bundled account guard. Reinstall the launcher beta or select another account.";

const BUNDLED_AGENT: &[u8] = include_bytes!(env!("ONEFORALL_BUNDLED_EOS_PATH"));
const BUNDLED_AGENT_VERSION: &str = include_str!("../../assets/oneforall-eos-agent-version.txt");
const GUARD_COMPATIBILITY: &str = include_str!("../../assets/oneforall-compatibility.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuardProfile {
    minecraft: String,
    loader: String,
    minimum_java: u32,
    realms_class: String,
    realms_sha256: String,
    realms_runtime_sha256: Option<String>,
    realms_library: Option<String>,
}

fn guard_profile(game: &str, loader: &str) -> Option<GuardProfile> {
    serde_json::from_str::<Vec<GuardProfile>>(GUARD_COMPATIBILITY)
        .ok()?
        .into_iter()
        .find(|profile| profile.minecraft == game && profile.loader == loader)
}

#[derive(Deserialize, Serialize)]
pub struct Settings {
    pub auth_url: String,
    #[serde(default = "default_plus_api")]
    pub plus_api_url: String,
    #[serde(default = "enabled")]
    pub enable_eos_agent: bool,
    #[serde(default = "enabled")]
    pub update_eos_agent: bool,
    #[serde(default)]
    pub agent_override: String,
}

fn default_plus_api() -> String {
    DEFAULT_PLUS_API.to_owned()
}

const fn enabled() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auth_url: DEFAULT_AUTH_URL.to_owned(),
            plus_api_url: default_plus_api(),
            enable_eos_agent: enabled(),
            update_eos_agent: enabled(),
            agent_override: String::new(),
        }
    }
}

impl Settings {
    pub async fn load() -> Result<Self, String> {
        let path = settings_path()?;
        if !polyio::try_exists(&path)
            .await
            .map_err(|error| error.to_string())?
        {
            return Ok(Self::default());
        }
        let mut settings: Self = polyio::read_json(path)
            .await
            .map_err(|_| "Could not read OneForAll settings.".to_owned())?;
        settings.normalize_endpoints()?;
        Ok(settings)
    }

    pub async fn save(&mut self) -> Result<(), String> {
        self.normalize_endpoints()?;
        polyio::write_json_atomic_private(settings_path()?, self)
            .await
            .map_err(|error| error.to_string())
    }

    fn normalize_endpoints(&mut self) -> Result<(), String> {
        if self.auth_url.trim().trim_end_matches('/') == LEGACY_AUTH_URL {
            self.auth_url = DEFAULT_AUTH_URL.to_owned();
        }
        self.plus_api_url = normalize_plus_api_url(&self.plus_api_url)?;
        if self.plus_api_url == LEGACY_PLUS_API {
            self.plus_api_url = default_plus_api();
        }
        Ok(())
    }

    pub fn uses_official_eos(&self) -> bool {
        self.enable_eos_agent && self.plus_api_url == DEFAULT_PLUS_API
    }
}

pub fn bundled_agent_version() -> &'static str {
    BUNDLED_AGENT_VERSION.trim()
}

pub async fn check_for_agent_updates() -> Result<Option<String>, &'static str> {
    oneforall_release::check_for_updates(bundled_agent_version())
        .await
        .map(|version| version.map(|version| version.to_string()))
}

fn normalize_plus_api_url(value: &str) -> Result<String, String> {
    let invalid = || {
        "Enter an HTTPS origin for the Plus backend, without credentials, a path, a query, or a fragment.".to_owned()
    };
    let value = value.trim();
    let Some((scheme, authority)) = value.split_once("://") else {
        return Err(invalid());
    };
    if !scheme.eq_ignore_ascii_case("https")
        || authority
            .strip_suffix('/')
            .unwrap_or(authority)
            .contains(['/', '\\', '@'])
        || value.chars().any(char::is_whitespace)
    {
        return Err(invalid());
    }

    let url = url::Url::parse(value).map_err(|_| invalid())?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid());
    }
    let host = url.host_str().ok_or_else(invalid)?;
    let name = host.trim_end_matches('.');
    let official = [
        "polyfrost.org",
        "polyfrost.cc",
        "minecraft.net",
        "minecraftservices.com",
        "mojang.com",
    ];
    if official.iter().any(|domain| {
        name == *domain
            || name
                .strip_suffix(*domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    }) {
        return Err("OneForAll accounts need a OneForAll-compatible Plus backend.".to_owned());
    }
    Ok(url.origin().ascii_serialization())
}

fn settings_path() -> Result<PathBuf, String> {
    paths::config_dir()
        .map(|directory| directory.join("oneforall-settings.json"))
        .map_err(|error| error.to_string())
}

pub(super) fn verify_authority(account: &MinecraftAccount) -> Result<(), GameError> {
    let authority = account.authlib_url();
    if authority == Some(LEGACY_AUTH_URL) {
        return Err(GameError::OneForAllLaunch(
            "This OneForAll account was added before the server moved. Use Sign into OneForAll to add it again before launching.",
        ));
    }
    if authority != Some(DEFAULT_AUTH_URL) {
        return Err(GameError::OneForAllLaunch(
            "This OneForAll beta supports Minecraft launch with the project Drasl server. Select a project OneForAll account or another account.",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum AgentSource {
    Bundled,
    Downloaded,
    Override,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LastAgentLaunch {
    pub version: String,
    pub source: AgentSource,
    pub guard_only: bool,
}

impl LastAgentLaunch {
    pub async fn load() -> Option<Self> {
        let path = paths::config_dir().ok()?.join("oneforall-last-agent.json");
        polyio::read_json(path).await.ok()
    }

    pub(super) async fn record(&self) {
        if let Ok(dir) = paths::config_dir()
            && polyio::write_json_atomic_private(dir.join("oneforall-last-agent.json"), self)
                .await
                .is_err()
        {
            tracing::warn!("Could not record the agent used for the OneForAll launch");
        }
        tracing::info!(version = %self.version, source = ?self.source, guard_only = self.guard_only, "Started with OneForAll agent");
    }
}

pub(super) async fn prepare(
    game: &str,
    loader: GameLoader,
    _loader_version: Option<&str>,
    java_major: u32,
    java_executable: &Path,
    client_jar: &Path,
    classpath: &str,
    jvm_args: &[String],
    local_play: bool,
) -> Result<([String; 2], LastAgentLaunch), GameError> {
    let loader_name = match loader {
        GameLoader::Vanilla | GameLoader::Fabric => "fabric",
        GameLoader::Ornithe => "ornithe",
        _ => return Err(GameError::OneForAllLaunch(UNVERIFIED_REALMS)),
    };
    // Obfuscated clients retain the tested mapping profiles. Named modern clients
    // are checked by the selected signed agent without a Minecraft version allowlist.
    let named = java_major >= 25 && loader_name == "fabric" && has_named_realms(client_jar).await;
    if !named {
        let guard = guard_profile(game, loader_name)
            .ok_or(GameError::OneForAllLaunch(UNVERIFIED_REALMS))?;
        if (loader == GameLoader::Vanilla && guard.realms_runtime_sha256.is_some())
            || java_major < guard.minimum_java
        {
            return Err(GameError::OneForAllLaunch(UNVERIFIED_REALMS));
        }
        let library;
        let realms_jar = if let Some(relative) = &guard.realms_library {
            library = paths::libraries_dir()
                .map_err(|_| GameError::OneForAllLaunch(UNVERIFIED_REALMS))?
                .join(relative);
            if !std::env::split_paths(classpath).any(|path| path == library) {
                return Err(GameError::OneForAllLaunch(UNVERIFIED_REALMS));
            }
            library.as_path()
        } else {
            client_jar
        };
        if !verified_realms(realms_jar, &guard).await {
            return Err(GameError::OneForAllLaunch(UNVERIFIED_REALMS));
        }
    }
    let settings = Settings::load()
        .await
        .map_err(|_| GameError::OneForAllLaunch("Could not read OneForAll settings."))?;
    let plus_api = &settings.plus_api_url;
    if jvm_args.iter().any(|arg| {
        if let Some(value) = arg.strip_prefix("-Dpolyplus.apiUrl=") {
            return value.trim_end_matches('/') != plus_api.as_str();
        }
        arg == "-Dpolyplus.apiUrl"
            || [
                "-Dminecraft.api.",
                "-Drealms.environment",
                "-Dauthlibinjector.",
            ]
            .iter()
            .any(|prefix| arg.starts_with(prefix))
    }) {
        return Err(GameError::OneForAllLaunch(
            "Remove custom authentication, Realms or Plus API overrides before launching with a OneForAll account.",
        ));
    }

    let use_eos = !local_play
        && settings.uses_official_eos()
        && matches!(loader, GameLoader::Fabric | GameLoader::Ornithe);
    let override_path = settings.agent_override.trim();
    let (mut path, mut version, mut source) = if use_eos && !override_path.is_empty() {
        let (path, version) = oneforall_release::verified_override(
            Path::new(override_path), game, loader_name, java_major, named,
        ).await.ok_or(GameError::OneForAllLaunch(
            "The Helper agent override could not be verified. Choose a compatible signed JAR with its release manifest and signature, or clear the override in OneForAll settings.",
        ))?;
        (path, version.to_string(), AgentSource::Override)
    } else if let Some((path, version)) = oneforall_release::find_agent(
        game,
        loader_name,
        java_major,
        named,
        bundled_agent_version(),
        settings.update_eos_agent,
    )
    .await
    {
        (path, version.to_string(), AgentSource::Downloaded)
    } else {
        (
            install_bundled_agent().await?,
            bundled_agent_version().to_owned(),
            AgentSource::Bundled,
        )
    };
    if named && !probe_realms(java_executable, &path, client_jar).await {
        if matches!(source, AgentSource::Downloaded) {
            path = install_bundled_agent().await?;
            version = bundled_agent_version().to_owned();
            source = AgentSource::Bundled;
        } else {
            return Err(GameError::OneForAllLaunch(UNVERIFIED_REALMS));
        }
        if !probe_realms(java_executable, &path, client_jar).await {
            return Err(GameError::OneForAllLaunch(UNVERIFIED_REALMS));
        }
    }
    let path = path
        .to_str()
        .filter(|path| !path.contains('='))
        .ok_or(GameError::OneForAllLaunch(GUARD_UNAVAILABLE))?;
    let mode = if use_eos { "" } else { "=guard" };
    Ok((
        [
            format!("-javaagent:{path}{mode}"),
            format!("-Dpolyplus.apiUrl={plus_api}"),
        ],
        LastAgentLaunch {
            version,
            source,
            guard_only: !use_eos,
        },
    ))
}

async fn install_bundled_agent() -> Result<PathBuf, GameError> {
    let path = paths::config_dir()
        .map_err(|_| GameError::OneForAllLaunch(GUARD_UNAVAILABLE))?
        .join("oneforall-eos-agent-cache")
        .join(format!(
            "bundled-{}.jar",
            polyio::to_hex(&Sha256::digest(BUNDLED_AGENT))
        ));
    let current = if tokio::fs::metadata(&path)
        .await
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() == BUNDLED_AGENT.len() as u64)
    {
        tokio::fs::read(&path)
            .await
            .ok()
            .is_some_and(|bytes| bytes == BUNDLED_AGENT)
    } else {
        false
    };
    if !current {
        polyio::write_atomic(&path, BUNDLED_AGENT)
            .await
            .map_err(|_| GameError::OneForAllLaunch(GUARD_UNAVAILABLE))?;
    }
    Ok(path)
}

async fn has_named_realms(client_jar: &Path) -> bool {
    let Ok(file) = tokio::fs::File::open(client_jar).await else {
        return false;
    };
    let Ok(zip) = ZipFileReader::new(tokio::io::BufReader::new(file).compat()).await else {
        return false;
    };
    zip.file()
        .entries()
        .iter()
        .filter(|entry| {
            entry.filename().as_bytes() == b"com/mojang/realmsclient/client/RealmsClient.class"
        })
        .count()
        == 1
}

async fn probe_realms(java: &Path, agent: &Path, client: &Path) -> bool {
    let mut command = tokio::process::Command::new(java);
    command
        .args(["-cp"])
        .arg(agent)
        .arg("org.oneforall.eos.GuardProbe")
        .arg(client)
        .env_remove("JAVA_TOOL_OPTIONS")
        .env_remove("JDK_JAVA_OPTIONS")
        .env_remove("_JAVA_OPTIONS")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    tokio::time::timeout(std::time::Duration::from_secs(10), command.status())
        .await
        .is_ok_and(|result| result.is_ok_and(|status| status.success()))
}

async fn verified_realms(client_jar: &Path, guard: &GuardProfile) -> bool {
    let Ok(file) = tokio::fs::File::open(client_jar).await else {
        return false;
    };
    let Ok(mut zip) = ZipFileReader::new(tokio::io::BufReader::new(file).compat()).await else {
        return false;
    };
    let mut matching = zip
        .file()
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.filename().as_bytes() == guard.realms_class.as_bytes());
    let Some((index, entry)) = matching.next() else {
        return false;
    };
    if matching.next().is_some() || entry.uncompressed_size() > REALMS_MAX_BYTES as u64 {
        return false;
    }
    let Ok(reader) = zip.reader_without_entry(index).await else {
        return false;
    };
    let mut bytes = Vec::new();
    reader
        .take((REALMS_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .is_ok()
        && bytes.len() <= REALMS_MAX_BYTES
        && polyio::to_hex(&Sha256::digest(bytes)) == guard.realms_sha256
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn launcher_uses_the_compatibility_matrix_from_the_bundled_agent() {
        let zip = async_zip::base::read::mem::ZipFileReader::new(BUNDLED_AGENT.to_vec())
            .await
            .unwrap();
        let index = zip
            .file()
            .entries()
            .iter()
            .position(|entry| entry.filename().as_bytes() == b"compatibility.json")
            .expect("agent contains the shared compatibility matrix");
        let mut reader = zip.reader_without_entry(index).await.unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes, GUARD_COMPATIBILITY.as_bytes());
    }

    #[test]
    fn real_game_profiles_are_scoped_to_a_loader_and_version() {
        let guard = guard_profile("26.4", "fabric").unwrap();
        assert!(guard.realms_class.ends_with(".class"));
        assert_eq!(guard.realms_sha256.len(), 64);
        assert!(guard_profile("26.4", "ornithe").is_none());
        assert!(guard_profile("0.0.0", "fabric").is_none());
    }

    #[test]
    fn wardrobe_beta_settings_keep_update_default() {
        let settings: Settings =
            serde_json::from_value(serde_json::json!({"auth_url": DEFAULT_AUTH_URL})).unwrap();
        assert!(settings.update_eos_agent);
        assert!(settings.enable_eos_agent);
        assert_eq!(settings.plus_api_url, DEFAULT_PLUS_API);
        assert!(settings.uses_official_eos());
    }

    #[test]
    fn migrates_only_the_old_project_endpoints_and_preserves_preferences() {
        let mut settings = Settings {
            auth_url: format!("{LEGACY_AUTH_URL}/"),
            plus_api_url: format!("{LEGACY_PLUS_API}/"),
            enable_eos_agent: false,
            update_eos_agent: false,
            agent_override: String::new(),
        };
        settings.normalize_endpoints().unwrap();
        assert_eq!(settings.auth_url, DEFAULT_AUTH_URL);
        assert_eq!(settings.plus_api_url, DEFAULT_PLUS_API);
        assert!(!settings.enable_eos_agent);
        assert!(!settings.update_eos_agent);

        settings.auth_url = "https://auth.example.org/authlib-injector".into();
        settings.plus_api_url = "https://plus.example.org/".into();
        settings.normalize_endpoints().unwrap();
        assert_eq!(
            settings.auth_url,
            "https://auth.example.org/authlib-injector"
        );
        assert_eq!(settings.plus_api_url, "https://plus.example.org");
    }

    #[test]
    fn plus_backend_accepts_only_independent_https_origins() {
        assert_eq!(
            normalize_plus_api_url(" HTTPS://Example.ORG:443/ ").unwrap(),
            "https://example.org"
        );
        for rejected in [
            "http://example.org",
            "https://user:pass@example.org",
            "https://@example.org",
            "https://example.org/plus",
            "https://example.org/.",
            "https://example.org/?x=1",
            "https://example.org/#fragment",
            "https://plus.polyfrost.org.",
            "https://sessionserver.mojang.com",
            "https://api.minecraftservices.com",
        ] {
            assert!(normalize_plus_api_url(rejected).is_err(), "{rejected}");
        }
    }

    #[test]
    fn custom_backends_and_disabled_eos_use_guard_only() {
        let mut settings = Settings::default();
        settings.enable_eos_agent = false;
        assert!(!settings.uses_official_eos());
        settings.enable_eos_agent = true;
        settings.plus_api_url = "https://plus.example.org".to_owned();
        assert!(!settings.uses_official_eos());
    }
}
