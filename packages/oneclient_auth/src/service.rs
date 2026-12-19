use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime};

use oneclient_events::EventBus;
use oneclient_net::RequestClient;
use reqwest::StatusCode;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::data::{ElybyLoginSession, LoginPageCopy, MicrosoftLoginSession, MinecraftAccount};
use crate::elyby;
use crate::error::{AuthError, AuthResult, MinecraftAuthError, MinecraftAuthStep};
use crate::msa::{self, PendingBrowserLogin};
use crate::store::{self, CredentialsStore};

/// Stable id for the Microsoft login's progress so a front-end can recognise
/// it among everything else on the bus
pub const MICROSOFT_LOGIN_PROGRESS: Uuid =
    Uuid::from_u128(0x4D53_4141_5554_4800_0000_0000_0000_0001);

/// `finish_microsoft_login` takes the listener and runs with it while the
/// token stays here so a cancel from the UI has something to flip
pub const ELYBY_LOGIN_PROGRESS: Uuid = Uuid::from_u128(0x454C_5942_5941_5554_0000_0000_0000_0001);

struct PendingLogin {
    /// `None` once a flow owns the listener or once a cancel freed the port
    /// before any flow got that far
    browser: Option<PendingBrowserLogin>,
    cancel: CancellationToken,
    account: Option<Uuid>,
    proxy: Option<oneclient_net::AccountProxy>,
}

pub struct AuthService {
    store: Mutex<CredentialsStore>,
    /// Keyed by CSRF state token
    pending_logins: Mutex<HashMap<String, PendingLogin>>,
    pending_elyby: Mutex<HashMap<String, (CancellationToken, bool)>>,
    /// Serialises token renewal per account Microsoft rotates the refresh token
    /// on every use so concurrent renewals would sign the account out
    refresh_guards: StdMutex<HashMap<Uuid, Arc<Mutex<()>>>>,
    renewal_failures: StdMutex<HashMap<Uuid, RenewalFailure>>,
    token_validated: StdMutex<HashMap<Uuid, std::time::Instant>>,
    net: RequestClient,
    events: EventBus,
}

struct RenewalFailure {
    step: MinecraftAuthStep,
    status_code: StatusCode,
    delay: Duration,
    failed_at: SystemTime,
}

impl RenewalFailure {
    const FIRST_DELAY: Duration = Duration::from_secs(30);
    const MAX_DELAY: Duration = Duration::from_secs(60 * 60);

    fn after(previous: Option<&Self>, step: MinecraftAuthStep, status_code: StatusCode) -> Self {
        let delay = previous
            .filter(|previous| {
                previous
                    .failed_at
                    .elapsed()
                    .is_ok_and(|since| since.saturating_sub(previous.delay) < Self::MAX_DELAY)
            })
            .map_or(Self::FIRST_DELAY, |previous| {
                (previous.delay * 2).min(Self::MAX_DELAY)
            });
        Self {
            step,
            status_code,
            delay,
            failed_at: SystemTime::now(),
        }
    }

    fn error(&self) -> MinecraftAuthError {
        MinecraftAuthError::ServiceError {
            step: self.step,
            status_code: self.status_code,
        }
    }
}

impl AuthService {
    /// A missing or unreadable `auth.json` yields an empty store rather than
    /// failing so a corrupt file means "sign in again" not "will not start"
    pub async fn load(net: RequestClient, events: EventBus) -> AuthResult<Self> {
        Ok(Self::with_store(
            CredentialsStore::load().await?,
            net,
            events,
        ))
    }

    #[must_use]
    pub fn with_store(store: CredentialsStore, net: RequestClient, events: EventBus) -> Self {
        Self {
            store: Mutex::new(store),
            pending_logins: Mutex::new(HashMap::new()),
            pending_elyby: Mutex::new(HashMap::new()),
            refresh_guards: StdMutex::new(HashMap::new()),
            renewal_failures: StdMutex::new(HashMap::new()),
            token_validated: StdMutex::new(HashMap::new()),
            net,
            events,
        }
    }

    #[tracing::instrument(skip_all)]
    pub async fn begin_microsoft_login(
        &self,
        page_copy: LoginPageCopy,
    ) -> AuthResult<MicrosoftLoginSession> {
        self.begin_microsoft_login_for(page_copy, None).await
    }

    pub async fn begin_microsoft_login_for(
        &self,
        page_copy: LoginPageCopy,
        account: Option<Uuid>,
    ) -> AuthResult<MicrosoftLoginSession> {
        let proxy = if let Some(id) = account {
            self.account_snapshot(id).await?.proxy
        } else {
            None
        };
        let proxied = proxy
            .as_ref()
            .map(|p| p.client().map_err(AuthError::AccountProxy))
            .transpose()?;
        let client = proxied.as_ref().unwrap_or_else(|| self.net.http());
        tracing::info!("beginning Microsoft login");

        let (browser, pending) = msa::begin_browser_login(page_copy).await?;
        let device = msa::begin_device_login(client).await?;

        let mut logins = self.pending_logins.lock().await;
        // A login cancelled before its flow ever started has nobody left to remove
        // it so the next login sweeps it up
        logins.retain(|_, login| !login.cancel.is_cancelled());
        logins.insert(
            browser.state.clone(),
            PendingLogin {
                browser: Some(pending),
                cancel: CancellationToken::new(),
                account,
                proxy,
            },
        );

        Ok(MicrosoftLoginSession { browser, device })
    }

    /// Only one caller can ever claim a login
    async fn claim_pending_login(
        &self,
        state_token: &str,
    ) -> AuthResult<(PendingBrowserLogin, CancellationToken)> {
        let mut logins = self.pending_logins.lock().await;

        // Cancelled between `begin` and here the listener is already gone and
        // there is nothing to run
        if logins
            .get(state_token)
            .is_some_and(|login| login.cancel.is_cancelled())
        {
            logins.remove(state_token);
            return Err(AuthError::LoginCancelled);
        }

        let login = logins.get_mut(state_token).ok_or(AuthError::Minecraft(
            MinecraftAuthError::BrowserLoginNotFound,
        ))?;
        let cancel = login.cancel.clone();
        let browser = login.browser.take().ok_or(AuthError::Minecraft(
            MinecraftAuthError::BrowserLoginNotFound,
        ))?;

        Ok((browser, cancel))
    }

    #[tracing::instrument(skip_all)]
    pub async fn finish_microsoft_login(
        &self,
        session: MicrosoftLoginSession,
    ) -> AuthResult<MinecraftAccount> {
        tracing::info!("finishing Microsoft login");

        let (pending, cancel) = self.claim_pending_login(&session.browser.state).await?;
        let (account_id, proxy) = self
            .pending_logins
            .lock()
            .await
            .get(&session.browser.state)
            .map(|login| (login.account, login.proxy.clone()))
            .ok_or(AuthError::LoginCancelled)?;
        let proxied = proxy
            .as_ref()
            .map(|p| p.client().map_err(AuthError::AccountProxy))
            .transpose()?;
        let client = proxied.as_ref().unwrap_or_else(|| self.net.http());

        let events = self.events.clone();
        let flow =
            msa::finish_dual_login(client, pending, &session.device, |label, current, total| {
                events.progress(MICROSOFT_LOGIN_PROGRESS, label, current, total);
            },
        );

        // Losing the race drops `flow` and with it the device-code poll the
        // loopback listener and whichever request was mid-flight
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(AuthError::LoginCancelled),
            res = flow => res.map_err(AuthError::from),
        };

        // Whoever runs the flow owns the cleanup a cancel only flips the token
        self.pending_logins
            .lock()
            .await
            .remove(&session.browser.state);

        // Drives the card to 100% so the front-end can clear it a cancelled flow
        // needs this as much as a successful one
        self.events
            .progress(MICROSOFT_LOGIN_PROGRESS, "Signed in", 1, 1);

        // Re-read rather than trusting `result` the last handshake step can
        // complete in the same breath as a cancel
        if cancel.is_cancelled() {
            tracing::info!("Microsoft login cancelled by the user");
            return Err(AuthError::LoginCancelled);
        }

        if let Err(err) = &result {
            let mut chain = String::new();
            let mut source = std::error::Error::source(err);
            while let Some(cause) = source {
                chain.push_str(&format!("\n  caused by: {cause}"));
                source = cause.source();
            }
            tracing::warn!("Microsoft login failed: {err}{chain}");
        }

        let account = result?;
        if let Some(id) = account_id
            && self.account_snapshot(id).await?.game_id() != account.game_id()
        {
            return Err(AuthError::MinecraftTokenProfileMismatch);
        }
        tracing::info!(username = %account.username, "Microsoft login succeeded");
        self.store.lock().await.commit_account(account).await
    }

    /// The entry is deliberately left in the map `finish_microsoft_login` may
    /// not have claimed it yet and must find the cancelled token not a hole
    #[tracing::instrument(level = "debug", skip_all)]
    pub async fn cancel_microsoft_login(&self, state_token: &str) {
        let mut logins = self.pending_logins.lock().await;
        let Some(login) = logins.get_mut(state_token) else {
            return;
        };

        login.cancel.cancel();
        // Frees the port now if no flow ever took the listener once one has the
        // flow drops it as it unwinds
        login.browser = None;
    }

    pub async fn begin_elyby_login(&self, client_id: String) -> AuthResult<ElybyLoginSession> {
        let session = elyby::begin(self.net.http(), client_id).await?;
        let mut pending = self.pending_elyby.lock().await;
        pending.retain(|_, (token, _)| !token.is_cancelled());
        pending.insert(
            session.device.device_code.clone(),
            (CancellationToken::new(), false),
        );
        Ok(session)
    }

    pub async fn cancel_elyby_login(&self, device_code: &str) {
        if let Some((cancel, _)) = self.pending_elyby.lock().await.get(device_code) {
            cancel.cancel();
        }
    }

    pub async fn finish_elyby_login(
        &self,
        session: ElybyLoginSession,
    ) -> AuthResult<MinecraftAccount> {
        let cancel = {
            let mut pending = self.pending_elyby.lock().await;
            let entry = pending
                .get_mut(&session.device.device_code)
                .ok_or(AuthError::LoginCancelled)?;
            if entry.0.is_cancelled() {
                pending.remove(&session.device.device_code);
                return Err(AuthError::LoginCancelled);
            }
            if entry.1 {
                return Err(AuthError::LoginCancelled);
            }
            entry.1 = true;
            entry.0.clone()
        };
        let flow = elyby::finish(self.net.http(), &session, |label| {
            self.events.progress(ELYBY_LOGIN_PROGRESS, label, 0, 1);
        });
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(AuthError::LoginCancelled),
            result = flow => result.map_err(AuthError::from),
        };
        self.pending_elyby
            .lock()
            .await
            .remove(&session.device.device_code);
        self.events
            .progress(ELYBY_LOGIN_PROGRESS, "Ely.by sign-in finished", 1, 1);
        if cancel.is_cancelled() {
            return Err(AuthError::LoginCancelled);
        }
        if let Err(error) = &result {
            tracing::warn!(%error, "Ely.by sign-in failed");
        }
        self.store.lock().await.commit_account(result?).await
    }

    #[tracing::instrument(skip(self), fields(username = %username))]
    pub async fn add_offline_account(&self, username: String) -> AuthResult<MinecraftAccount> {
        self.store
            .lock()
            .await
            .add_offline_account_and_save(username)
            .await
    }

    pub async fn add_offline_account_with_override(
        &self,
        username: String,
        allow_invalid: bool,
    ) -> AuthResult<MinecraftAccount> {
        self.store
            .lock()
            .await
            .add_offline_account_with_override_and_save(username, allow_invalid)
            .await
    }

    pub async fn discover_custom_server(
        &self,
        api_url: &str,
        login_path: &str,
        refresh_path: &str,
    ) -> AuthResult<crate::custom::CustomServer> {
        Ok(crate::custom::discover_custom_server(
            self.net.http(),
            api_url,
            login_path,
            refresh_path,
        )
        .await?)
    }

    pub async fn begin_custom_login(
        &self,
        server: crate::custom::CustomServer,
        username: &str,
        password: &str,
    ) -> AuthResult<crate::custom::CustomLoginResponse> {
        Ok(crate::custom::login(server, username, password).await?)
    }

    pub async fn finish_custom_login(
        &self,
        response: crate::custom::CustomLoginResponse,
        profile: Uuid,
        cancel: CancellationToken,
    ) -> AuthResult<MinecraftAccount> {
        self.finish_yggdrasil_login(response, profile, cancel, false)
            .await
    }

    pub async fn finish_oneforall_login(
        &self,
        response: crate::custom::CustomLoginResponse,
        profile: Uuid,
        cancel: CancellationToken,
    ) -> AuthResult<MinecraftAccount> {
        response.server.verify_oneforall()?;
        self.finish_yggdrasil_login(response, profile, cancel, true)
            .await
    }

    async fn finish_yggdrasil_login(
        &self,
        response: crate::custom::CustomLoginResponse,
        profile: Uuid,
        cancel: CancellationToken,
        oneforall: bool,
    ) -> AuthResult<MinecraftAccount> {
        let mut account = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(AuthError::LoginCancelled),
            result = crate::custom::select_profile(response, profile) => result?,
        };
        if oneforall {
            account.kind = crate::AccountKind::OneForAll;
        }
        let mut store = self.store.lock().await;
        if cancel.is_cancelled() {
            return Err(AuthError::LoginCancelled);
        }
        store.commit_account(account).await
    }

    pub async fn preview_minecraft_token(
        &self,
        input: &crate::MinecraftTokenInput,
        proxy: Option<&oneclient_net::AccountProxy>,
    ) -> AuthResult<crate::TokenPreview> {
        let client = crate::minecraft_token::client(proxy)?;
        crate::minecraft_token::preview(&client, input).await
    }

    async fn verify_refresh_ownership(
        &self,
        input: &crate::MinecraftTokenInput,
        replace: Option<Uuid>,
    ) -> AuthResult<()> {
        if !input.refresh_token.is_empty()
            && self
                .store
                .lock()
                .await
                .list_accounts()
                .iter()
                .any(|account| {
                    Some(account.id) != replace && account.refresh_token == input.refresh_token
                })
        {
            return Err(AuthError::MinecraftTokenRefreshInUse);
        }
        Ok(())
    }

    pub async fn verify_minecraft_token_import(
        &self,
        input: &crate::MinecraftTokenInput,
        proxy: Option<&oneclient_net::AccountProxy>,
        replace: Option<Uuid>,
    ) -> AuthResult<MinecraftAccount> {
        self.verify_refresh_ownership(input, replace).await?;
        crate::minecraft_token::verify(input, proxy).await
    }

    pub async fn add_minecraft_token(
        &self,
        input: crate::MinecraftTokenInput,
        proxy: Option<oneclient_net::AccountProxy>,
        replace: Option<Uuid>,
        remember: bool,
        cancel: CancellationToken,
    ) -> AuthResult<MinecraftAccount> {
        self.verify_refresh_ownership(&input, replace).await?;
        let guard = replace.map(|id| self.refresh_guard(id));
        let _serial = if let Some(guard) = &guard {
            Some(guard.lock().await)
        } else {
            None
        };
        let account = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(AuthError::LoginCancelled),
            result = crate::minecraft_token::verify(&input, proxy.as_ref()) => result?,
        };
        let mut store = self.store.lock().await;
        if cancel.is_cancelled() {
            return Err(AuthError::LoginCancelled);
        }
        let account = store
            .store_minecraft_token(account, replace, remember)
            .await?;
        self.token_validated
            .lock()
            .unwrap()
            .insert(account.id, std::time::Instant::now());
        Ok(account)
    }

    pub async fn is_remembered(&self, id: Uuid) -> bool {
        self.store.lock().await.is_remembered(id)
    }

    pub async fn set_account_proxy(
        &self,
        id: Uuid,
        proxy: Option<oneclient_net::AccountProxy>,
    ) -> AuthResult<()> {
        let guard = self.refresh_guard(id);
        let _serial = guard.lock().await;
        let mut store = self.store.lock().await;
        let mut account = store
            .get_account(id)
            .cloned()
            .ok_or(AuthError::AccountNotFound(id))?;
        if account.is_offline() {
            return Err(AuthError::AccountProxy(
                "Offline accounts do not use authentication.",
            ));
        }
        account.proxy = proxy;
        store.update_account(account).await?;
        self.token_validated.lock().unwrap().remove(&id);
        Ok(())
    }

    async fn revalidate_minecraft_token(
        &self,
        mut account: MinecraftAccount,
    ) -> AuthResult<MinecraftAccount> {
        if account.signed_out && account.refresh_token.is_empty() {
            return Err(AuthError::MinecraftTokenRejected);
        }
        let client = account.auth_client()?;
        let result = crate::minecraft_token::profile(&client, &account.access_token).await;
        match result {
            Ok(profile) if profile.id == account.game_id() => {
                account.username = profile.name;
            }
            Err(AuthError::MinecraftTokenRejected | AuthError::MinecraftTokenNoProfile)
                if !account.refresh_token.is_empty() =>
            {
                let updated =
                    match crate::msa::refresh_imported_account(&client, &account.refresh_token)
                        .await
                    {
                        Ok(updated) => updated,
                        Err(MinecraftAuthError::RefreshTokenRevoked { .. }) => {
                            account.access_token.clear();
                            account.signed_out = true;
                            self.store.lock().await.update_account(account).await?;
                            return Err(AuthError::MinecraftTokenRejected);
                        }
                        Err(error) => return Err(error.into()),
                    };
                if updated.game_id() != account.game_id() {
                    return Err(AuthError::MinecraftTokenProfileMismatch);
                }
                account.access_token = updated.access_token;
                account.refresh_token = updated.refresh_token;
                account.username = updated.username;
                account.expires = updated.expires;
                account.signed_out = false;
            }
            Err(error @ AuthError::MinecraftTokenRejected)
            | Err(error @ AuthError::MinecraftTokenNoProfile) => {
                account.access_token.clear();
                account.signed_out = true;
                self.store.lock().await.update_account(account).await?;
                return Err(error);
            }
            Ok(_) => return Err(AuthError::MinecraftTokenProfileMismatch),
            Err(error) => return Err(error),
        }
        self.store
            .lock()
            .await
            .update_account(account.clone())
            .await?;
        Ok(account)
    }

    pub async fn rename_account(&self, id: Uuid, username: String) -> AuthResult<()> {
        let guard = self.refresh_guard(id);
        let _serialized = guard.lock().await;
        self.store.lock().await.rename_account(id, username).await
    }

    pub async fn list_accounts(&self) -> Vec<MinecraftAccount> {
        // Keep the launcher's store authoritative. The game's writer does not
        // preserve the fork's provider-specific account fields.
        self.store.lock().await.list_accounts()
    }

    pub async fn get_account(&self, id: Uuid) -> Option<MinecraftAccount> {
        self.store.lock().await.get_account(id).cloned()
    }

    #[tracing::instrument(level = "debug", skip_all)]
    pub async fn default_account(&self) -> AuthResult<Option<MinecraftAccount>> {
        self.store.lock().await.default_account().await
    }

    #[tracing::instrument(level = "debug", skip(self), fields(?id))]
    pub async fn set_default_account(&self, id: Option<Uuid>) -> AuthResult<()> {
        self.store.lock().await.set_default_user(id).await
    }

    #[tracing::instrument(skip(self), fields(%id))]
    pub async fn remove_account(&self, id: Uuid) -> AuthResult<()> {
        let guard = self.refresh_guard(id);
        let _serial = guard.lock().await;
        self.store.lock().await.remove_account(id).await?;
        self.token_validated.lock().unwrap().remove(&id);
        Ok(())
    }

    /// Debug aid puts the account straight into the state a rejected refresh
    /// token leaves behind
    #[tracing::instrument(skip(self), fields(%id))]
    pub async fn mark_signed_out(&self, id: Uuid) -> AuthResult<()> {
        let guard = self.refresh_guard(id);
        let _serialised = guard.lock().await;
        self.store.lock().await.mark_signed_out(id).await
    }

    /// Debug aid see [`CredentialsStore::corrupt_refresh_token`]
    #[tracing::instrument(skip(self), fields(%id))]
    pub async fn corrupt_refresh_token(&self, id: Uuid) -> AuthResult<()> {
        let guard = self.refresh_guard(id);
        let _serialised = guard.lock().await;
        self.store.lock().await.corrupt_refresh_token(id).await
    }

    pub async fn has_microsoft_account(&self) -> bool {
        self.store.lock().await.has_microsoft_account()
    }

    fn refresh_guard(&self, id: Uuid) -> Arc<Mutex<()>> {
        Arc::clone(
            self.refresh_guards
                .lock()
                .expect("refresh guard registry poisoned")
                .entry(id)
                .or_default(),
        )
    }

    fn recent_renewal_failure(&self, id: Uuid) -> Option<MinecraftAuthError> {
        self.renewal_failures
            .lock()
            .expect("renewal failure registry poisoned")
            .get(&id)
            .filter(|failure| {
                failure
                    .failed_at
                    .elapsed()
                    .is_ok_and(|since| since < failure.delay)
            })
            .map(RenewalFailure::error)
    }

    fn note_renewal(&self, id: Uuid, result: &Result<MinecraftAccount, MinecraftAuthError>) {
        let mut failures = self
            .renewal_failures
            .lock()
            .expect("renewal failure registry poisoned");
        match result {
            Err(MinecraftAuthError::ServiceError { step, status_code }) => {
                let failure = RenewalFailure::after(failures.get(&id), *step, *status_code);
                tracing::warn!(
                    ?step,
                    %status_code,
                    "token renewal failed; not retrying for {:?}",
                    failure.delay
                );
                failures.insert(id, failure);
            }
            Err(err) if store::is_transient_microsoft_error(err) => {}
            _ => {
                failures.remove(&id);
            }
        }
    }

    async fn account_snapshot(&self, id: Uuid) -> AuthResult<MinecraftAccount> {
        self.store
            .lock()
            .await
            .get_account(id)
            .cloned()
            .ok_or(AuthError::AccountNotFound(id))
    }

    fn check_saved_session(account: &MinecraftAccount) -> AuthResult<()> {
        if account.needs_sign_in() && account.refresh_token.is_empty() {
            let username = account.username.clone();
            return Err(if account.is_oneforall() {
                AuthError::OneForAllSessionExpired { username }
            } else {
                AuthError::SessionExpired { username }
            });
        }
        Ok(())
    }

    /// The store lock is never held across the Microsoft handshake only around
    /// the reads and the final write
    #[tracing::instrument(level = "debug", skip(self), fields(%id))]
    async fn renew_token(&self, id: Uuid, force: bool) -> AuthResult<MinecraftAccount> {
        let existing = self.account_snapshot(id).await?;
        if existing.is_minecraft_token() {
            let guard = self.refresh_guard(id);
            let _serial = guard.lock().await;
            let account = self.account_snapshot(id).await?;
            let recent = self
                .token_validated
                .lock()
                .unwrap()
                .get(&id)
                .is_some_and(|time| time.elapsed() < std::time::Duration::from_secs(30));
            if recent && !force && !account.needs_sign_in() && !account.is_expired() {
                return Ok(account);
            }
            let result = self.revalidate_minecraft_token(account).await?;
            self.token_validated
                .lock()
                .unwrap()
                .insert(id, std::time::Instant::now());
            return Ok(result);
        }
        Self::check_saved_session(&existing)?;
        // A OneForAll refresh rotates the token still held by any running game.
        // Keep a current session for ordinary launches.
        if existing.is_offline()
            || (!force
                && !existing.needs_sign_in()
                && !existing.is_expired()
                && (!existing.is_custom() || existing.is_oneforall()))
        {
            return Ok(existing);
        }

        let guard = self.refresh_guard(id);
        let _serialised = guard.lock().await;

        // Re-read under the guard whoever held it may have just refreshed
        let existing = self.account_snapshot(id).await?;
        Self::check_saved_session(&existing)?;
        if existing.is_offline()
            || (!force
                && !existing.needs_sign_in()
                && !existing.is_expired()
                && (!existing.is_custom() || existing.is_oneforall()))
        {
            return Ok(existing);
        }

        if existing.is_microsoft() && !force && let Some(err) = self.recent_renewal_failure(id) {
            return Err(err.into());
        }

        tracing::info!(username = %existing.username, "renewing account access token");
        let proxied = if existing.proxy.is_some() {
            Some(existing.auth_client()?)
        } else {
            None
        };
        let auth_client = proxied.as_ref().unwrap_or_else(|| self.net.http());
        let result = if existing.is_custom() {
            crate::custom::refresh(&existing)
                .await
                .map_err(AuthError::from)
        } else if existing.is_elyby() {
            elyby::refresh(auth_client, &existing)
                .await
                .map_err(AuthError::from)
        } else {
            let result = msa::refresh_microsoft_account(auth_client, &existing).await;
            self.note_renewal(id, &result);
            result.map_err(AuthError::from)
        };
        match result {
            Ok(mut refreshed) => {
                refreshed.id = existing.id;
                refreshed.profile_id = existing.profile_id;
                refreshed.proxy = existing.proxy.clone();
                self.store
                    .lock()
                    .await
                    .commit_refreshed_account(refreshed.clone())
                    .await?;
                Ok(refreshed)
            }
            Err(AuthError::Minecraft(MinecraftAuthError::RefreshTokenRevoked { .. })) => {
                tracing::warn!(username = %existing.username, "refresh token rejected, marking account signed out");
                self.store.lock().await.mark_signed_out(id).await?;
                Err(AuthError::SessionExpired {
                    username: existing.username,
                })
            }
            Err(AuthError::Custom(crate::custom::CustomAuthError::InvalidSession))
                if existing.is_oneforall() =>
            {
                self.store.lock().await.mark_signed_out(id).await?;
                Err(AuthError::OneForAllSessionExpired {
                    username: existing.username,
                })
            }
            Err(err) => {
                if store::is_transient_auth_error(&err) {
                    tracing::warn!("keeping stored credentials after transient renewal failure");
                    let mut snapshot = existing;
                    if snapshot.is_custom() || snapshot.is_elyby() || snapshot.proxy.is_some() {
                        snapshot.access_token.clear();
                    }
                    Ok(snapshot)
                } else {
                    Err(err.into())
                }
            }
        }
    }

    #[tracing::instrument(level = "debug", skip(self), fields(%id))]
    pub async fn refresh_account(&self, id: Uuid) -> AuthResult<MinecraftAccount> {
        self.renew_token(id, true).await
    }

    /// A signed-out account is skipped rather than failing the whole batch it
    /// already shows as needing a sign-in
    #[tracing::instrument(level = "debug", skip_all)]
    pub async fn refresh_all_accounts(&self) -> AuthResult<Vec<MinecraftAccount>> {
        let ids: Vec<Uuid> = self
            .store
            .lock()
            .await
            .list_accounts()
            .iter()
            .map(|a| a.id)
            .collect();
        let mut refreshed = Vec::with_capacity(ids.len());

        for id in ids {
            match self.renew_token(id, true).await {
                Ok(account) => refreshed.push(account),
                Err(
                    AuthError::SessionExpired { .. }
                    | AuthError::OneForAllSessionExpired { .. }
                    | AuthError::MinecraftTokenRejected,
                ) => {}
                Err(err) => return Err(err),
            }
        }

        Ok(refreshed)
    }

    /// A revoked refresh token is only discovered by trying it doing so at
    /// startup surfaces the sign-out before the user presses play
    /// Only lapsed tokens are tried a live one needs no renewal yet
    /// Returns whether any account was newly marked signed out
    #[tracing::instrument(level = "debug", skip_all)]
    pub async fn check_expired_sessions(&self) -> bool {
        let ids: Vec<Uuid> = self
            .store
            .lock()
            .await
            .users
            .values()
            .filter(|a| a.is_microsoft() && !a.needs_sign_in() && a.is_expired())
            .map(|a| a.id)
            .collect();

        let mut signed_out = false;
        for id in ids {
            match self.renew_token(id, false).await {
                Ok(_) => {}
                Err(AuthError::SessionExpired { .. }) => signed_out = true,
                Err(err) => tracing::warn!(%id, "startup session check failed: {err}"),
            }
        }
        signed_out
    }

    #[tracing::instrument(level = "debug", skip(self), fields(%id))]
    pub async fn account_for_launch(&self, id: Uuid) -> AuthResult<MinecraftAccount> {
        let account = match self.renew_token(id, false).await {
            Ok(account) => account,
            // A signed-out account still plays under its saved name and uuid
            // with an empty token like an offline account singleplayer works
            // and the UI keeps asking for a sign-in
            Err(
                AuthError::SessionExpired { username }
                | AuthError::OneForAllSessionExpired { username },
            ) => {
                tracing::info!(%username, "launching signed-out account without a token");
                let mut profile = self.account_snapshot(id).await?;
                profile.access_token.clear();
                profile
            }
            Err(error @ AuthError::Custom(crate::custom::CustomAuthError::Rejected(401 | 403))) => {
                let mut profile = self.account_snapshot(id).await?;
                if !profile.is_oneforall() {
                    return Err(error);
                }
                profile.access_token.clear();
                profile
            }
            Err(err) => return Err(err),
        };

        Ok(account)
    }

    #[tracing::instrument(level = "debug", skip_all)]
    pub async fn default_account_for_launch(&self) -> AuthResult<Option<MinecraftAccount>> {
        let Some(id) = self.store.lock().await.resolve_default_id().await? else {
            return Ok(None);
        };
        Ok(Some(self.account_for_launch(id).await?))
    }

    /// Official launcher services require a verified Mojang session. Check the
    /// stored provider before renewing an account, since renewal can revoke a
    /// Drasl session already in use by Minecraft.
    pub async fn default_mojang_account_for_launch(&self) -> AuthResult<Option<MinecraftAccount>> {
        let Some(account) = self
            .default_account()
            .await?
            .filter(MinecraftAccount::uses_mojang_session)
        else {
            return Ok(None);
        };
        Ok(Some(self.account_for_launch(account.id).await?))
    }
}

#[cfg(test)]
mod tests {
    use oneclient_net::NetConfig;

    use super::*;
    use crate::data::DeviceCodeLogin;

    fn service(events: EventBus) -> AuthService {
        let net = RequestClient::new(NetConfig::default()).expect("net client");
        AuthService::with_store(CredentialsStore::default(), net, events)
    }

    /// Registers a login the way `begin_microsoft_login` does minus the device
    /// code request which is the only half that needs the network
    async fn register_login(service: &AuthService) -> MicrosoftLoginSession {
        let page_copy = LoginPageCopy {
            waiting_heading: "".into(),
            waiting_body: "".into(),
            success_heading: "".into(),
            success_body: "".into(),
            failed_heading: "".into(),
            failed_body: "".into(),
        };
        let (browser, pending) = msa::begin_browser_login(page_copy)
            .await
            .expect("loopback bind");

        service.pending_logins.lock().await.insert(
            browser.state.clone(),
            PendingLogin {
                browser: Some(pending),
                cancel: CancellationToken::new(),
                account: None,
                proxy: None,
            },
        );

        MicrosoftLoginSession {
            browser,
            device: DeviceCodeLogin {
                user_code: "ABCD-EFGH".to_string(),
                device_code: "device-code".to_string(),
                verification_uri: "https://microsoft.com/link".to_string(),
                expires_in: 900,
                interval: 5,
                message: String::new(),
            },
        }
    }

    #[tokio::test]
    async fn cancelled_elyby_login_never_requests_tokens_or_commits_an_account() {
        let (events, _rx) = EventBus::channel();
        let service = service(events);
        let session = ElybyLoginSession {
            client_id: "oneforalllauncher".into(),
            device: DeviceCodeLogin {
                user_code: "user".into(),
                device_code: "private-device".into(),
                verification_uri: "https://account.ely.by/code".into(),
                expires_in: 600,
                interval: 5,
                message: String::new(),
            },
        };
        service.pending_elyby.lock().await.insert(
            session.device.device_code.clone(),
            (CancellationToken::new(), false),
        );
        service
            .cancel_elyby_login(&session.device.device_code)
            .await;
        assert!(matches!(
            service.finish_elyby_login(session).await,
            Err(AuthError::LoginCancelled)
        ));
        assert!(service.pending_elyby.lock().await.is_empty());
        assert!(service.store.lock().await.users.is_empty());
    }

    #[tokio::test]
    async fn a_cancel_that_beats_the_flow_is_still_a_cancel() {
        // A quick cancel can land before the flow claims the login
        let (events, _rx) = EventBus::channel();
        let service = service(events);
        let session = register_login(&service).await;

        service.cancel_microsoft_login(session.dedupe_key()).await;
        let err = service.finish_microsoft_login(session).await.unwrap_err();

        assert!(matches!(err, AuthError::LoginCancelled), "{err}");
        assert!(service.pending_logins.lock().await.is_empty());
        assert!(service.store.lock().await.list_accounts().is_empty());
    }

    #[tokio::test]
    async fn a_cancel_frees_the_loopback_port_it_was_holding() {
        let (events, _rx) = EventBus::channel();
        let service = service(events);
        let session = register_login(&service).await;

        service.cancel_microsoft_login(session.dedupe_key()).await;

        let logins = service.pending_logins.lock().await;
        let login = logins
            .get(session.dedupe_key())
            .expect("the entry is what a flow starting late reads the cancel from");
        assert!(login.cancel.is_cancelled());
        assert!(
            login.browser.is_none(),
            "the listener should be dropped rather than left bound"
        );
    }

    #[tokio::test]
    async fn a_cancel_reaches_a_flow_that_has_already_claimed_the_login() {
        // Once claimed the entry is the only channel a cancel has to the flow
        let (events, _rx) = EventBus::channel();
        let service = service(events);
        let session = register_login(&service).await;

        let (_listener, cancel) = service
            .claim_pending_login(session.dedupe_key())
            .await
            .expect("claim");
        service.cancel_microsoft_login(session.dedupe_key()).await;

        assert!(cancel.is_cancelled());
    }

    #[tokio::test]
    async fn a_login_can_only_be_claimed_once() {
        let (events, _rx) = EventBus::channel();
        let service = service(events);
        let session = register_login(&service).await;

        service
            .claim_pending_login(session.dedupe_key())
            .await
            .expect("claim");
        let claimed_again = service.claim_pending_login(session.dedupe_key()).await;

        assert!(matches!(
            claimed_again,
            Err(AuthError::Minecraft(
                MinecraftAuthError::BrowserLoginNotFound
            ))
        ));
    }

    fn signed_out_service() -> (AuthService, Uuid) {
        let mut account = crate::offline::offline_account("MsaUser".to_string());
        account.kind = crate::data::AccountKind::Microsoft;
        account.signed_out = true;
        let id = account.id;

        let mut store = CredentialsStore::default();
        store.users.insert(id, account);
        store.default_user = Some(id);

        let (events, _rx) = EventBus::channel();
        let net = RequestClient::new(NetConfig::default()).expect("net client");
        (AuthService::with_store(store, net, events), id)
    }

    #[tokio::test]
    async fn a_signed_out_account_still_launches_without_touching_the_network() {
        let (service, id) = signed_out_service();

        let account = service
            .default_account_for_launch()
            .await
            .expect("a signed-out account must still launch")
            .expect("the only account is the default");
        assert_eq!(account.id, id);
        assert!(account.needs_sign_in());
        assert!(account.access_token.is_empty());
    }

    #[tokio::test]
    async fn oneforall_launch_preserves_identity_with_or_without_a_current_session() {
        let (service, id) = signed_out_service();
        let mut profile = service.account_snapshot(id).await.unwrap();
        profile.kind = crate::data::AccountKind::OneForAll;
        profile.profile_id = Some(Uuid::new_v4());
        profile.expires = chrono::Utc::now() + chrono::Duration::hours(1);

        for signed_out in [false, true] {
            profile.signed_out = signed_out;
            profile.access_token = if signed_out { "" } else { "fixture-token" }.into();
            service.store.lock().await.users.insert(id, profile.clone());

            // The fixture has no server details. A network refresh would fail.
            let launch = service.account_for_launch(id).await.unwrap();
            assert_eq!(launch.game_id(), profile.game_id());
            assert_eq!(launch.username, profile.username);
            assert_eq!(launch.access_token, profile.access_token);
            assert_eq!(launch.needs_sign_in(), signed_out);
        }
    }

    #[tokio::test]
    async fn official_services_skip_drasl_accounts_before_refresh() {
        let (events, _rx) = EventBus::channel();
        let service = service(events);
        for kind in [crate::data::AccountKind::Custom, crate::data::AccountKind::OneForAll] {
            let mut account = crate::offline::offline_account("OneForAllTester".to_owned());
            account.kind = kind;
            {
                let mut store = service.store.lock().await;
                store.default_user = Some(account.id);
                store.users.insert(account.id, account);
            }
            // The fixture has no auth server. Attempting a custom refresh would
            // cause an error, while the official service should return no account.
            assert!(
                service
                    .default_mojang_account_for_launch()
                    .await
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[tokio::test]
    async fn refresh_all_skips_signed_out_accounts() {
        let (service, id) = signed_out_service();

        let refreshed = service.refresh_all_accounts().await.unwrap();
        assert!(refreshed.is_empty());
        assert!(
            service.get_account(id).await.is_some(),
            "the entry must stay listed"
        );
    }

    fn expired_service() -> (AuthService, Uuid) {
        let mut account = crate::offline::offline_account("MsaUser".to_string());
        account.kind = crate::data::AccountKind::Microsoft;
        account.refresh_token = "refresh-token".to_string();
        account.access_token = "access-token".to_string();
        account.expires = chrono::DateTime::UNIX_EPOCH;
        let id = account.id;

        let mut store = CredentialsStore::default();
        store.users.insert(id, account);
        store.default_user = Some(id);

        let (events, _rx) = EventBus::channel();
        let net = RequestClient::new(NetConfig::default()).expect("net client");
        (AuthService::with_store(store, net, events), id)
    }

    fn rate_limited() -> Result<MinecraftAccount, MinecraftAuthError> {
        Err(MinecraftAuthError::ServiceError {
            step: MinecraftAuthStep::MinecraftToken,
            status_code: StatusCode::TOO_MANY_REQUESTS,
        })
    }

    #[tokio::test]
    async fn a_failed_renewal_is_not_retried_by_every_caller() {
        let (service, id) = expired_service();
        service.note_renewal(id, &rate_limited());

        for _ in 0..3 {
            let err = service.default_account_for_launch().await.unwrap_err();
            assert!(
                matches!(
                    err,
                    AuthError::Minecraft(MinecraftAuthError::ServiceError {
                        step: MinecraftAuthStep::MinecraftToken,
                        status_code: StatusCode::TOO_MANY_REQUESTS,
                    })
                ),
                "{err}"
            );
        }
        assert!(!service.get_account(id).await.unwrap().needs_sign_in());
    }

    #[test]
    fn renewal_backoff_grows_and_any_other_answer_clears_it() {
        let (service, id) = expired_service();

        service.note_renewal(id, &rate_limited());
        let first = service.renewal_failures.lock().unwrap()[&id].delay;
        service.note_renewal(id, &rate_limited());
        let second = service.renewal_failures.lock().unwrap()[&id].delay;
        assert_eq!(first, RenewalFailure::FIRST_DELAY);
        assert_eq!(second, first * 2);

        service.note_renewal(id, &Err(MinecraftAuthError::HashError));
        assert!(service.recent_renewal_failure(id).is_none());

        service.note_renewal(id, &rate_limited());
        let account = service.store.try_lock().unwrap().users[&id].clone();
        service.note_renewal(id, &Ok(account));
        assert!(service.recent_renewal_failure(id).is_none());
    }

    #[test]
    fn a_revoked_token_clears_the_backoff() {
        let (service, id) = expired_service();
        service.note_renewal(id, &rate_limited());

        service.note_renewal(
            id,
            &Err(MinecraftAuthError::RefreshTokenRevoked {
                error: "invalid_grant".to_string(),
            }),
        );

        assert!(service.recent_renewal_failure(id).is_none());
    }

    #[test]
    fn a_failure_long_after_the_last_starts_the_backoff_over() {
        let stale = RenewalFailure {
            step: MinecraftAuthStep::MinecraftToken,
            status_code: StatusCode::TOO_MANY_REQUESTS,
            delay: RenewalFailure::MAX_DELAY,
            failed_at: SystemTime::now() - RenewalFailure::MAX_DELAY * 3,
        };
        let next = RenewalFailure::after(
            Some(&stale),
            MinecraftAuthStep::MinecraftToken,
            StatusCode::TOO_MANY_REQUESTS,
        );
        assert_eq!(next.delay, RenewalFailure::FIRST_DELAY);
    }

    #[tokio::test]
    async fn the_startup_check_leaves_live_and_signed_out_accounts_alone() {
        let (service, signed_out_id) = signed_out_service();

        let mut live = crate::offline::offline_account("LiveUser".to_string());
        live.kind = crate::data::AccountKind::Microsoft;
        live.expires = chrono::Utc::now() + chrono::TimeDelta::hours(12);
        let live_id = live.id;
        service.store.lock().await.users.insert(live_id, live);

        // Neither account qualifies so this must return without a request
        assert!(!service.check_expired_sessions().await);
        assert!(!service.get_account(live_id).await.unwrap().needs_sign_in());
        assert!(
            service
                .get_account(signed_out_id)
                .await
                .unwrap()
                .needs_sign_in()
        );
    }
}
