//! The supported game and agent are checked before executing a downloaded release.
use std::path::{Path, PathBuf};
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use oneclient_common::paths;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use tokio::io::AsyncReadExt as _;

// This repository ID survives both the owner change and the rename.
const RELEASE_API: &str = "https://api.github.com/repositories/1493989042/releases?per_page=20";
const AGENT_REPOSITORIES: &[&str] = &[
    "liwwyy/oneforall-eos-agent",
    "OneForAllLauncher/oneforall-helper-agent",
];
const SIGNING_KEY: &str = include_str!("../../assets/oneforall-eos-agent.pub");
const MAX_JAR: usize = 8 * 1024 * 1024;
const MAX_INDEX: usize = 48 * 1024;
static UPDATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    #[serde(deserialize_with = "deserialize_version")]
    version: Version,
    file: String,
    size: usize,
    sha256: String,
    sha512: String,
    realms_guard: bool,
    #[serde(default)]
    dynamic_realms_guard: bool,
    plus_origin: String,
    eos_deployment_id: String,
    compatibility: Vec<SupportedRuntime>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SupportedRuntime {
    minecraft: String,
    loader: String,
    minimum_java: u32,
}

struct Target<'a> {
    minecraft: &'a str,
    loader: &'a str,
    java: u32,
    named: bool,
}

fn deserialize_version<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Version, D::Error> {
    let text = String::deserialize(deserializer)?;
    Version::parse(&text).map_err(serde::de::Error::custom)
}

#[derive(Deserialize, Serialize)]
struct SignedRelease {
    manifest: String,
    signature: String,
}

impl SignedRelease {
    fn verify(&self, key: &PublicKey) -> Option<Manifest> {
        let signature = Signature::decode(&self.signature).ok()?;
        key.verify(self.manifest.as_bytes(), &signature, false)
            .ok()?;
        let manifest: Manifest = serde_json::from_str(&self.manifest).ok()?;
        let safe_hex = |hash: &str, length: usize| {
            hash.len() == length && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        };
        (manifest.schema_version == 4
            && manifest.plus_origin == super::oneforall::DEFAULT_PLUS_API
            && safe_hex(&manifest.eos_deployment_id, 32)
            && !manifest.compatibility.is_empty()
            && manifest.realms_guard
            && manifest.size > 0
            && manifest.size <= MAX_JAR
            && safe_hex(&manifest.sha256, 64)
            && safe_hex(&manifest.sha512, 128)
            && manifest.version.pre.is_empty()
            && manifest.file == format!("oneforall-eos-agent-{}.jar", manifest.version))
        .then_some(manifest)
    }
}

impl Manifest {
    fn supports(&self, target: &Target<'_>) -> bool {
        (self.dynamic_realms_guard
            && target.named
            && target.loader == "fabric"
            && target.java >= 25)
            || self.compatibility.iter().any(|runtime| {
            runtime.minecraft == target.minecraft
                && runtime.loader == target.loader
                && target.java >= runtime.minimum_java
        })
    }

    fn cache_path(&self, dir: &Path) -> PathBuf {
        dir.join(format!("{}.jar", self.sha256))
    }

    fn matches(&self, data: &[u8]) -> bool {
        data.len() == self.size
            && polyio::to_hex(&Sha256::digest(data)) == self.sha256
            && polyio::to_hex(&Sha512::digest(data)) == self.sha512
    }

    async fn valid_jar(&self, path: &Path) -> bool {
        read_file(path, self.size)
            .await
            .is_some_and(|bytes| self.matches(&bytes))
    }
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    prerelease: bool,
    draft: bool,
}

impl GitHubRelease {
    fn stable_candidate(&self, minimum_version: &Version) -> Option<(Version, String)> {
        let version = Version::parse(self.tag_name.strip_prefix('v')?).ok()?;
        if self.prerelease || self.draft || !version.pre.is_empty() || &version <= minimum_version {
            return None;
        }
        let repository = AGENT_REPOSITORIES.iter().find(|repository| {
            self.html_url.eq_ignore_ascii_case(&format!(
                "https://github.com/{repository}/releases/tag/v{version}"
            ))
        })?;
        let download = format!("https://github.com/{repository}/releases/download/v{version}");
        Some((version, download))
    }
}

pub(super) async fn find_agent(
    game: &str,
    loader: &str,
    java: u32,
    named: bool,
    bundled_version: &str,
    updates: bool,
) -> Option<(PathBuf, Version)> {
    let bundled_version = Version::parse(bundled_version).ok()?;
    let target = Target {
        minecraft: game,
        loader,
        java,
        named,
    };
    let key = PublicKey::from_base64(SIGNING_KEY.trim()).ok()?;
    let dir = paths::config_dir().ok()?.join("oneforall-eos-agent-cache");
    let index = dir.join(if named {
        "release-dynamic.json".to_owned()
    } else {
        format!("release-{game}.json")
    });
    // Never make a second launch wait for another's artifact download.
    let update = UPDATE.try_lock().ok();
    let cached: Option<Manifest> = async {
        let bytes = read_file(&index, MAX_INDEX).await?;
        let signed: SignedRelease = serde_json::from_slice(&bytes).ok()?;
        signed
            .verify(&key)
            .filter(|manifest| manifest.version >= bundled_version && manifest.supports(&target))
    }
    .await;
    if updates
        && update.is_some()
        && let Ok(Ok(Some((signed, path)))) = tokio::time::timeout(
            Duration::from_secs(7),
            download(
                &dir,
                Some(&target),
                &key,
                cached
                    .as_ref()
                    .map_or(&bundled_version, |prior| &prior.version),
            ),
        )
        .await
        && polyio::write_json_atomic_private(&index, &signed)
            .await
            .is_ok()
    {
        let version = signed.verify(&key)?.version;
        return Some((path, version));
    }
    let cached = cached?;
    let path = cached.cache_path(&dir);
    cached
        .valid_jar(&path)
        .await
        .then_some((path, cached.version))
}

pub(super) async fn verified_override(
    path: &Path,
    game: &str,
    loader: &str,
    java: u32,
    named: bool,
) -> Option<(PathBuf, Version)> {
    if !path.is_absolute() {
        return None;
    }
    let dir = paths::config_dir().ok()?.join("oneforall-eos-agent-cache");
    let key = PublicKey::from_base64(SIGNING_KEY.trim()).ok()?;
    let cached = async {
        let index = read_file(
            &dir.join(if named {
                "release-dynamic.json".to_owned()
            } else {
                format!("release-{game}.json")
            }),
            MAX_INDEX,
        )
        .await?;
        serde_json::from_slice::<SignedRelease>(&index)
            .ok()?
            .verify(&key)
    }
    .await;
    let adjacent = async {
        let parent = path.parent()?;
        SignedRelease {
            manifest: String::from_utf8(
                read_file(&parent.join("agent-release.json"), 16 * 1024).await?,
            )
            .ok()?,
            signature: String::from_utf8(
                read_file(&parent.join("agent-release.json.minisig"), 1024).await?,
            )
            .ok()?,
        }
        .verify(&key)
    }
    .await;
    let bytes = read_file(path, MAX_JAR).await?;
    let target = Target {
        minecraft: game,
        loader,
        java,
        named,
    };
    let manifest = adjacent
        .into_iter()
        .chain(cached)
        .find(|manifest| manifest.supports(&target) && manifest.matches(&bytes))?;
    let verified = manifest.cache_path(&dir);
    if !manifest.valid_jar(&verified).await {
        polyio::write_atomic(&verified, bytes).await.ok()?;
    }
    Some((verified, manifest.version))
}

pub(super) async fn check_for_updates(bundled: &str) -> Result<Option<Version>, &'static str> {
    const ERROR: &str = "Could not verify a Helper agent update. Try again later.";
    let _guard = UPDATE
        .try_lock()
        .map_err(|_| "An agent update check is already running.")?;
    let bundled = Version::parse(bundled).map_err(|_| ERROR)?;
    let key = PublicKey::from_base64(SIGNING_KEY.trim()).map_err(|_| ERROR)?;
    let dir = paths::config_dir()
        .map_err(|_| ERROR)?
        .join("oneforall-eos-agent-cache");
    let Some((signed, _)) = tokio::time::timeout(
        Duration::from_secs(12),
        download(&dir, None, &key, &bundled),
    )
    .await
    .map_err(|_| ERROR)?
    .map_err(|_| ERROR)?
    else {
        return Ok(None);
    };
    let manifest = signed.verify(&key).ok_or(ERROR)?;
    if manifest.dynamic_realms_guard {
        polyio::write_json_atomic_private(&dir.join("release-dynamic.json"), &signed)
            .await
            .map_err(|_| ERROR)?;
    }
    for runtime in &manifest.compatibility {
        if !runtime
            .minecraft
            .bytes()
            .all(|c| c.is_ascii_digit() || c == b'.')
        {
            continue;
        }
        let index = dir.join(format!("release-{}.json", runtime.minecraft));
        let prior = async {
            let bytes = read_file(&index, MAX_INDEX).await?;
            let signed = serde_json::from_slice::<SignedRelease>(&bytes).ok()?;
            signed.verify(&key)
        }
        .await;
        if prior.is_some_and(|prior| prior.version > manifest.version) {
            continue;
        }
        polyio::write_json_atomic_private(index, &signed)
            .await
            .map_err(|_| ERROR)?;
    }
    Ok(Some(manifest.version))
}

async fn download(
    dir: &Path,
    target: Option<&Target<'_>>,
    key: &PublicKey,
    minimum_version: &Version,
) -> Result<Option<(SignedRelease, PathBuf)>, ()> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .user_agent("OneForAllLauncher/EOS-Agent")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 4
                && attempt.url().scheme() == "https"
                && matches!(
                    attempt.url().host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| ())?;
    let releases: Vec<GitHubRelease> =
        serde_json::from_slice(&fetch(&client, RELEASE_API, 192 * 1024).await.ok_or(())?)
            .map_err(|_| ())?;
    let mut candidates: Vec<_> = releases
        .iter()
        .filter_map(|release| release.stable_candidate(minimum_version))
        .collect();
    candidates.sort_unstable_by(|(left, _), (right, _)| right.cmp(left));

    let has_updates = !candidates.is_empty();
    for (version, base) in candidates.into_iter().take(4) {
        let Some(candidate) = candidate(&client, dir, target, key, version, &base).await else {
            continue;
        };
        return Ok(Some(candidate));
    }
    if target.is_none() && has_updates {
        Err(())
    } else {
        Ok(None)
    }
}

async fn candidate(
    client: &reqwest::Client,
    dir: &Path,
    target: Option<&Target<'_>>,
    key: &PublicKey,
    version: Version,
    base: &str,
) -> Option<(SignedRelease, PathBuf)> {
    let signed = SignedRelease {
        manifest: String::from_utf8(
            fetch(client, &format!("{base}/agent-release.json"), 16 * 1024).await?,
        )
        .ok()?,
        signature: String::from_utf8(
            fetch(client, &format!("{base}/agent-release.json.minisig"), 1024).await?,
        )
        .ok()?,
    };
    let release = signed.verify(key)?;
    if release.version != version || target.is_some_and(|target| !release.supports(target)) {
        return None;
    }
    let path = release.cache_path(dir);
    if !release.valid_jar(&path).await {
        let bytes = fetch(client, &format!("{base}/{}", release.file), release.size).await?;
        if !release.matches(&bytes) {
            return None;
        }
        polyio::write_atomic(&path, bytes).await.ok()?;
    }
    Some((signed, path))
}

async fn read_file(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let file = tokio::fs::File::open(path).await.ok()?;
    let metadata = file.metadata().await.ok()?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

async fn fetch(client: &reqwest::Client, url: &str, limit: usize) -> Option<Vec<u8>> {
    let mut response = client.get(url).send().await.ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|len| len > limit as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_stable_agents_under_both_repository_names() {
        let minimum = Version::new(0, 3, 0);
        let mut release = GitHubRelease {
            tag_name: "v0.3.1".into(),
            html_url: String::new(),
            prerelease: false,
            draft: false,
        };
        for repository in AGENT_REPOSITORIES {
            release.html_url = format!("https://github.com/{repository}/releases/tag/v0.3.1");
            assert_eq!(
                release.stable_candidate(&minimum),
                Some((
                    Version::new(0, 3, 1),
                    format!("https://github.com/{repository}/releases/download/v0.3.1")
                ))
            );
        }
        assert!(release.stable_candidate(&Version::new(0, 3, 1)).is_none());
        release.draft = true;
        assert!(release.stable_candidate(&minimum).is_none());
        release.draft = false;
        release.html_url =
            "https://github.com/unknown/oneforall-helper-agent/releases/tag/v0.3.1".into();
        assert!(release.stable_candidate(&minimum).is_none());
    }

    #[test]
    fn manifest_matches_version_loader_and_java_independently() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "schemaVersion": 4, "version": "0.3.0", "file": "test.jar",
            "plusOrigin": super::super::oneforall::DEFAULT_PLUS_API,
            "eosDeploymentId": "00000000000000000000000000000000",
            "size": 1, "sha256": "", "sha512": "", "realmsGuard": true,
            "compatibility": [
                {"minecraft": "1.21.1", "loader": "fabric", "minimumJava": 21},
                {"minecraft": "1.8.9", "loader": "ornithe", "minimumJava": 25}
            ]
        }))
        .unwrap();
        let target = Target {
            minecraft: "1.21.1",
            loader: "fabric",
            java: 21,
            named: false,
        };
        assert!(manifest.supports(&target));
        assert!(!manifest.supports(&Target {
            loader: "ornithe",
            ..target
        }));
        assert!(!manifest.supports(&Target { java: 17, ..target }));
        assert!(manifest.supports(&Target {
            minecraft: "1.8.9",
            loader: "ornithe",
            java: 25,
            ..target
        }));
    }

    #[test]
    fn dynamic_agent_accepts_new_named_clients_with_verified_capability() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "schemaVersion": 4, "version": "0.4.0", "file": "oneforall-eos-agent-0.4.0.jar",
            "size": 1, "sha256": "", "sha512": "", "realmsGuard": true,
            "dynamicRealmsGuard": true, "plusOrigin": super::super::oneforall::DEFAULT_PLUS_API,
            "eosDeploymentId": "00000000000000000000000000000000", "compatibility": []
        }))
        .unwrap();
        let target = Target {
            minecraft: "99.9.1",
            loader: "fabric",
            java: 25,
            named: true,
        };
        assert!(manifest.supports(&target));
        assert!(!manifest.supports(&Target {
            named: false,
            ..target
        }));
        assert!(!manifest.supports(&Target { java: 21, ..target }));
    }

    #[test]
    fn verifies_signed_stable_release_for_production() {
        let key = PublicKey::from_base64(SIGNING_KEY.trim()).expect("release public key");
        let mut signed = SignedRelease {
            manifest: include_str!("../../tests/fixtures/eos-stable/agent-release.json").to_owned(),
            signature: include_str!("../../tests/fixtures/eos-stable/agent-release.json.minisig")
                .to_owned(),
        };
        let manifest = signed.verify(&key).expect("signed stable release fixture");
        let target = Target {
            minecraft: "26.4",
            loader: "fabric",
            java: 25,
            named: false,
        };
        assert!(manifest.supports(&target));
        assert!(!manifest.supports(&Target {
            minecraft: "26.5",
            ..target
        }));
        assert!(!manifest.supports(&Target { java: 21, ..target }));
        assert!(!manifest.matches(b"unverified jar"));
        signed.manifest = signed
            .manifest
            .replace("oneforall.tailbdaf19.ts.net", "example.org");
        assert!(signed.verify(&key).is_none());
    }
}
