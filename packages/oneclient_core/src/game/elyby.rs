//! Authlib-injector for Ely.by/custom accounts.
use crate::{LauncherResult, state::LauncherState};
use oneclient_common::paths;
use sha2::{Digest, Sha256};

const VERSION: &str = "1.2.8";
const SHA256: &str = "9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10";
const URL: &str = "https://authlib-injector.yushi.moe/artifact/56/authlib-injector-1.2.8.jar";

pub(super) async fn java_argument(state: &LauncherState, auth_url: &str) -> LauncherResult<String> {
    let jar = paths::libraries_dir()?
        .join("oneforall/elyby")
        .join(format!("authlib-injector-{VERSION}.jar"));
    let valid = tokio::fs::read(&jar).await.is_ok_and(|bytes| {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
            == SHA256
    });
    if !valid {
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
