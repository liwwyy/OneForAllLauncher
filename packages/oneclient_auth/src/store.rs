use std::collections::HashMap;

use uuid::Uuid;

use oneclient_common::paths;

use crate::data::{AccountKind, MinecraftAccount};
use crate::error::{AuthError, AuthResult, MinecraftAuthError};
use crate::offline::{offline_account, validate_offline_username_with_override};

#[derive(Debug, serde::Serialize, serde::Deserialize, Default)]
pub struct CredentialsStore {
    pub users: HashMap<Uuid, MinecraftAccount>,
    pub default_user: Option<Uuid>,
    #[serde(skip)]
    pub(crate) minecraft_tokens: HashMap<Uuid, MinecraftAccount>,
    #[serde(skip)]
    temporary_default: Option<Uuid>,
}

impl CredentialsStore {
    #[tracing::instrument(level = "debug")]
    pub async fn load() -> AuthResult<Self> {
        let path = paths::auth_file()?;
        if !path.exists() {
            return Ok(Self::default());
        }

        // Older builds left the file readable by everyone
        if let Err(err) = polyio::set_owner_only(&path) {
            tracing::warn!("failed to restrict the auth file to its owner: {err}");
        }

        match polyio::read_json(&path).await {
            Ok(store) => Ok(store),
            Err(_) => {
                tracing::warn!("failed to read launcher credentials");
                Ok(Self::default())
            }
        }
    }

    #[tracing::instrument(level = "debug", skip_all)]
    pub async fn save(&self) -> AuthResult<()> {
        let path = paths::auth_file()?;

        polyio::write_json_atomic_private(&path, self).await?;
        Ok(())
    }

    pub fn has_microsoft_account(&self) -> bool {
        self.users
            .values()
            .any(|account| account.kind == AccountKind::Microsoft)
    }

    pub fn list_accounts(&self) -> Vec<MinecraftAccount> {
        self.users
            .values()
            .chain(self.minecraft_tokens.values())
            .cloned()
            .collect()
    }

    pub fn get_account(&self, id: Uuid) -> Option<&MinecraftAccount> {
        self.users
            .get(&id)
            .or_else(|| self.minecraft_tokens.get(&id))
    }

    pub(crate) async fn store_minecraft_token(
        &mut self,
        mut account: MinecraftAccount,
        replace: Option<Uuid>,
        remember: bool,
    ) -> AuthResult<MinecraftAccount> {
        let game_id = account.game_id();
        let existing = if let Some(id) = replace {
            let existing = self
                .get_account(id)
                .filter(|a| a.is_minecraft_token())
                .ok_or(AuthError::AccountNotFound(id))?;
            if existing.game_id() != game_id {
                return Err(AuthError::MinecraftTokenProfileMismatch);
            }
            Some(existing.id)
        } else {
            self.users
                .values()
                .chain(self.minecraft_tokens.values())
                .find(|a| a.is_minecraft_token() && a.game_id() == game_id)
                .map(|a| a.id)
        };
        if let Some(id) = existing {
            account.id = id;
        }
        let id = account.id;
        let saved_default = self.default_user;
        let temporary_default = self.temporary_default;
        let previous_saved = self.users.remove(&id);
        let previous_temporary = self.minecraft_tokens.remove(&id);
        if remember {
            self.users.insert(id, account.clone());
            if replace.is_none() || temporary_default == Some(id) || saved_default == Some(id) {
                self.default_user = Some(id);
                self.temporary_default = None;
            }
        } else {
            self.minecraft_tokens.insert(id, account.clone());
            if self.default_user == Some(id) {
                self.default_user = self.users.keys().copied().next();
            }
            if replace.is_none() || temporary_default == Some(id) || saved_default == Some(id) {
                self.temporary_default = Some(id);
            }
        }
        if (remember || previous_saved.is_some())
            && let Err(error) = self.save().await
        {
            self.users.remove(&id);
            self.minecraft_tokens.remove(&id);
            if let Some(old) = previous_saved {
                self.users.insert(id, old);
            }
            if let Some(old) = previous_temporary {
                self.minecraft_tokens.insert(id, old);
            }
            self.default_user = saved_default;
            self.temporary_default = temporary_default;
            return Err(error);
        }
        Ok(account)
    }

    pub(crate) fn is_remembered(&self, id: Uuid) -> bool {
        self.users.contains_key(&id)
    }

    pub(crate) async fn update_account(&mut self, account: MinecraftAccount) -> AuthResult<()> {
        let id = account.id;
        if let Some(entry) = self.minecraft_tokens.get_mut(&id) {
            *entry = account;
            return Ok(());
        }
        let entry = self
            .users
            .get_mut(&id)
            .ok_or(AuthError::AccountNotFound(id))?;
        let old = std::mem::replace(entry, account);
        if let Err(error) = self.save().await {
            self.users.insert(id, old);
            return Err(error);
        }
        Ok(())
    }

    #[tracing::instrument(level = "debug", skip_all, fields(username = %account.username))]
    pub async fn commit_account(&mut self, account: MinecraftAccount) -> AuthResult<MinecraftAccount> {
        let account = self.prepare_account(account)?;
        self.users.insert(account.id, account.clone());

        if self.default_user.is_none() {
            self.default_user = Some(account.id);
        }

        self.save().await?;
        tracing::debug!("committed account to credentials store");
        Ok(account)
    }

    fn prepare_account(&self, mut account: MinecraftAccount) -> AuthResult<MinecraftAccount> {
        let game_id = account.game_id();
        let existing = self.users.values().find(|entry| {
            entry.kind == account.kind && entry.game_id() == game_id
                && entry.custom.as_ref().map(|c| &c.server.api_url)
                    == account.custom.as_ref().map(|c| &c.server.api_url)
        });
        if self.users.values().any(|entry| {
            entry.kind == account.kind
                && entry.username.eq_ignore_ascii_case(&account.username)
                && existing.is_none_or(|same| same.id != entry.id)
                && (!account.is_oneforall() || entry.authlib_url() == account.authlib_url())
        }) {
            return Err(AuthError::DuplicateUsername { username: account.username });
        }
        if let Some(existing) = existing {
            account.id = existing.id;
            account.profile_id = existing.profile_id;
            account.proxy = existing.proxy.clone();
        } else if account.is_oneforall() || self.users.contains_key(&account.id) {
            // Keep the OneForAll launcher entry distinct from the game profile.
            account.profile_id = Some(game_id);
            loop {
                account.id = Uuid::new_v4();
                if !self.users.contains_key(&account.id) { break; }
            }
        }
        Ok(account)
    }

    pub fn add_offline_account(&mut self, username: String) -> AuthResult<MinecraftAccount> {
        let account = self.insert_offline_account(username, false)?;
        Ok(account)
    }

    #[tracing::instrument(level = "debug", skip(self), fields(username = %username))]
    pub async fn add_offline_account_and_save(
        &mut self,
        username: String,
    ) -> AuthResult<MinecraftAccount> {
        let account = self.insert_offline_account(username, false)?;
        self.save().await?;
        Ok(account)
    }

    pub fn add_offline_account_with_override(
        &mut self,
        username: String,
        allow_invalid: bool,
    ) -> AuthResult<MinecraftAccount> {
        self.insert_offline_account(username, allow_invalid)
    }

    pub async fn add_offline_account_with_override_and_save(
        &mut self,
        username: String,
        allow_invalid: bool,
    ) -> AuthResult<MinecraftAccount> {
        let account = self.insert_offline_account(username, allow_invalid)?;
        self.save().await?;
        Ok(account)
    }

    fn insert_offline_account(
        &mut self,
        username: String,
        allow_invalid: bool,
    ) -> AuthResult<MinecraftAccount> {
        validate_offline_username_with_override(&username, allow_invalid)?;

        if self
            .users
            .values()
            .any(|u| u.kind == AccountKind::Offline && u.username.eq_ignore_ascii_case(&username))
        {
            return Err(AuthError::DuplicateUsername { username });
        }

        let account = self.prepare_account(offline_account(username))?;
        self.users.insert(account.id, account.clone());
        if self.default_user.is_none() {
            self.default_user = Some(account.id);
        }
        Ok(account)
    }

    #[tracing::instrument(level = "debug", skip_all, fields(%account.id))]
    pub async fn commit_refreshed_account(&mut self, account: MinecraftAccount) -> AuthResult<()> {
        self.users.insert(account.id, account);
        self.save().await?;
        tracing::debug!("stored refreshed account");
        Ok(())
    }

    fn renamed_account(&self, id: Uuid, username: String) -> AuthResult<MinecraftAccount> {
        validate_offline_username_with_override(&username, false)?;
        let mut renamed = self.users.get(&id).ok_or(AuthError::AccountNotFound(id))?.clone();
        if self.users.values().any(|account| account.id != id
            && account.kind == renamed.kind
            && account.authlib_url() == renamed.authlib_url()
            && account.username.eq_ignore_ascii_case(&username))
        {
            return Err(AuthError::DuplicateUsername { username });
        }
        if renamed.is_offline() {
            // Wardrobe paths, account selection and last-played references use the stable entry ID.
            renamed.profile_id = Some(crate::offline_uuid(&username));
        }
        renamed.username = username;
        Ok(renamed)
    }

    pub async fn rename_account(&mut self, id: Uuid, username: String) -> AuthResult<()> {
        let renamed = self.renamed_account(id, username)?;
        let previous = self.users.insert(id, renamed).expect("renamed an existing account");
        if let Err(error) = self.save().await {
            self.users.insert(id, previous);
            return Err(error);
        }
        Ok(())
    }

    /// Keeps the entry and its default slot so the UI can offer a sign-in for
    /// this exact account The refresh token is kept too Microsoft sometimes
    /// rejects a good one and the next renewal retries it
    #[tracing::instrument(level = "debug", skip(self), fields(%id))]
    pub async fn mark_signed_out(&mut self, id: Uuid) -> AuthResult<()> {
        let Some(account) = self.users.get_mut(&id) else {
            return Err(AuthError::AccountNotFound(id));
        };

        account.signed_out = true;
        account.access_token.clear();
        self.save().await?;
        Ok(())
    }

    /// Debug aid swaps in a token Microsoft will reject and backdates expiry so
    /// the next launch walks the real `invalid_grant` path
    #[tracing::instrument(level = "debug", skip(self), fields(%id))]
    pub async fn corrupt_refresh_token(&mut self, id: Uuid) -> AuthResult<()> {
        let Some(account) = self.users.get_mut(&id) else {
            return Err(AuthError::AccountNotFound(id));
        };

        account.refresh_token = "oneclient-debug-invalid-refresh-token".to_string();
        account.expires = chrono::DateTime::UNIX_EPOCH;
        self.save().await?;
        Ok(())
    }

    #[tracing::instrument(level = "debug", skip(self), fields(%id))]
    pub async fn remove_account(&mut self, id: Uuid) -> AuthResult<Option<MinecraftAccount>> {
        if let Some(removed) = self.minecraft_tokens.remove(&id) {
            if self.temporary_default == Some(id) {
                self.temporary_default = None;
            }
            return Ok(Some(removed));
        }
        let removed = self.users.remove(&id);

        if self.default_user == Some(id) {
            self.default_user = self.users.keys().copied().next();
        }

        self.save().await?;
        Ok(removed)
    }

    #[tracing::instrument(level = "debug", skip(self), fields(?id))]
    pub async fn set_default_user(&mut self, id: Option<Uuid>) -> AuthResult<()> {
        if id.is_some_and(|id| self.minecraft_tokens.contains_key(&id)) {
            self.temporary_default = id;
            return Ok(());
        }
        if let Some(id) = id
            && !self.users.contains_key(&id)
        {
            return Err(AuthError::AccountNotFound(id));
        }

        self.default_user = id;
        self.save().await?;
        self.temporary_default = None;
        Ok(())
    }

    #[tracing::instrument(level = "debug", skip_all)]
    pub async fn resolve_default_id(&mut self) -> AuthResult<Option<Uuid>> {
        if let Some(id) = self.temporary_default {
            return Ok(Some(id));
        }
        let id = self
            .default_user
            .or_else(|| self.users.keys().copied().next());

        let Some(id) = id else {
            return Ok(None);
        };

        if !self.users.contains_key(&id) {
            return Ok(None);
        }

        if self.default_user != Some(id) {
            self.default_user = Some(id);
            self.save().await?;
        }

        Ok(Some(id))
    }

    /// Never touches the network callers that need a usable token go through
    /// [`crate::AuthService::account_for_launch`]
    #[tracing::instrument(level = "debug", skip_all)]
    pub async fn default_account(&mut self) -> AuthResult<Option<MinecraftAccount>> {
        let Some(id) = self.resolve_default_id().await? else {
            return Ok(None);
        };
        Ok(self.get_account(id).cloned())
    }
}

/// A transient failure must keep the existing token discarding it because
/// Wi-Fi dropped would sign the user out of a working account
pub(crate) fn is_transient_auth_error(err: &AuthError) -> bool {
    if let AuthError::Custom(error) = err {
        return error.is_transient();
    }
    if let AuthError::Elyby(error) = err {
        return error.is_transient();
    }
    matches!(err, AuthError::Minecraft(error) if is_transient_microsoft_error(error))
}

pub(crate) fn is_transient_microsoft_error(err: &MinecraftAuthError) -> bool {
    matches!(
        err,
        MinecraftAuthError::RequestError { source, .. }
            if source.is_connect() || source.is_timeout()
    )
}

#[cfg(test)]
mod provider_identity_tests {
    use super::*;

    #[test]
    fn same_name_requires_different_kinds_and_preserves_game_identity() {
        let mut store = CredentialsStore::default();
        let offline = store.add_offline_account("liwwyy".into()).unwrap();
        let mut elyby = offline.clone();
        elyby.kind = AccountKind::Elyby;
        let elyby = store.prepare_account(elyby).unwrap();
        assert_ne!(elyby.id, offline.id);
        assert_eq!(elyby.game_id(), offline.game_id());
        store.users.insert(elyby.id, elyby.clone());
        let mut duplicate = elyby.clone();
        duplicate.id = Uuid::new_v4();
        duplicate.profile_id = None;
        duplicate.username = "LIWWYY".into();
        assert!(matches!(store.prepare_account(duplicate), Err(AuthError::DuplicateUsername { .. })));
        let signed_in_again = store.prepare_account(elyby.clone()).unwrap();
        assert_eq!(signed_in_again.id, elyby.id);
        let raw = serde_json::to_string(&store).unwrap();
        let restored: CredentialsStore = serde_json::from_str(&raw).unwrap();
        assert_eq!(restored.users[&elyby.id].game_id(), offline.game_id());
        assert_eq!(restored.default_user, Some(offline.id));
    }

    #[test]
    fn offline_rename_changes_game_uuid_and_preserves_account_and_wardrobe_keys() {
        let mut store = CredentialsStore::default();
        let account = store.add_offline_account("OldName".into()).unwrap();
        store.add_offline_account("TakenName".into()).unwrap();
        assert!(matches!(store.renamed_account(account.id, "takenname".into()), Err(AuthError::DuplicateUsername { .. })));
        let renamed = store.renamed_account(account.id, "NewName".into()).unwrap();
        assert_eq!(renamed.id, account.id);
        assert_eq!(renamed.skin_profile_key(), account.skin_profile_key());
        assert_eq!(renamed.game_id(), crate::offline_uuid("NewName"));
        assert_ne!(renamed.game_id(), account.game_id());
        assert_eq!(store.default_user, Some(account.id));
    }

    #[tokio::test]
    async fn minecraft_tokens_do_not_replace_or_persist_a_saved_account() {
        let mut store = CredentialsStore::default();
        let mut microsoft = store.add_offline_account("TestPlayer".into()).unwrap();
        microsoft.kind = AccountKind::Microsoft;
        store.users.insert(microsoft.id, microsoft.clone());
        let token = |value: &str| {
            let mut session = microsoft.clone();
            session.id = Uuid::new_v4();
            session.profile_id = Some(microsoft.game_id());
            session.kind = AccountKind::MinecraftToken;
            session.access_token = value.into();
            session
        };
        let session = store
            .store_minecraft_token(token("fixture-token"), None, false)
            .await
            .unwrap();
        assert_ne!(session.id, microsoft.id);
        assert_eq!(
            store.default_account().await.unwrap().unwrap().id,
            session.id
        );
        let replaced = store
            .store_minecraft_token(token("replacement"), Some(session.id), false)
            .await
            .unwrap();
        assert_eq!(replaced.id, session.id);
        let mut other = token("different-profile");
        other.profile_id = Some(Uuid::new_v4());
        assert!(matches!(
            store
                .store_minecraft_token(other, Some(session.id), false)
                .await,
            Err(AuthError::MinecraftTokenProfileMismatch)
        ));
        let json = serde_json::to_string(&store).unwrap();
        assert!(!json.contains("replacement"));
        let mut restarted: CredentialsStore = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restarted.default_account().await.unwrap().unwrap().id,
            microsoft.id
        );
        assert!(restarted.get_account(session.id).is_none());
        store.remove_account(session.id).await.unwrap();
        assert_eq!(
            store.default_account().await.unwrap().unwrap().id,
            microsoft.id
        );
    }

    #[test]
    fn legacy_accounts_need_no_identity_rewrite() {
        let account = offline_account("Legacy".into());
        let mut json = serde_json::to_value(&account).unwrap();
        json.as_object_mut().unwrap().remove("profile_id");
        let restored: MinecraftAccount = serde_json::from_value(json).unwrap();
        assert_eq!(restored.id, account.id);
        assert_eq!(restored.game_id(), account.id);
    }
}
