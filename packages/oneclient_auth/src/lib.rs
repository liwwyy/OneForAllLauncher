//! Construct [`AuthService`] in the composition layer and pass it down nothing
//! in here reaches for a global or a database
//! Accounts persist to `auth.json`

mod custom;
mod data;
mod diagnostics;
mod elyby;
mod error;
mod minecraft_token;
pub use minecraft_token::{MinecraftTokenInput, TokenPreview};
mod msa;
mod offline;
mod online_username;
mod service;
mod store;

pub use data::{
    AccountKind, BrowserLogin, DeviceCodeLogin, ElybyLoginSession, LoginPageCopy,
    MicrosoftLoginSession, MinecraftAccount,
};
pub use diagnostics::{AuthErrorGuidance, AuthErrorSample, diagnose_auth_error, preview_samples};
pub use elyby::{DEFAULT_ELYBY_CLIENT_ID, ELYBY_AUTHLIB_URL, ElybyAuthError};
pub use error::{AuthError, AuthResult, MinecraftAuthError, MinecraftAuthStep};
pub use msa::PendingBrowserLogin;
pub use offline::{
    offline_account, offline_username_input_allowed, offline_uuid, random_offline_characters,
    random_offline_username, validate_offline_username, validate_offline_username_with_override,
};
pub use online_username::lookup_online_username;
pub use service::ELYBY_LOGIN_PROGRESS;
pub use service::{AuthService, MICROSOFT_LOGIN_PROGRESS};
pub use store::CredentialsStore;

pub use custom::{
    CustomAccountData, CustomAuthError, CustomLoginResponse, CustomProfile, CustomServer,
    OneForAllDevice, begin_oneforall_device, custom_auth_paths_on_server_change,
    discover_custom_server, login_oneforall_with_token, poll_oneforall_device,
};

/// A failed TLS handshake needs attention rather than an outage retry.
pub fn is_temporary_connection_error(error: &reqwest::Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = cause {
        if current.is::<rustls::Error>()
            || current.downcast_ref::<std::io::Error>().is_some_and(|io| {
                matches!(
                    io.kind(),
                    std::io::ErrorKind::InvalidData | std::io::ErrorKind::PermissionDenied
                )
            })
        {
            return false;
        }
        cause = current.source();
    }
    error.is_timeout() || error.is_connect()
}
