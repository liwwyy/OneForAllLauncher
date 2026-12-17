//! Authlib-injector for Ely.by/custom accounts.
use crate::{LauncherResult, state::LauncherState};
use base64::{Engine, engine::general_purpose::STANDARD};
use oneclient_common::paths;
use sha2::{Digest, Sha256};
use std::time::Duration;

const METADATA_LIMIT: usize = 16 * 1024;

pub(super) enum Metadata {
    Online { authority: String, document: String },
    Unreachable(Option<String>),
}

// authlib-injector expects a DER SubjectPublicKeyInfo containing an RSA key.
fn rsa_public_key(der: &[u8]) -> Option<()> {
    fn take<'a>(input: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
        let (&found, rest) = input.split_first()?;
        if found != tag {
            return None;
        }
        let (&length, mut rest) = rest.split_first()?;
        let length = match length {
            0..=127 => usize::from(length),
            129..=130 => {
                let count = usize::from(length - 128);
                let (encoded, tail) = rest.split_at_checked(count)?;
                rest = tail;
                encoded
                    .iter()
                    .fold(0, |len, byte| (len << 8) | usize::from(*byte))
            }
            _ => return None,
        };
        let (value, remainder) = rest.split_at_checked(length)?;
        *input = remainder;
        Some(value)
    }
    let mut input = der;
    let mut spki = take(&mut input, 0x30)?;
    let mut algorithm = take(&mut spki, 0x30)?;
    if take(&mut algorithm, 0x06)? != [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01]
        || !matches!(algorithm, [] | [0x05, 0x00])
    {
        return None;
    }
    let mut key = take(&mut spki, 0x03)?.strip_prefix(&[0])?;
    let mut values = take(&mut key, 0x30)?;
    let modulus = take(&mut values, 0x02)?;
    let exponent = take(&mut values, 0x02)?;
    (input.is_empty()
        && spki.is_empty()
        && key.is_empty()
        && values.is_empty()
        && modulus.len() >= 128
        && modulus[0] & 0x80 == 0
        && !exponent.is_empty()
        && exponent[0] & 0x80 == 0
        && exponent.iter().any(|byte| *byte != 0))
    .then_some(())
}

fn public_metadata(body: &[u8]) -> Option<String> {
    if body.len() > METADATA_LIMIT {
        return None;
    }
    let metadata: serde_json::Value = serde_json::from_slice(body).ok()?;
    let metadata = metadata.as_object()?;
    let mut public = serde_json::Map::new();
    if let Some(value) = metadata.get("signaturePublickey") {
        let key = value.as_str()?;
        let pem = key
            .trim()
            .strip_prefix("-----BEGIN PUBLIC KEY-----")?
            .strip_suffix("-----END PUBLIC KEY-----")?;
        let der = STANDARD
            .decode(pem.split_whitespace().collect::<String>())
            .ok()?;
        rsa_public_key(&der)?;
        public.insert("signaturePublickey".into(), value.clone());
    }
    if let Some(value) = metadata.get("skinDomains") {
        if value.as_array()?.iter().any(|v| v.as_str().is_none()) {
            return None;
        }
        public.insert("skinDomains".into(), value.clone());
    }
    if let Some(flags) = metadata.get("meta").and_then(|v| v.as_object()) {
        let features = flags
            .iter()
            .filter(|(key, val)| key.starts_with("feature.") && val.is_boolean())
            .map(|(key, val)| (key.clone(), val.clone()))
            .collect();
        public.insert("meta".into(), serde_json::Value::Object(features));
    }
    Some(serde_json::Value::Object(public).to_string())
}

pub(super) async fn metadata(authority: &str, local_play: bool) -> LauncherResult<Metadata> {
    let origin = reqwest::Url::parse(authority)
        .map_err(|_| crate::game::GameError::OneForAllLaunch("Invalid account server URL."))?;
    let cache_key = polyio::to_hex(&Sha256::digest(origin.as_str()));
    let path = paths::config_dir()?.join("auth-metadata").join(cache_key);
    let cached = || async {
        if origin.scheme() != "https" {
            return None;
        }
        let size = tokio::fs::metadata(&path).await.ok()?.len();
        if size > METADATA_LIMIT as u64 {
            return None;
        }
        let bytes = tokio::fs::read(&path).await.ok()?;
        public_metadata(&bytes).map(|public| STANDARD.encode(public))
    };
    if local_play {
        return Ok(Metadata::Unreachable(cached().await));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| {
            crate::game::GameError::OneForAllLaunch("Could not initialize account metadata lookup.")
        })?;
    let invalid = || {
        crate::game::GameError::OneForAllLaunch(
            "Could not verify the account server or its authentication metadata.",
        )
    };
    let fetch = async {
        let mut current = origin.clone();
        for _ in 0..3 {
            let response = match client.get(current.clone()).send().await {
                Ok(response) => response,
                Err(error) if oneclient_auth::is_temporary_connection_error(&error) => {
                    return Ok(None);
                }
                Err(_) => return Err(invalid()),
            };
            if response.status().is_server_error() || response.status().as_u16() == 429 {
                return Ok(None);
            }
            if let Some(location) = response.headers().get("x-authlib-injector-api-location") {
                let target = current
                    .join(location.to_str().map_err(|_| invalid())?)
                    .map_err(|_| invalid())?;
                if target.origin() != origin.origin()
                    || !target.username().is_empty()
                    || target.password().is_some()
                    || target.query().is_some()
                    || target.fragment().is_some()
                {
                    return Err(invalid());
                }
                if target != current {
                    current = target;
                    continue;
                }
            }
            if !response.status().is_success() {
                return Err(invalid());
            }
            return Ok(Some((current, response)));
        }
        Err(invalid())
    };
    let (effective, mut response) = match tokio::time::timeout(Duration::from_secs(4), fetch).await
    {
        Ok(Ok(Some(response))) => response,
        Ok(Err(error)) => return Err(error.into()),
        Ok(Ok(None)) | Err(_) => return Ok(Metadata::Unreachable(cached().await)),
    };
    let mut body = Vec::new();
    while let Some(chunk) = match response.chunk().await {
        Ok(chunk) => chunk,
        Err(_) => return Ok(Metadata::Unreachable(cached().await)),
    } {
        if body.len() + chunk.len() > METADATA_LIMIT {
            return Err(invalid().into());
        }
        body.extend_from_slice(&chunk);
    }
    let public = public_metadata(&body).ok_or_else(invalid)?;
    if origin.scheme() == "https" {
        let _ = polyio::write_atomic(&path, public.as_bytes()).await;
    }
    Ok(Metadata::Online {
        authority: effective.to_string(),
        document: STANDARD.encode(public),
    })
}

const VERSION: &str = "1.2.8";
const SHA256: &str = "9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10";
const URL: &str = "https://authlib-injector.yushi.moe/artifact/56/authlib-injector-1.2.8.jar";

fn injector_jar() -> LauncherResult<std::path::PathBuf> {
    Ok(paths::libraries_dir()?
        .join("oneforall/elyby")
        .join(format!("authlib-injector-{VERSION}.jar")))
}

async fn verified_injector(jar: &std::path::Path) -> bool {
    tokio::fs::read(jar)
        .await
        .is_ok_and(|bytes| polyio::to_hex(&Sha256::digest(bytes)) == SHA256)
}

pub(super) async fn cached_java_argument(auth_url: &str) -> Option<String> {
    let jar = injector_jar().ok()?;
    verified_injector(&jar)
        .await
        .then(|| format!("-javaagent:{}={}", jar.display(), auth_url))
}

pub(super) async fn java_argument(state: &LauncherState, auth_url: &str) -> LauncherResult<String> {
    let jar = injector_jar()?;
    if !verified_injector(&jar).await {
        state
            .services
            .events
            .notify("Preparing account authentication")
            .body("Downloading authlib-injector for Minecraft authentication and skins.")
            .send();
        let checksum = polyio::Checksum::sha256(SHA256);
        oneclient_net::download_verified(
            &state.services.requester,
            &state.services.events,
            URL,
            &jar,
            Some(&checksum),
            0,
            None,
        )
        .await?;
    }
    Ok(format!("-javaagent:{}={}", jar.display(), auth_url))
}

pub(super) async fn skin_argument(
    account: &oneclient_auth::MinecraftAccount,
    force: bool,
) -> LauncherResult<Option<String>> {
    if !(account.is_elyby() || force && (account.is_offline() || account.is_custom())) {
        return Ok(None);
    }

    let directory = paths::libraries_dir()?.join("oneforall/elyby");
    let jar = directory.join("elyby-skin-2.jar");
    let bridge = directory.join("elyby-skin-bridge-2.jar");
    for (path, bytes) in [
        (
            &jar,
            include_bytes!(concat!(env!("OUT_DIR"), "/elyby-skin.jar")).as_slice(),
        ),
        (
            &bridge,
            include_bytes!(concat!(env!("OUT_DIR"), "/elyby-skin-bridge-2.jar")).as_slice(),
        ),
    ] {
        if !tokio::fs::read(path)
            .await
            .is_ok_and(|found| found == bytes)
        {
            polyio::write_atomic(path, bytes).await?;
        }
    }
    Ok(Some(format!(
        "-javaagent:{}={},{},{}",
        jar.display(),
        account.game_id(),
        oneclient_auth::offline_uuid(&account.username),
        account.username,
    )))
}

#[cfg(test)]
mod metadata_tests {
    use super::public_metadata;

    #[test]
    fn metadata_rejects_a_truncated_texture_key() {
        assert!(public_metadata(br#"{"signaturePublickey":"-----BEGIN PUBLIC KEY-----\nMAA=\n-----END PUBLIC KEY-----"}"#).is_none());
    }

    #[test]
    fn metadata_cache_copies_only_public_authlib_fields() {
        let text = public_metadata(br#"{"skinDomains":[".example.test"],"accessToken":"fixture","meta":{"feature.no_mojang_namespace":true,"extra":"fixture"}}"#).unwrap();
        let data: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(data["skinDomains"][0], ".example.test");
        assert_eq!(data["meta"]["feature.no_mojang_namespace"], true);
        assert!(data.get("accessToken").is_none());
        assert!(data["meta"].get("extra").is_none());
        assert!(public_metadata(br#"{"signaturePublickey":"invalid"}"#).is_none());
        assert!(public_metadata(br#"{"skinDomains":[123]}"#).is_none());
        assert!(public_metadata(b"[]").is_none());
    }
}
