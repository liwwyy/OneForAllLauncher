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
async fn oneforall_uses_a_separate_private_file_and_preserves_stable_accounts() {
    let dir = std::env::temp_dir().join(format!("oneforall-auth-test-{}", Uuid::new_v4()));
    oneclient_common::paths::set_launcher_dir(dir.clone());
    let stable_path = dir.join("auth.json");
    let provider_path = dir.join("oneforall-auth.json");

    let mut store = CredentialsStore::default();
    let stable = store
        .add_offline_account_and_save("Stable".into())
        .await
        .unwrap();
    let stable_bytes = std::fs::read(&stable_path).unwrap();
    let fixture = provider_account("https://one.example/authlib-injector");
    let first = store.commit_account(fixture.clone()).await.unwrap();
    let second = store
        .commit_account(provider_account("https://two.example/authlib-injector"))
        .await
        .unwrap();
    assert_eq!(first.game_id(), second.game_id());
    assert_ne!(first.id, second.id);
    assert_ne!(first.id, first.game_id());
    let existing = store.commit_account(fixture).await.unwrap();
    assert_eq!(existing.id, first.id);
    store.set_default_user(Some(first.id)).await.unwrap();
    assert_eq!(std::fs::read(&stable_path).unwrap(), stable_bytes);

    let mut stable_copy: CredentialsStore = serde_json::from_slice(&stable_bytes).unwrap();
    assert_eq!(stable_copy.default_user, Some(stable.id));
    assert_eq!(stable_copy.users.len(), 1);
    let ordinary = stable_copy.add_offline_account("Ordinary".into()).unwrap();
    std::fs::write(&stable_path, serde_json::to_vec(&stable_copy).unwrap()).unwrap();
    let store = CredentialsStore::load().await.unwrap();
    assert_eq!(store.default_user, Some(first.id));
    assert_eq!(store.users.len(), 4);
    assert!(store.users.contains_key(&ordinary.id));
    let stored: CredentialsStore =
        serde_json::from_slice(&std::fs::read(&provider_path).unwrap()).unwrap();
    assert_eq!(stored.users.len(), 2);
    assert!(stored.users.values().all(MinecraftAccount::is_oneforall));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&provider_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    // An unreadable stable file must not be replaced by a provider-only edit.
    let malformed = b"partial stable file";
    std::fs::write(&stable_path, malformed).unwrap();
    let mut store = CredentialsStore::load().await.unwrap();
    store.set_default_user(Some(second.id)).await.unwrap();
    store.mark_signed_out(second.id).await.unwrap();
    store.remove_account(second.id).await.unwrap();
    store.remove_account(first.id).await.unwrap();
    assert_eq!(std::fs::read(&stable_path).unwrap(), malformed);
    assert!(CredentialsStore::load().await.unwrap().users.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}
