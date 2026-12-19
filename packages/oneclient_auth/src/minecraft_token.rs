use chrono::{DateTime, Utc};
use oneclient_net::AccountProxy;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    MinecraftAccount,
    error::{AuthError, AuthResult},
};

#[derive(Clone, Deserialize)]
pub struct TokenProfile {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    skins: Vec<ProfileSkin>,
}

#[derive(Clone, Deserialize)]
struct ProfileSkin {
    url: String,
    state: String,
    #[serde(default)]
    variant: String,
}

pub struct TokenPreview {
    pub id: Uuid,
    pub name: String,
    pub skin: Option<Vec<u8>>,
    pub slim: bool,
}

#[derive(Clone, Default, Deserialize, serde::Serialize)]
pub struct MinecraftTokenInput {
    #[serde(default, alias = "accessToken")]
    pub access_token: String,
    #[serde(default, alias = "refreshToken")]
    pub refresh_token: String,
    #[serde(default, alias = "clientId")]
    pub client_id: Option<String>,
    #[serde(default, alias = "id")]
    pub uuid: Option<Uuid>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

impl MinecraftTokenInput {
    pub fn parse(input: &str) -> AuthResult<Self> {
        let input = input.trim().trim_start_matches('\u{feff}').trim();
        if input.len() > 64 * 1024 {
            return Err(AuthError::InvalidMinecraftToken);
        }
        let mut parsed: Self = if input.starts_with('{') {
            serde_json::from_str(input).map_err(|_| AuthError::InvalidMinecraftToken)?
        } else {
            let (token, expected) = parse(input)?;
            Self {
                access_token: token.to_owned(),
                uuid: expected,
                ..Self::default()
            }
        };
        if !parsed.refresh_token.is_empty() && parsed.client_id.is_none() {
            parsed.client_id = Some(oneclient_common::constants::MICROSOFT_CLIENT_ID.into());
        }
        parsed.validate()?;
        Ok(parsed)
    }

    pub fn validate(&self) -> AuthResult<()> {
        if self.access_token.is_empty() && self.refresh_token.is_empty() {
            return Err(AuthError::InvalidMinecraftToken);
        }
        if !self.access_token.is_empty() && !valid_token(&self.access_token) {
            return Err(AuthError::InvalidMinecraftToken);
        }
        if !self.refresh_token.is_empty() {
            if self.refresh_token.len() > 16_384
                || self.refresh_token.chars().any(char::is_whitespace)
            {
                return Err(AuthError::InvalidMinecraftToken);
            }
            if self.client_id.as_deref() != Some(oneclient_common::constants::MICROSOFT_CLIENT_ID) {
                return Err(AuthError::MinecraftTokenClient);
            }
        }
        Ok(())
    }
}

fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 16_384
        && token.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'+' | b'/' | b'=')
        })
}

fn parse(input: &str) -> AuthResult<(&str, Option<Uuid>)> {
    let input = input.trim();
    let (token, expected) = if let Some(session) = input.strip_prefix("token:") {
        let (token, uuid) = session
            .split_once(':')
            .ok_or(AuthError::InvalidMinecraftToken)?;
        (
            token,
            Some(Uuid::parse_str(uuid).map_err(|_| AuthError::InvalidMinecraftToken)?),
        )
    } else {
        (input, None)
    };
    if !valid_token(token) {
        return Err(AuthError::InvalidMinecraftToken);
    }
    Ok((token, expected))
}

pub(crate) fn client(proxy: Option<&AccountProxy>) -> AuthResult<Client> {
    if let Some(proxy) = proxy {
        return proxy.client().map_err(AuthError::AccountProxy);
    }
    oneclient_net::install_crypto_provider();
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|_| AuthError::MinecraftTokenUnavailable)
}

pub(crate) async fn profile(client: &Client, token: &str) -> AuthResult<TokenProfile> {
    let response = client
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| AuthError::MinecraftTokenUnavailable)?;
    match response.status() {
        StatusCode::OK => {
            let profile: TokenProfile = response
                .json()
                .await
                .map_err(|_| AuthError::MinecraftTokenUnavailable)?;
            if profile.id.is_nil() || profile.name.is_empty() {
                return Err(AuthError::MinecraftTokenUnavailable);
            }
            Ok(profile)
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AuthError::MinecraftTokenRejected),
        StatusCode::NOT_FOUND => Err(AuthError::MinecraftTokenNoProfile),
        _ => Err(AuthError::MinecraftTokenUnavailable),
    }
}

pub(crate) async fn preview(
    client: &Client,
    input: &MinecraftTokenInput,
) -> AuthResult<TokenPreview> {
    input.validate()?;
    let profile = profile(client, &input.access_token).await?;
    if input.uuid.is_some_and(|id| id != profile.id) {
        return Err(AuthError::MinecraftTokenProfileMismatch);
    }
    let mut skin = None;
    let slim = profile
        .skins
        .iter()
        .find(|skin| skin.state == "ACTIVE")
        .is_some_and(|skin| skin.variant.eq_ignore_ascii_case("SLIM"));
    if let Some(active) = profile.skins.iter().find(|skin| skin.state == "ACTIVE")
        && let Ok(mut url) = reqwest::Url::parse(&active.url)
        && url.host_str() == Some("textures.minecraft.net")
        && url.port().is_none()
        && url.path().starts_with("/texture/")
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.set_scheme("https").is_ok()
    {
        // The CDN never receives the Minecraft credential.
        if let Ok(mut response) = client.get(url).send().await
            && response.status().is_success()
        {
            let mut bytes = Vec::new();
            while let Ok(Some(chunk)) = response.chunk().await {
                if bytes.len() + chunk.len() > 256 * 1024 {
                    bytes.clear();
                    break;
                }
                bytes.extend_from_slice(&chunk);
            }
            if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                skin = Some(bytes);
            }
        }
    }
    Ok(TokenPreview {
        id: profile.id,
        name: profile.name,
        skin,
        slim,
    })
}

pub(crate) async fn verify(
    input: &MinecraftTokenInput,
    proxy: Option<&AccountProxy>,
) -> AuthResult<MinecraftAccount> {
    input.validate()?;
    let client = client(proxy)?;
    let original = if input.access_token.is_empty() {
        None
    } else {
        match profile(&client, &input.access_token).await {
            Ok(profile) => Some(profile),
            Err(AuthError::MinecraftTokenRejected | AuthError::MinecraftTokenNoProfile)
                if !input.refresh_token.is_empty() =>
            {
                None
            }
            Err(error) => return Err(error),
        }
    };
    if let Some(profile) = &original
        && input.uuid.is_some_and(|id| id != profile.id)
    {
        return Err(AuthError::MinecraftTokenProfileMismatch);
    }
    let mut account = if input.refresh_token.is_empty() {
        let profile = original.ok_or(AuthError::InvalidMinecraftToken)?;
        MinecraftAccount {
            id: Uuid::new_v4(),
            profile_id: Some(profile.id),
            username: profile.name,
            access_token: input.access_token.clone(),
            refresh_token: String::new(),
            expires: input.expires_at.unwrap_or(DateTime::<Utc>::MAX_UTC),
            kind: crate::AccountKind::MinecraftToken,
            elyby_client_id: None,
            custom: None,
            signed_out: false,
            proxy: proxy.cloned(),
        }
    } else {
        let mut refreshed = crate::msa::refresh_imported_account(&client, &input.refresh_token)
            .await
            .map_err(|_| AuthError::MinecraftTokenRejected)?;
        if refreshed.game_id().is_nil()
            || input
                .uuid
                .or(original.map(|p| p.id))
                .is_some_and(|id| id != refreshed.game_id())
        {
            return Err(AuthError::MinecraftTokenProfileMismatch);
        }
        refreshed.profile_id = Some(refreshed.game_id());
        refreshed.id = Uuid::new_v4();
        refreshed
    };
    account.kind = crate::AccountKind::MinecraftToken;
    account.proxy = proxy.cloned();
    Ok(account)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_bare_tokens_and_legacy_wrappers() {
        assert_eq!(parse("  fake.token  ").unwrap(), ("fake.token", None));
        let id = Uuid::new_v4();
        assert_eq!(
            parse(&format!("token:fake.token:{}", id.simple())).unwrap(),
            ("fake.token", Some(id))
        );
    }
    #[test]
    fn rejects_malformed_input_without_echoing_it() {
        for input in [
            "",
            "Bearer fake.token",
            "fake\r\nheader",
            "token:fake:xyz",
            "token::bad",
        ] {
            assert!(matches!(
                parse(input),
                Err(AuthError::InvalidMinecraftToken)
            ));
        }
    }
}
