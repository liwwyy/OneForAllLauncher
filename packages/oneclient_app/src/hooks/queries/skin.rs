use bytes::Bytes;
use freya::prelude::*;
use freya::query::{Query, QueryCapability, use_query};
use uuid::Uuid;

use crate::AppAssets;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct OneForAllSkinQuery;

impl QueryCapability for OneForAllSkinQuery {
    type Keys = Uuid;
    type Ok = Option<(Bytes, bool)>;
    type Err = String;

    async fn run(&self, account: &Uuid) -> Result<Self::Ok, Self::Err> {
        let state = crate::launcher::state().map_err(|error| error.to_string())?;
        let account = *account;
        crate::launcher::off_ui(async move {
            oneclient_core::oneforall_appearance::preview_skin(&state, account).await
        })
        .await
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct MinecraftTokenSkinQuery;
impl QueryCapability for MinecraftTokenSkinQuery {
    type Keys = Uuid;
    type Ok = Option<(Bytes, bool)>;
    type Err = String;
    async fn run(&self, id: &Uuid) -> Result<Self::Ok, Self::Err> {
        let state = crate::launcher::state().map_err(|e| e.to_string())?;
        let id = *id;
        crate::launcher::off_ui(async move {
            let account = state
                .auth
                .account_for_launch(id)
                .await
                .map_err(|e| e.to_string())?;
            if !account.is_minecraft_token() || account.access_token.is_empty() {
                return Ok(None);
            }
            let input = oneclient_auth::MinecraftTokenInput {
                access_token: account.access_token.clone(),
                uuid: Some(account.game_id()),
                ..Default::default()
            };
            let preview = state
                .auth
                .preview_minecraft_token(&input, account.proxy.as_ref())
                .await
                .map_err(|e| e.to_string())?;
            Ok(preview.skin.map(|bytes| (Bytes::from(bytes), preview.slim)))
        })
        .await
    }
}

pub fn use_player_skin(uuid: String) -> (Bytes, bool) {
    use_player_skin_when(uuid, true)
}

pub fn use_player_skin_when(uuid: String, enabled: bool) -> (Bytes, bool) {
    let local = uuid
        .strip_prefix("offline:")
        .and_then(|id| uuid::Uuid::parse_str(id).ok());
    let oneforall = uuid
        .strip_prefix("oneforall:")
        .and_then(|id| Uuid::parse_str(id).ok());
    let local_skin = super::local_skin::use_local_skin(if enabled { local } else { None });
    let oneforall_skin = use_query(Query::new(
        oneforall.filter(|_| enabled),
        OneForAllSkinQuery,
    ));
    let token = uuid
        .strip_prefix("minecraft-token:")
        .and_then(|id| Uuid::parse_str(id).ok());
    let token_skin = use_query(Query::new(
        token.filter(|_| enabled),
        MinecraftTokenSkinQuery,
    ));
    let remote_profile = enabled && local.is_none() && oneforall.is_none() && token.is_none();
    let profile = super::use_player_profile_when(uuid.clone(), None::<String>, remote_profile);

    let (skin_url, is_slim) = if remote_profile {
        crate::hooks::settled_or_loading(&profile)
            .map_or((None, false), |profile| (profile.skin_url, profile.is_slim))
    } else {
        (None, false)
    };

    let skin_query = super::use_cached_image(skin_url.clone(), 256);

    let steve = use_memo(|| AppAssets::get_bytes("steve.png").unwrap_or_default());
    let alex = use_memo(|| AppAssets::get_bytes("alex.png").unwrap_or_default());

    if enabled
        && local.is_some()
        && let Some(Some(skin)) = crate::hooks::settled_or_loading(&local_skin)
    {
        return skin;
    }
    if enabled
        && oneforall.is_some()
        && let Some(Some(skin)) = crate::hooks::settled_or_loading(&oneforall_skin)
    {
        return skin;
    }

    if enabled
        && token.is_some()
        && let Some(Some(skin)) = crate::hooks::settled_or_loading(&token_skin)
    {
        return skin;
    }
    let default_slim = (java_string_hash(&uuid) & 1) == 1;

    match crate::hooks::loaded_image(skin_url.as_deref(), &skin_query) {
        Some((_, bytes)) => (bytes, is_slim),
        None if default_slim => (alex.read().clone(), true),
        None => (steve.read().clone(), false),
    }
}

fn java_string_hash(s: &str) -> i32 {
    let mut h: i32 = 0;
    for c in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(c as i32);
    }
    h
}
