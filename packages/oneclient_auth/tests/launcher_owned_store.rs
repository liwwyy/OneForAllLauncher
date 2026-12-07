use oneclient_auth::{AccountKind, AuthService, CredentialsStore, offline_account};
use oneclient_events::EventBus;
use oneclient_net::{NetConfig, RequestClient};
use uuid::Uuid;

#[tokio::test]
async fn running_launcher_does_not_adopt_an_external_account_file_change() {
    let dir = std::env::temp_dir().join(format!("oneforall-auth-test-{}", Uuid::new_v4()));
    oneclient_common::paths::set_launcher_dir(dir.clone());

    let mut provider = offline_account("ElyUser".into());
    provider.kind = AccountKind::Elyby;
    provider.elyby_client_id = Some("fixture".into());
    let mut store = CredentialsStore::default();
    store.commit_account(provider.clone()).await.unwrap();

    let (events, _receiver) = EventBus::channel();
    let net = RequestClient::new(NetConfig::default()).unwrap();
    let auth = AuthService::load(net, events).await.unwrap();

    let replacement = offline_account("GameUser".into());
    CredentialsStore::default()
        .commit_account(replacement.clone())
        .await
        .unwrap();

    assert!(auth.get_account(replacement.id).await.is_none());
    let selected = auth.default_account().await.unwrap().unwrap();
    assert_eq!(selected.id, provider.id);
    assert_eq!(selected.elyby_client_id, provider.elyby_client_id);
    std::fs::remove_dir_all(dir).unwrap();
}
