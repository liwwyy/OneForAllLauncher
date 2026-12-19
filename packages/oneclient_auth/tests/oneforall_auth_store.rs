use oneclient_auth::{
    AccountKind, CredentialsStore, CustomAccountData, CustomServer, MinecraftAccount,
    offline_account,
};
use uuid::Uuid;

fn provider_account(authority: &str) -> MinecraftAccount {
    let mut account = offline_account("Fixture".into());
    account.kind = AccountKind::OneForAll;
    account.custom = Some(CustomAccountData {
        server: CustomServer::oneforall(authority).unwrap(),
        client_token: "fixture-client".into(),
    });
    account
}

#[tokio::test]
async fn mixed_accounts_share_auth_file_and_leave_beta_file_untouched() {
    let dir = std::env::temp_dir().join(format!("oneforall-auth-test-{}", Uuid::new_v4()));
    oneclient_common::paths::set_launcher_dir(dir.clone());
    let auth_path = dir.join("auth.json");
    let beta_path = dir.join("oneforall-auth.json");

    let mut store = CredentialsStore::default();
    let offline = store
        .add_offline_account_and_save("Existing".into())
        .await
        .unwrap();
    let mut elyby = offline_account("ElyFixture".into());
    elyby.kind = AccountKind::Elyby;
    elyby.elyby_client_id = Some("fixture-client".into());
    let elyby = store.commit_account(elyby).await.unwrap();
    let mut microsoft = offline_account("MicrosoftFixture".into());
    microsoft.kind = AccountKind::Microsoft;
    let microsoft = store.commit_account(microsoft).await.unwrap();
    let mut custom = provider_account("https://custom.example/authlib-injector");
    custom.kind = AccountKind::Custom;
    let custom = store.commit_account(custom).await.unwrap();

    let mut beta = provider_account("https://beta.example/authlib-injector");
    beta.profile_id = Some(beta.id);
    beta.id = Uuid::new_v4();
    let old_beta_store = serde_json::json!({
        "users": { (beta.id.to_string()): &beta },
        "default_user": beta.id,
    });
    polyio::write_json_atomic_private(&beta_path, &old_beta_store)
        .await
        .unwrap();
    let beta_bytes = std::fs::read(&beta_path).unwrap();

    let mut store = CredentialsStore::load().await.unwrap();
    assert_eq!(store.default_user, Some(offline.id));
    assert_eq!(store.users.len(), 4);
    assert!(!store.users.contains_key(&beta.id));

    let fixture = provider_account("https://one.example/authlib-injector");
    let first = store.commit_account(fixture.clone()).await.unwrap();
    let second = store
        .commit_account(provider_account("https://two.example/authlib-injector"))
        .await
        .unwrap();
    assert_eq!(first.game_id(), second.game_id());
    assert_ne!(first.id, first.game_id());
    assert_ne!(first.id, second.id);
    assert_eq!(store.commit_account(fixture).await.unwrap().id, first.id);
    store.set_default_user(Some(first.id)).await.unwrap();

    let saved: CredentialsStore =
        serde_json::from_slice(&std::fs::read(&auth_path).unwrap()).unwrap();
    assert_eq!(saved.users.len(), 6);
    assert_eq!(saved.default_user, Some(first.id));
    for account in [&offline, &elyby, &microsoft, &custom, &first, &second] {
        let restored = &saved.users[&account.id];
        assert_eq!(restored.kind, account.kind);
        assert_eq!(restored.game_id(), account.game_id());
        assert_eq!(restored.authlib_url(), account.authlib_url());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&auth_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let mut store = CredentialsStore::load().await.unwrap();
    assert_eq!(store.default_user, Some(first.id));
    store.mark_signed_out(first.id).await.unwrap();
    let mut store = CredentialsStore::load().await.unwrap();
    assert!(store.users[&first.id].signed_out);
    store.remove_account(first.id).await.unwrap();
    let mut store = CredentialsStore::load().await.unwrap();
    assert!(!store.users.contains_key(&first.id));
    assert!(
        store
            .default_user
            .is_some_and(|id| store.users.contains_key(&id))
    );
    store.set_default_user(Some(second.id)).await.unwrap();
    assert_eq!(
        CredentialsStore::load().await.unwrap().default_user,
        Some(second.id)
    );
    assert_eq!(std::fs::read(&beta_path).unwrap(), beta_bytes);

    let mut token = offline_account("TokenFixture".into());
    token.kind = AccountKind::MinecraftToken;
    token.access_token = "fixture-only-access-token".into();
    token.profile_id = Some(token.game_id());
    token.id = Uuid::new_v4();
    token.proxy = Some(
        oneclient_net::AccountProxy::new(
            oneclient_net::ProxyProtocol::Socks5,
            "fixture:secret@127.0.0.1:1080",
        )
        .unwrap(),
    );
    let token = store.commit_account(token).await.unwrap();
    store.set_default_user(Some(token.id)).await.unwrap();
    let restored = CredentialsStore::load().await.unwrap();
    let saved_token = restored.get_account(token.id).unwrap();
    assert!(saved_token.uses_mojang_session());
    assert_eq!(saved_token.game_id(), token.game_id());
    assert_eq!(saved_token.proxy, token.proxy);
    assert_eq!(restored.default_user, Some(token.id));
    std::fs::remove_dir_all(dir).unwrap();
}
