//! The supported game and agent are checked before executing a downloaded release.
use std::path::{Path, PathBuf};
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use oneclient_common::paths;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use tokio::io::AsyncReadExt as _;

const RELEASE_API: &str =
    "https://api.github.com/repos/liwwyy/oneforall-eos-agent/releases?per_page=20";
const RELEASE_DOWNLOAD: &str = "https://github.com/liwwyy/oneforall-eos-agent/releases/download";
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
    minecraft: Option<String>,
    fabric_loader_minimum: Option<String>,
    #[serde(default)]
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
    loader_version: &'a str,
    java: u32,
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
        (matches!(manifest.schema_version, 2 | 3)
            && (manifest.schema_version != 3 || !manifest.compatibility.is_empty())
            && manifest.realms_guard
            && manifest.size > 0
            && manifest.size <= MAX_JAR
            && safe_hex(&manifest.sha256, 64)
            && safe_hex(&manifest.sha512, 128)
            && !manifest.version.pre.is_empty()
            && manifest.file == format!("oneforall-eos-agent-{}.jar", manifest.version))
        .then_some(manifest)
    }
}

impl Manifest {
    fn supports(&self, target: &Target<'_>) -> bool {
        if self.schema_version == 2 {
            let loader_version = target
                .loader_version
                .strip_prefix("fabric-loader-")
                .unwrap_or(target.loader_version);
            return target.loader == "fabric"
                && target.java >= 25
                && self.minecraft.as_deref() == Some(target.minecraft)
                && Version::parse(loader_version)
                    .ok()
                    .zip(
                        self.fabric_loader_minimum
                            .as_deref()
                            .and_then(|value| Version::parse(value).ok()),
                    )
                    .is_some_and(|(installed, minimum)| installed >= minimum);
        }

        self.compatibility.iter().any(|runtime| {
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
    prerelease: bool,
    draft: bool,
}

pub(super) async fn find_agent(
    game: &str,
    loader: &str,
    loader_version: &str,
    java: u32,
    bundled_version: &str,
    updates: bool,
) -> Option<PathBuf> {
    let bundled_version = Version::parse(bundled_version).ok()?;
    let target = Target {
        minecraft: game,
        loader,
        loader_version,
        java,
    };
    let key = PublicKey::from_base64(SIGNING_KEY.trim()).ok()?;
    let dir = paths::config_dir().ok()?.join("oneforall-eos-agent-cache");
    let index = dir.join(format!("release-{game}.json"));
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
        && let Ok(Some((signed, path))) = tokio::time::timeout(
            Duration::from_secs(7),
            download(
                &dir,
                &target,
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
        return Some(path);
    }
    let cached = cached?;
    let path = cached.cache_path(&dir);
    cached.valid_jar(&path).await.then_some(path)
}

async fn download(
    dir: &Path,
    target: &Target<'_>,
    key: &PublicKey,
    minimum_version: &Version,
) -> Option<(SignedRelease, PathBuf)> {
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
        .ok()?;
    let releases: Vec<GitHubRelease> =
        serde_json::from_slice(&fetch(&client, RELEASE_API, 192 * 1024).await?).ok()?;
    let mut versions: Vec<Version> = releases
        .into_iter()
        .filter(|release| release.prerelease && !release.draft)
        .filter_map(|release| Version::parse(release.tag_name.strip_prefix('v')?).ok())
        .filter(|version| !version.pre.is_empty() && version >= minimum_version)
        .collect();
    versions.sort_unstable_by(|left, right| right.cmp(left));

    for version in versions.into_iter().take(4) {
        let Some(candidate) = candidate(&client, dir, target, key, version).await else {
            continue;
        };
        return Some(candidate);
    }
    None
}

async fn candidate(
    client: &reqwest::Client,
    dir: &Path,
    target: &Target<'_>,
    key: &PublicKey,
    version: Version,
) -> Option<(SignedRelease, PathBuf)> {
    let base = format!("{RELEASE_DOWNLOAD}/v{version}");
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
    if release.version != version || !release.supports(target) {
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
    fn manifest_matches_version_loader_and_java_independently() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "schemaVersion": 3, "version": "0.3.0-beta.2", "file": "test.jar",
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
            loader_version: "0.18.4",
            java: 21,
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
    fn prerelease_requires_signed_compatibility_and_artifact_bytes() {
        let key = PublicKey::decode(include_str!(
            "../../tests/fixtures/eos-prerelease/fixture.pub"
        ))
        .expect("fixture public key");
        let mut signed = SignedRelease {
            manifest: include_str!("../../tests/fixtures/eos-prerelease/agent-release.json")
                .to_owned(),
            signature: include_str!(
                "../../tests/fixtures/eos-prerelease/agent-release.json.minisig"
            )
            .to_owned(),
        };
        let manifest = signed.verify(&key).expect("signed prerelease fixture");
        let target = Target {
            minecraft: "26.4",
            loader: "fabric",
            loader_version: "fabric-loader-0.20.1",
            java: 25,
        };
        assert!(manifest.supports(&target));
        assert!(manifest.supports(&Target {
            loader_version: "0.22.0",
            ..target
        }));
        assert!(!manifest.supports(&Target {
            minecraft: "26.5",
            ..target
        }));
        assert!(!manifest.supports(&Target {
            loader_version: "0.20.0",
            ..target
        }));
        assert!(!manifest.supports(&Target { java: 21, ..target }));
        assert!(manifest.matches(b"agent archive fixture\n"));
        assert!(!manifest.matches(b"agent archive fixturE\n"));
        signed.manifest = signed.manifest.replace("26.4", "26.5");
        assert!(signed.verify(&key).is_none());
    }
}
