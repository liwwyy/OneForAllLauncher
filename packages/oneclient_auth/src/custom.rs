//! Yggdrasil accounts, following FreesmLauncher's CustomAuth/RefreshStep protocol.
use crate::{AccountKind, MinecraftAccount};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use url::{Host, Url};
use uuid::Uuid;

/// Freesm fills empty paths on a server-address edit, without replacing user overrides.
pub fn custom_auth_paths_on_server_change(
    login: &str,
    refresh: &str,
) -> (Option<String>, Option<String>) {
    (
        login.is_empty().then(|| "/authserver/authenticate".into()),
        refresh.is_empty().then(|| "/authserver/refresh".into()),
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomServer {
    pub api_url: String,
    pub login_path: String,
    pub refresh_path: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct CustomAccountData {
    pub server: CustomServer,
    pub client_token: String,
}

impl std::fmt::Debug for CustomAccountData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomAccountData")
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CustomProfile {
    pub id: Uuid,
    pub name: String,
}

// No Debug/Serialize: tokens are never displayed, logged or used as query keys.
#[derive(Clone)]
pub struct CustomLoginResponse {
    pub server: CustomServer,
    pub profiles: Vec<CustomProfile>,
    access_token: String,
    client_token: String,
    selected: Option<Uuid>,
}

#[derive(Debug, thiserror::Error)]
pub enum CustomAuthError {
    #[error("Custom authentication URL is invalid: {0}")]
    InvalidUrl(String),
    #[error("Custom authentication request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error(
        "Custom authentication server rejected the request (HTTP {0}). Check your credentials or sign in again."
    )]
    Rejected(u16),
    #[error("OneForAll rejected the saved session token.")]
    InvalidSession,
    #[error("Custom authentication server returned an invalid response: {0}")]
    InvalidResponse(String),
}

impl CustomAuthError {
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Request(e) if crate::is_temporary_connection_error(e))
            || matches!(self, Self::Rejected(429 | 500..=599))
    }
}

fn validate_url(value: &str) -> Result<Url, CustomAuthError> {
    let url = Url::parse(value).map_err(|_| {
        CustomAuthError::InvalidUrl("Enter an http:// or https:// server URL".into())
    })?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
    {
        return Err(CustomAuthError::InvalidUrl(
            "Use HTTP(S) without embedded credentials, query or fragment".into(),
        ));
    }
    Ok(url)
}

impl CustomServer {
    /// Constructs a Drasl authority with fixed Yggdrasil routes.
    pub fn oneforall(api_url: &str) -> Result<Self, CustomAuthError> {
        let server = Self::new(api_url, "/authserver/authenticate", "/authserver/refresh")?;
        oneforall_portal_route(&server, "approve")?;
        Ok(server)
    }

    pub(crate) fn verify_oneforall(&self) -> Result<(), CustomAuthError> {
        if Self::oneforall(&self.api_url)? != *self {
            return Err(CustomAuthError::InvalidUrl(
                "OneForAll requires the configured Drasl authentication endpoints".into(),
            ));
        }
        Ok(())
    }

    pub fn new(
        api_url: &str,
        login_path: &str,
        refresh_path: &str,
    ) -> Result<Self, CustomAuthError> {
        let url = validate_url(api_url)?;
        let server = Self {
            api_url: url.as_str().trim_end_matches('/').into(),
            login_path: login_path.into(),
            refresh_path: refresh_path.into(),
        };
        server.endpoint(login_path)?;
        server.endpoint(refresh_path)?;
        Ok(server)
    }

    pub fn endpoint(&self, path: &str) -> Result<Url, CustomAuthError> {
        let base = validate_url(&self.api_url)?;
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.contains('?')
            || path.contains('#')
        {
            return Err(CustomAuthError::InvalidUrl(
                "Login and refresh paths must start with a single /".into(),
            ));
        }
        let endpoint = validate_url(&format!("{}{}", self.api_url.trim_end_matches('/'), path))?;
        if endpoint.origin() != base.origin() {
            return Err(CustomAuthError::InvalidUrl(
                "Authentication paths must use the selected server".into(),
            ));
        }
        Ok(endpoint)
    }
}

pub async fn discover_custom_server(
    client: &reqwest::Client,
    api_url: &str,
    login_path: &str,
    refresh_path: &str,
) -> Result<CustomServer, CustomAuthError> {
    let original = validate_url(api_url)?;
    let response = client.get(original).send().await?;
    if !response.status().is_success() {
        return Err(CustomAuthError::Rejected(response.status().as_u16()));
    }
    let resolved =
        if let Some(header) = response.headers().get("x-authlib-injector-api-location") {
            response
                .url()
                .join(header.to_str().map_err(|_| {
                    CustomAuthError::InvalidUrl("Invalid API location header".into())
                })?)
                .map_err(|_| CustomAuthError::InvalidUrl("Invalid API location header".into()))?
        } else {
            response.url().clone()
        };
    // The UI obtains trust for the server and its declared authentication endpoint before sign-in.
    CustomServer::new(resolved.as_str(), login_path, refresh_path)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    client_token: String,
    selected_profile: Option<CustomProfile>,
    #[serde(default)]
    available_profiles: Vec<CustomProfile>,
}

async fn post(
    url: Url,
    body: serde_json::Value,
    proxy: Option<&oneclient_net::AccountProxy>,
    oneforall_refresh: bool,
) -> Result<TokenResponse, CustomAuthError> {
    oneclient_net::install_crypto_provider();
    // Never follow a credential-bearing POST to an unreviewed redirect target.
    let client = if let Some(proxy) = proxy {
        proxy.client().map_err(|_| {
            CustomAuthError::InvalidResponse("Could not configure account proxy".into())
        })?
    } else {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            .build()?
    };
    let response = client.post(url).json(&body).send().await?;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        if oneforall_refresh && matches!(status, 401 | 403) {
            // Drasl explicitly identifies invalid sessions in its Yggdrasil reply.
            // A denial from a gateway should leave the saved session intact.
            let mut response = response;
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                if body.len() + chunk.len() > 4096 {
                    return Err(CustomAuthError::Rejected(status));
                }
                body.extend_from_slice(&chunk);
            }
            if is_invalid_oneforall_session(&body) {
                return Err(CustomAuthError::InvalidSession);
            }
        }
        return Err(CustomAuthError::Rejected(status));
    }
    let data: TokenResponse = response.json().await?;
    if data.access_token.is_empty() {
        return Err(CustomAuthError::InvalidResponse(
            "Missing access token".into(),
        ));
    }
    Ok(data)
}

fn is_invalid_oneforall_session(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body).is_ok_and(|error| {
        error["error"].as_str() == Some("ForbiddenOperationException")
            && error["errorMessage"].as_str() == Some("Invalid token")
    })
}

pub async fn login(
    server: CustomServer,
    username: &str,
    password: &str,
) -> Result<CustomLoginResponse, CustomAuthError> {
    let data = post(server.endpoint(&server.login_path)?, serde_json::json!({
        "username": username, "password": password, "agent": { "name": "Minecraft", "version": 1 }
    }), None, false).await?;
    response_to_login(server, data)
}

fn response_to_login(
    server: CustomServer,
    data: TokenResponse,
) -> Result<CustomLoginResponse, CustomAuthError> {
    if data.access_token.is_empty() || data.client_token.is_empty() {
        return Err(CustomAuthError::InvalidResponse(
            "Missing authentication tokens".into(),
        ));
    }
    let selected = data.selected_profile.as_ref().map(|p| p.id);
    let profiles = if let Some(profile) = data.selected_profile {
        vec![profile]
    } else {
        data.available_profiles
    };
    if profiles.is_empty() || profiles.iter().any(|p| p.name.is_empty() || p.id.is_nil()) {
        return Err(CustomAuthError::InvalidResponse(
            "No playable Minecraft profiles".into(),
        ));
    }
    Ok(CustomLoginResponse {
        server,
        profiles,
        access_token: data.access_token,
        client_token: data.client_token,
        selected,
    })
}

pub async fn select_profile(
    response: CustomLoginResponse,
    id: Uuid,
) -> Result<MinecraftAccount, CustomAuthError> {
    let profile = response
        .profiles
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| CustomAuthError::InvalidResponse("Unknown profile".into()))?
        .clone();
    let account = MinecraftAccount {
        profile_id: None,
        id: profile.id,
        username: profile.name,
        access_token: response.access_token,
        refresh_token: String::new(),
        expires: Utc::now() + Duration::hours(12),
        kind: AccountKind::Custom,
        signed_out: false,
        proxy: None,
        elyby_client_id: None,
        custom: Some(CustomAccountData {
            server: response.server,
            client_token: response.client_token,
        }),
    };
    if response.selected == Some(id) {
        return Ok(account);
    }
    // Bind an explicitly chosen profile with a Yggdrasil refresh.
    refresh(&account).await
}

pub async fn refresh(account: &MinecraftAccount) -> Result<MinecraftAccount, CustomAuthError> {
    let custom = account.custom.as_ref().ok_or_else(|| {
        CustomAuthError::InvalidResponse("Missing server details; sign in again".into())
    })?;
    if account.is_oneforall() {
        custom.server.verify_oneforall()?;
    }
    let data = post(
        custom.server.endpoint(&custom.server.refresh_path)?,
        serde_json::json!({
            "accessToken": account.access_token, "clientToken": custom.client_token,
            "selectedProfile": { "id": account.game_id().simple().to_string(), "name": account.username }
        }),
        account.proxy.as_ref(),
        account.is_oneforall(),
    )
    .await?;
    let profile = data
        .selected_profile
        .ok_or_else(|| CustomAuthError::InvalidResponse("No selected profile".into()))?;
    if profile.id != account.game_id() || profile.name.is_empty() {
        return Err(CustomAuthError::InvalidResponse(
            "Server changed the selected profile".into(),
        ));
    }
    let mut updated = account.clone();
    updated.access_token = data.access_token;
    updated.username = profile.name;
    updated.expires = Utc::now() + Duration::hours(12);
    if !data.client_token.is_empty() {
        updated.custom.as_mut().unwrap().client_token = data.client_token;
    }
    Ok(updated)
}

/// Public approval code and private polling credential for the OneForAll portal.
pub struct OneForAllDevice {
    pub user_code: String,
    server: CustomServer,
    device_code: String,
    expires_in: u64,
    interval: u64,
}

impl OneForAllDevice {
    pub fn verification_url(&self, server: &CustomServer) -> Result<Url, CustomAuthError> {
        self.verify_server(server)?;
        let mut url = oneforall_portal_route(server, "approve")?;
        url.query_pairs_mut().append_pair("code", &self.user_code);
        Ok(url)
    }

    fn verify_server(&self, server: &CustomServer) -> Result<(), CustomAuthError> {
        if self.server != *server {
            return Err(CustomAuthError::InvalidUrl(
                "The OneForAll sign-in request belongs to another Drasl authority".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct OneForAllDeviceResponse {
    user_code: String,
    device_code: String,
    expires_in: u64,
    interval: u64,
}

fn oneforall_portal_route(server: &CustomServer, action: &str) -> Result<Url, CustomAuthError> {
    let mut url = validate_url(&server.api_url)?;
    let root = url
        .path()
        .strip_suffix("/authlib-injector")
        .ok_or_else(|| {
            CustomAuthError::InvalidUrl("Use the Drasl URL ending in /authlib-injector".into())
        })?;
    url.set_path(&format!("{root}/web/launcher/{action}"));
    let loopback = match url.host() {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain("localhost")) => true,
        _ => false,
    };
    if url.scheme() != "https" && !loopback {
        return Err(CustomAuthError::InvalidUrl(
            "OneForAll sign-in requires HTTPS or local loopback".into(),
        ));
    }
    Ok(url)
}

fn oneforall_http() -> Result<reqwest::Client, CustomAuthError> {
    oneclient_net::install_crypto_provider();
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .build()?)
}

pub async fn login_oneforall_with_token(
    server: &CustomServer,
    user: &str,
    token: &str,
) -> Result<CustomLoginResponse, CustomAuthError> {
    server.verify_oneforall()?;
    let (user, token) = (user.trim(), token.trim());
    if user.is_empty() || token.is_empty() {
        return Err(CustomAuthError::Rejected(401));
    }
    login(server.clone(), user, token).await
}

pub async fn begin_oneforall_device(
    server: &CustomServer,
) -> Result<OneForAllDevice, CustomAuthError> {
    server.verify_oneforall()?;
    let response = oneforall_http()?
        .post(oneforall_portal_route(server, "device")?)
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(CustomAuthError::Rejected(response.status().as_u16()));
    }
    let device: OneForAllDeviceResponse = response.json().await?;
    if device.user_code.len() != 8
        || device.device_code.len() != 64
        || !device
            .user_code
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || !device
            .device_code
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || !(1..=600).contains(&device.expires_in)
        || !(1..=30).contains(&device.interval)
    {
        return Err(CustomAuthError::InvalidResponse(
            "Invalid OneForAll approval request".into(),
        ));
    }
    Ok(OneForAllDevice {
        server: server.clone(),
        user_code: device.user_code,
        device_code: device.device_code,
        expires_in: device.expires_in,
        interval: device.interval,
    })
}

pub async fn poll_oneforall_device(
    server: CustomServer,
    device: OneForAllDevice,
) -> Result<CustomLoginResponse, CustomAuthError> {
    use std::time::Duration;

    device.verify_server(&server)?;
    let client = oneforall_http()?;
    let url = oneforall_portal_route(&server, "token")?;
    let mut interval = device.interval;
    let poll = async {
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            let response = client
                .post(url.clone())
                .json(&serde_json::json!({ "device_code": &device.device_code }))
                .send()
                .await?;
            match response.status().as_u16() {
                200 => return response_to_login(server, response.json().await?),
                202 => {}
                429 => interval = (interval + 5).min(60),
                code => return Err(CustomAuthError::Rejected(code)),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(device.expires_in), poll)
        .await
        .map_err(|_| {
            CustomAuthError::InvalidResponse("OneForAll sign-in expired. Start again.".into())
        })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_drasl_token_rejection_from_an_unspecific_denial() {
        assert!(is_invalid_oneforall_session(
            br#"{"error":"ForbiddenOperationException","errorMessage":"Invalid token"}"#
        ));
        assert!(!is_invalid_oneforall_session(
            br#"{"error":"ForbiddenOperationException","errorMessage":"Access denied"}"#
        ));
        assert!(!is_invalid_oneforall_session(b"<html>Forbidden</html>"));
    }

    use serde_json::json;
    const ID: &str = "6d7d9f2e8a9c4f809a12b99d8cc92c35";

    #[test]
    fn server_edits_fill_only_empty_authentication_paths() {
        assert_eq!(
            custom_auth_paths_on_server_change("", ""),
            (
                Some("/authserver/authenticate".into()),
                Some("/authserver/refresh".into())
            )
        );
        assert_eq!(
            custom_auth_paths_on_server_change("/custom/login", ""),
            (None, Some("/authserver/refresh".into()))
        );
        assert_eq!(
            custom_auth_paths_on_server_change("", "/custom/refresh"),
            (Some("/authserver/authenticate".into()), None)
        );
        assert_eq!(
            custom_auth_paths_on_server_change("/custom/login", "/custom/refresh"),
            (None, None)
        );
    }

    #[test]
    fn endpoint_paths_preserve_api_prefix_and_reject_unreviewed_destinations() {
        let server = CustomServer::new(
            "https://example.com/api/",
            "/authserver/authenticate",
            "/authserver/refresh",
        )
        .unwrap();
        assert_eq!(
            server.endpoint(&server.login_path).unwrap().as_str(),
            "https://example.com/api/authserver/authenticate"
        );
        for path in [
            "https://other.com/authenticate",
            "//other.com",
            "authserver/authenticate",
            "/authenticate?token=secret",
            "/authenticate#fragment",
        ] {
            assert!(server.endpoint(path).is_err());
        }
        for base in [
            "file:///tmp/auth",
            "ftp://host",
            "https://user:password@example.com",
            "https://example.com?token=secret",
        ] {
            assert!(CustomServer::new(base, "/auth", "/refresh").is_err());
        }
    }

    #[test]
    fn oneforall_approval_url_keeps_the_private_code_on_the_issuing_authority() {
        let server =
            CustomServer::oneforall("https://example.org:8443/realm/authlib-injector/").unwrap();
        let device = OneForAllDevice {
            server: server.clone(),
            user_code: "18D52A09".into(),
            device_code: "f".repeat(64),
            expires_in: 300,
            interval: 5,
        };
        assert_eq!(
            device.verification_url(&server).unwrap().as_str(),
            "https://example.org:8443/realm/web/launcher/approve?code=18D52A09",
        );
        let different_authority =
            CustomServer::oneforall("https://example.org/authlib-injector").unwrap();
        assert!(device.verification_url(&different_authority).is_err());
        assert!(CustomServer::oneforall("https://authlib-injector").is_err());
        assert!(CustomServer::oneforall("http://example.org/authlib-injector").is_err());
    }

    #[tokio::test]
    async fn oneforall_credentials_do_not_follow_authenticate_or_profile_refresh_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let issuing_host = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let other_host = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redirect = format!("http://{}/credentials", other_host.local_addr().unwrap());
        let server = CustomServer::oneforall(&format!(
            "http://{}/authlib-injector",
            issuing_host.local_addr().unwrap()
        ))
        .unwrap();
        let issuer = tokio::spawn(async move {
            for path in ["authenticate", "refresh"] {
                let (mut stream, _) = issuing_host.accept().await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                }
                assert!(
                    head.starts_with(
                        format!("POST /authlib-injector/authserver/{path} ").as_bytes()
                    )
                );
                let length = std::str::from_utf8(&head)
                    .unwrap()
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|value| value.parse::<usize>().ok())
                    })
                    .unwrap();
                stream.read_exact(&mut vec![0; length]).await.unwrap();
                stream.write_all(format!(
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: {redirect}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ).as_bytes()).await.unwrap();
            }
        });
        assert!(matches!(
            login_oneforall_with_token(&server, "Fixture", "token-fixture").await,
            Err(CustomAuthError::Rejected(307))
        ));

        let response = response_to_login(
            server,
            serde_json::from_value(json!({
                "accessToken": "selection-fixture",
                "clientToken": "client-fixture",
                "availableProfiles": [{"id": ID, "name": "Fixture"}],
            }))
            .unwrap(),
        )
        .unwrap();
        let (events, _rx) = oneclient_events::EventBus::channel();
        let auth = crate::AuthService::with_store(
            crate::CredentialsStore::default(),
            oneclient_net::RequestClient::new(oneclient_net::NetConfig::default()).unwrap(),
            events,
        );
        assert!(matches!(
            auth.finish_oneforall_login(
                response,
                Uuid::parse_str(ID).unwrap(),
                tokio_util::sync::CancellationToken::new(),
            )
            .await,
            Err(crate::AuthError::Custom(CustomAuthError::Rejected(307)))
        ));
        assert!(auth.list_accounts().await.is_empty());
        issuer.await.unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), other_host.accept())
                .await
                .is_err()
        );
    }

    #[test]
    fn login_profiles_and_tokens_are_validated_and_uuid_formats_supported() {
        let server = CustomServer::new("https://example.com", "/authenticate", "/refresh").unwrap();
        let data = json!({"accessToken":"private-access", "clientToken":"private-client", "availableProfiles":[{"id":ID,"name":"First"}, {"id":Uuid::new_v4(),"name":"Second"}]});
        let response = response_to_login(
            server.clone(),
            serde_json::from_value(data.clone()).unwrap(),
        )
        .unwrap();
        assert_eq!(response.profiles.len(), 2);
        assert_eq!(response.profiles[0].id, Uuid::parse_str(ID).unwrap());
        assert!(response.selected.is_none());
        for invalid in [
            json!({"accessToken":"", "clientToken":"client"}),
            json!({"accessToken":"access", "clientToken":""}),
            json!({"accessToken":"access", "clientToken":"client", "selectedProfile":{"id":ID,"name":""}}),
        ] {
            assert!(
                response_to_login(server.clone(), serde_json::from_value(invalid).unwrap())
                    .is_err()
            );
        }
    }

    #[tokio::test]
    async fn selected_profile_persists_provider_and_never_password() {
        let server = CustomServer::new("https://example.com", "/authenticate", "/refresh").unwrap();
        let data = json!({"accessToken":"access", "clientToken":"client", "selectedProfile":{"id":ID,"name":"CustomPlayer"}});
        let response = response_to_login(server, serde_json::from_value(data).unwrap()).unwrap();
        let account = select_profile(response.clone(), Uuid::parse_str(ID).unwrap())
            .await
            .unwrap();
        assert!(account.is_custom());
        assert_eq!(account.authlib_url(), Some("https://example.com"));
        assert!(account.skin_profile_key().starts_with("custom:"));
        assert!(select_profile(response, Uuid::new_v4()).await.is_err());
        let serialized = serde_json::to_string(&account).unwrap();
        assert!(!serialized.contains("password"));
        let mut secret_account = account.clone();
        secret_account.access_token = "private-access-token".into();
        secret_account.refresh_token = "private-refresh-token".into();
        secret_account.custom.as_mut().unwrap().client_token = "private-client-token".into();
        assert!(!format!("{secret_account:?}").contains("private-"));
        assert!(!format!("{:?}", secret_account.custom).contains("private-"));
        let restored: MinecraftAccount = serde_json::from_str(&serialized).unwrap();
        assert!(restored.is_custom());
        assert_eq!(restored.custom.unwrap().client_token, "client");
    }

    #[test]
    fn transient_custom_errors_do_not_include_bad_credentials() {
        assert!(CustomAuthError::Rejected(503).is_transient());
        assert!(CustomAuthError::Rejected(429).is_transient());
        assert!(!CustomAuthError::Rejected(403).is_transient());
    }

    #[tokio::test]
    async fn cancelled_custom_login_never_commits_an_account() {
        let server = CustomServer::new("https://example.com", "/authenticate", "/refresh").unwrap();
        let data = json!({"accessToken":"access", "clientToken":"client", "selectedProfile":{"id":ID,"name":"Player"}});
        let response = response_to_login(server, serde_json::from_value(data).unwrap()).unwrap();
        let (events, _rx) = oneclient_events::EventBus::channel();
        let service = crate::AuthService::with_store(
            crate::CredentialsStore::default(),
            oneclient_net::RequestClient::new(oneclient_net::NetConfig::default()).unwrap(),
            events,
        );
        let cancel = tokio_util::sync::CancellationToken::new();
        cancel.cancel();
        assert!(matches!(
            service
                .finish_custom_login(response, Uuid::parse_str(ID).unwrap(), cancel)
                .await,
            Err(crate::AuthError::LoginCancelled)
        ));
        assert!(service.list_accounts().await.is_empty());
    }

    #[tokio::test]
    async fn discovery_login_profile_selection_and_refresh_use_configured_server() {
        oneclient_net::install_crypto_provider();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = tokio::spawn(async move {
            for step in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let (head, body) = loop {
                    let mut buffer = [0; 4096];
                    let read = stream.read(&mut buffer).await.unwrap();
                    assert!(read > 0);
                    bytes.extend_from_slice(&buffer[..read]);
                    if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&bytes[..end]).to_string();
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_lowercase()
                                    .strip_prefix("content-length: ")
                                    .and_then(|v| v.parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= end + 4 + length {
                            break (head, bytes[end + 4..end + 4 + length].to_vec());
                        }
                    }
                };
                let (headers, response) = if step == 0 {
                    assert!(head.starts_with("GET /entry HTTP/1.1"));
                    assert!(body.is_empty());
                    ("X-Authlib-Injector-API-Location: /api\r\n", json!({}))
                } else {
                    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    if step == 1 {
                        assert!(head.starts_with("POST /api/custom/login HTTP/1.1"));
                        assert_eq!(body["username"], "login-user");
                        assert_eq!(body["password"], "password-only-for-login");
                        assert_eq!(body["agent"]["name"], "Minecraft");
                        (
                            "",
                            json!({"accessToken":"initial-token","clientToken":"client","availableProfiles":[{"id":ID,"name":"Player"},{"id":Uuid::new_v4(),"name":"Other"}]}),
                        )
                    } else {
                        assert!(head.starts_with("POST /api/custom/refresh HTTP/1.1"));
                        assert!(body.get("password").is_none());
                        assert_eq!(body["clientToken"], "client");
                        assert_eq!(body["selectedProfile"]["id"], ID);
                        assert_eq!(
                            body["accessToken"],
                            if step == 2 {
                                "initial-token"
                            } else {
                                "selected-token"
                            }
                        );
                        (
                            "",
                            json!({"accessToken":if step == 2 { "selected-token" } else { "rotated-token" },"clientToken":"client","selectedProfile":{"id":ID,"name":"Player"}}),
                        )
                    }
                };
                let payload = response.to_string();
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).as_bytes()).await.unwrap();
            }
        });
        let client = reqwest::Client::new();
        let server = discover_custom_server(
            &client,
            &format!("{base}/entry"),
            "/custom/login",
            "/custom/refresh",
        )
        .await
        .unwrap();
        assert_eq!(server.api_url, format!("{base}/api"));
        let response = login(server, "login-user", "password-only-for-login")
            .await
            .unwrap();
        assert_eq!(response.profiles.len(), 2);
        let account = select_profile(response, Uuid::parse_str(ID).unwrap())
            .await
            .unwrap();
        assert_eq!(account.access_token, "selected-token");
        let updated = refresh(&account).await.unwrap();
        assert_eq!(updated.access_token, "rotated-token");
        fixture.await.unwrap();
    }
}
