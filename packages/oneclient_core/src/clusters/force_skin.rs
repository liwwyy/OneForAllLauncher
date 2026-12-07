use oneclient_db::dao::cluster_flag::{self, ClusterFlag};

use crate::{LauncherResult, state::LauncherState};

pub async fn force_skin(state: &LauncherState, cluster_id: i64) -> LauncherResult<bool> {
    Ok(cluster_flag::is_set(&state.services.db, cluster_id, ClusterFlag::ForceSkin).await?)
}

pub async fn set_force_skin(
    state: &LauncherState,
    cluster_id: i64,
    enabled: bool,
) -> LauncherResult<()> {
    let db = &state.services.db;
    if enabled {
        cluster_flag::set(db, cluster_id, ClusterFlag::ForceSkin, None).await?;
    } else {
        cluster_flag::clear(db, cluster_id, ClusterFlag::ForceSkin).await?;
    }
    Ok(())
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn force_skin_is_off_by_default_and_only_applies_to_one_instance() {
        let state = crate::dev::ephemeral_state().await.unwrap();
        let mut ids = Vec::new();
        for name in ["First", "Second"] {
            let id: i64 = sqlx::query_scalar(
                "INSERT INTO clusters (name, folder_name, mc_version, stage)
                 VALUES (?, ?, '1.8.9', 3) RETURNING id",
            )
            .bind(name)
            .bind(name)
            .fetch_one(&state.services.db)
            .await
            .unwrap();
            ids.push(id);
        }

        assert!(!force_skin(&state, ids[0]).await.unwrap());
        set_force_skin(&state, ids[0], true).await.unwrap();
        assert!(force_skin(&state, ids[0]).await.unwrap());
        assert!(!force_skin(&state, ids[1]).await.unwrap());
        set_force_skin(&state, ids[0], false).await.unwrap();
        assert!(!force_skin(&state, ids[0]).await.unwrap());
    }
}
