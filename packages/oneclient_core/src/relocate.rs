use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use oneclient_content::packages::store::{manifest, remove_entry};
use oneclient_db::DbPool;
use sqlx::Acquire;

use oneclient_common::paths;

use crate::LauncherState;
use crate::settings::data_dir;
use crate::settings::store::save_current_settings;
use crate::storage::{dir_size, format_bytes};

pub const IN_PROGRESS_MARKER: &str = ".oneclient_migrating";

static IN_PROGRESS: AtomicBool = AtomicBool::new(false);

#[must_use]
pub fn in_progress() -> bool {
    IN_PROGRESS.load(Ordering::SeqCst)
}

struct InProgress;

impl InProgress {
    fn begin() -> Result<Self, String> {
        IN_PROGRESS
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| "A folder move is already running.".to_string())?;
        Ok(Self)
    }
}

impl Drop for InProgress {
    fn drop(&mut self) {
        IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

const HEADROOM: f64 = 1.05;

const REPORT_EVERY: u64 = 32 * 1024 * 1024;

const CONFIG_NAMES: &[&str] = &[
    "settings.json",
    "settings.json.corrupt",
    "auth.json",
    "themes",
    "logs",
    "ipc.sock",
    paths::IPC_LOCK,
    // Keep legacy beta credentials out of shared game libraries.
    "oneforall-auth.json",
    "oneforall-settings.json",
    "oneforall-eos-agent-cache",
    "oneforall-last-agent.json",
    "local-skins",
    "auth-metadata",
    "private-settings",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RelocationPlan {
    pub from: PathBuf,
    pub to: PathBuf,
    pub bytes: u64,
    pub available: Option<u64>,
    pub warning: Option<String>,
}

/// A folder selection confirmed before restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryPlan {
    pub from: PathBuf,
    pub to: PathBuf,
    pub warning: Option<String>,
}

pub async fn plan_private(
    state: &LauncherState,
    parent: &Path,
    reset: bool,
) -> Result<LibraryPlan, String> {
    if let Some(reason) = busy_reason(state) {
        return Err(reason);
    }
    let from = paths::config_dir()
        .map_err(|err| err.to_string())?
        .to_path_buf();
    let to = if reset {
        paths::default_private_folder().map_err(|err| err.to_string())?
    } else {
        polyio::canonicalize(parent)
            .map_err(|err| err.to_string())?
            .join("OneForAllLauncher-settings")
    };
    let game = current_dir()?;
    let overlaps = |a: &Path, b: &Path| a.starts_with(b) || b.starts_with(a);
    if !to.to_str().is_some_and(|path| !path.contains(['\r', '\n'])) {
        return Err("Choose a folder with a valid Unicode path.".into());
    }
    let incompatible = to == from
        || from.starts_with(&to)
        || (!reset && (to.starts_with(&from) || overlaps(&to, &game)))
        || data_dir::oneclient_folder()
            .await
            .is_ok_and(|shared| overlaps(&to, &shared));
    if incompatible {
        return Err("Choose a different folder outside both launcher libraries.".into());
    }
    if to.exists() && (!reset || !to.join(".oneforall-private").is_file()) {
        return Err(
            "The private-folder destination already exists. Choose a different parent folder."
                .into(),
        );
    }
    let checked = data_dir::check_exact(to.parent().ok_or("Missing parent directory.")?).await?;
    Ok(LibraryPlan {
        from,
        to,
        warning: checked.warning,
    })
}

pub async fn move_private(state: &LauncherState, plan: &LibraryPlan) -> Result<(), String> {
    if let Some(reason) = busy_reason(state) {
        return Err(reason);
    }
    if paths::config_dir().map_err(|err| err.to_string())? != plan.from
        || paths::private_folder_pointer()
            .ok()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .is_some_and(|path| Path::new(&path) != plan.from)
    {
        return Err("The private folder changed. Restart before moving it again.".into());
    }
    let _moving = InProgress::begin()?;
    let game = current_dir()?;
    let mut settings = state.settings.read().clone();
    if settings.data_dir.is_none() {
        settings.data_dir = Some(game);
    }
    let parent = plan.to.parent().ok_or("Missing destination parent.")?;
    let path = plan
        .to
        .to_str()
        .ok_or("This folder path is not valid Unicode.")?;
    let pointer = paths::private_folder_pointer().map_err(|err| err.to_string())?;
    let id = uuid::Uuid::new_v4();
    let staging = parent.join(format!(".oneforall-settings-{id}"));
    let previous = parent.join(format!(".oneforall-settings-previous-{id}"));
    let from = plan.from.clone();
    let staged = staging.clone();
    let private_entries = CONFIG_NAMES
        .iter()
        .copied()
        .filter(|name| {
            !matches!(
                *name,
                "settings.json" | "ipc.sock" | paths::IPC_LOCK | "private-settings"
            )
        })
        .collect::<Vec<_>>();
    let mut bytes = 0_u64;
    for name in &private_entries {
        let path = from.join(name);
        if let Ok(metadata) = tokio::fs::symlink_metadata(&path).await {
            bytes = bytes.saturating_add(if metadata.is_dir() {
                dir_size(&path).await
            } else {
                metadata.len()
            });
        }
    }
    if data_dir::available_space(parent)
        .is_some_and(|available| (bytes as f64 * HEADROOM) as u64 > available)
    {
        return Err(
            "There is not enough free space to copy the accounts and settings folder.".into(),
        );
    }
    let copied = tokio::task::spawn_blocking(move || {
        use std::io;
        fn copy(source: &Path, dest: &Path) -> io::Result<()> {
            let metadata = std::fs::symlink_metadata(source)?;
            if metadata.is_dir() {
                std::fs::create_dir(dest)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o700))?;
                }
                for item in std::fs::read_dir(source)? {
                    let item = item?;
                    copy(&item.path(), &dest.join(item.file_name()))?;
                }
            } else if metadata.is_file() && std::fs::symlink_metadata(dest).is_err() {
                let copied = std::fs::copy(source, dest)?;
                if copied != metadata.len() {
                    return Err(io::Error::other(
                        "A private file changed during the copy. Try again.",
                    ));
                }
                polyio::set_owner_only(dest)?;
            } else {
                return Err(io::Error::other(
                    "The private folder contains a symbolic link or unsupported entry.",
                ));
            }
            Ok(())
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            std::fs::DirBuilder::new().mode(0o700).create(&staged)?;
            if staged.metadata()?.permissions().mode() & 0o077 != 0 {
                return Err(io::Error::other(
                    "The destination cannot protect saved sign-ins with owner-only permissions",
                ));
            }
        }
        #[cfg(windows)]
        {
            std::fs::create_dir(&staged)?;
            let who = std::process::Command::new("whoami")
                .args(["/user", "/fo", "csv", "/nh"])
                .output()?;
            let output = String::from_utf8_lossy(&who.stdout);
            let sid = output
                .trim()
                .rsplit(',')
                .next()
                .unwrap_or_default()
                .trim_matches('"');
            if !who.status.success()
                || !sid.starts_with("S-1-")
                || !sid
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'-' || b == b'S')
            {
                return Err(io::Error::other(
                    "Could not identify the owner of the private folder",
                ));
            }
            let grant = format!("*{sid}:(OI)(CI)F");
            let status = std::process::Command::new("icacls")
                .arg(&staged)
                .args(["/inheritance:r", "/grant:r", &grant])
                .output()?;
            if !status.status.success() {
                return Err(io::Error::other(
                    "The destination cannot protect saved sign-ins with a private access list",
                ));
            }
        }
        #[cfg(not(any(unix, windows)))]
        return Err(io::Error::other(
            "Private folder moves are unavailable on this platform",
        ));
        for name in private_entries {
            let source = from.join(name);
            if source.exists() {
                copy(&source, &staged.join(name))?;
            }
        }
        Ok::<_, io::Error>(())
    })
    .await
    .map_err(|err| err.to_string())?;
    if let Err(err) = copied {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(err.to_string());
    }
    polyio::write_json_atomic_private(staging.join(paths::SETTINGS_FILE), &settings)
        .await
        .map_err(|err| err.to_string())?;
    polyio::write_atomic(staging.join(".oneforall-private"), b"1")
        .await
        .map_err(|err| err.to_string())?;
    let replaced = plan.to.exists();
    if replaced {
        if !plan.to.join(".oneforall-private").is_file() {
            return Err("Destination changed since confirmation.".into());
        }
        tokio::fs::rename(&plan.to, &previous)
            .await
            .map_err(|err| err.to_string())?;
    }
    let installed = tokio::fs::rename(&staging, &plan.to).await;
    if let Err(err) = installed {
        if replaced {
            let _ = tokio::fs::rename(&previous, &plan.to).await;
        }
        return Err(err.to_string());
    }
    if let Err(err) = polyio::write_atomic(pointer, path.as_bytes()).await {
        if replaced && tokio::fs::rename(&plan.to, &staging).await.is_ok() {
            let _ = tokio::fs::rename(&previous, &plan.to).await;
        }
        return Err(err.to_string());
    }
    Ok(())
}

pub async fn plan_library(state: &LauncherState, to: &Path) -> Result<LibraryPlan, String> {
    let from = ready_to_move(state)?;
    if !to.is_absolute() {
        return Err("Choose an absolute game-library path.".to_string());
    }
    let to = polyio::canonicalize(to).unwrap_or_else(|_| to.to_path_buf());
    let from = polyio::canonicalize(&from).unwrap_or(from);
    if to == from {
        return Err("Your game data is already there.".to_string());
    }
    validate_library(&to).await?;
    let checked = data_dir::check_exact(&to).await?;
    Ok(LibraryPlan {
        from,
        to,
        warning: checked.warning,
    })
}

async fn validate_library(dir: &Path) -> Result<(), String> {
    let default = paths::default_game_folder()
        .ok()
        .map(|path| polyio::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    if let Ok(private) = paths::config_dir()
        && let private = polyio::canonicalize(private).unwrap_or_else(|_| private.to_path_buf())
        && (dir.starts_with(&private) || private.starts_with(dir))
        && default.as_deref() != Some(dir)
    {
        return Err(
            "The game library must be separate from the selected accounts and settings folder."
                .into(),
        );
    }
    if incomplete(dir) {
        return Err(
            "Finish the interrupted folder move before selecting this library.".to_string(),
        );
    }
    if dir.join(paths::DATABASE_FILE).is_file() && !data_dir::contains_launcher_library(dir).await?
    {
        return Err("That folder's database is not a compatible OneClient library.".to_string());
    }
    Ok(())
}

/// The caller quits after this succeeds. Paths and database handles change only
/// on restart, so the running launcher never mixes two libraries.
pub async fn use_library(state: &LauncherState, plan: &LibraryPlan) -> Result<(), String> {
    let current = ready_to_move(state)?;
    if polyio::canonicalize(&current).unwrap_or(current) != plan.from {
        return Err("The game folder changed since it was selected.".to_string());
    }
    let _moving = InProgress::begin()?;
    validate_library(&plan.to).await?;
    data_dir::check_exact(&plan.to).await?;
    let mut snapshot = state.settings.read().clone();
    snapshot.data_dir = Some(plan.to.clone());
    snapshot.reused_data_dir = true;
    // Selection is not a move: neither library becomes disposable leftovers.
    crate::settings::store::save_settings(&snapshot)
        .await
        .map_err(|error| error.to_string())?;
    let mut settings = state.settings.write();
    settings.data_dir = snapshot.data_dir;
    settings.reused_data_dir = true;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelocationOutcome {
    pub to: PathBuf,
    pub bytes: u64,
    pub skipped_links: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftovers {
    pub path: PathBuf,
    pub bytes: u64,
}

pub async fn plan(state: &LauncherState, picked: &Path) -> Result<RelocationPlan, String> {
    let from = ready_to_move(state)?;
    let picked = polyio::canonicalize(picked).unwrap_or_else(|_| picked.to_path_buf());
    let destination = data_dir::resolve(&picked).await?;
    let to = polyio::canonicalize(&destination).unwrap_or(destination);
    validate_library(&to).await?;
    let checked = data_dir::check_exact(&to).await?;
    weigh(state, from, checked, &config_owned_names(&to)).await
}

/// Older releases did not record the onboarding selection independently.
pub async fn remember_library_reset_folder(
    state: &LauncherState,
    picked: &Path,
) -> Result<(), String> {
    let destination = polyio::canonicalize(picked).map_err(|err| err.to_string())?;
    validate_library(&destination).await?;
    data_dir::check_exact(&destination).await?;
    let _moving = InProgress::begin()?;
    {
        let mut settings = state.settings.write();
        if settings.game_library_reset_dir.is_some() {
            return Ok(());
        }
        settings.game_library_reset_dir = Some(destination);
    }
    if let Err(error) = save_current_settings(&state.settings).await {
        state.settings.write().game_library_reset_dir = None;
        return Err(error.to_string());
    }
    Ok(())
}

pub async fn plan_default(state: &LauncherState) -> Result<RelocationPlan, String> {
    let from = ready_to_move(state)?;
    let home = state
        .settings
        .read()
        .game_library_reset_dir
        .clone()
        .ok_or("Choose a game library reset folder in the launcher first.")?;
    let home = polyio::canonicalize(&home).unwrap_or(home);

    if home == from {
        return Err("Your game data is already in the default folder.".to_string());
    }

    validate_library(&home).await?;
    let keep = config_owned_names(&home);
    let checked = data_dir::check_exact(&home).await?;

    weigh(state, from, checked, &keep).await
}

fn ready_to_move(state: &LauncherState) -> Result<PathBuf, String> {
    let from = current_dir()?;

    if let Some(reason) = busy_reason(state) {
        return Err(reason);
    }

    if let Some(reason) = restart_pending(state, &from) {
        return Err(reason);
    }

    Ok(from)
}

async fn weigh(
    state: &LauncherState,
    from: PathBuf,
    checked: data_dir::DataDirCheck,
    settled: &[OsString],
) -> Result<RelocationPlan, String> {
    let to = checked.path;

    let source = polyio::canonicalize(&from).unwrap_or_else(|_| from.clone());
    if to == source {
        return Err("Your game data is already there.".to_string());
    }

    if to.starts_with(&source) || source.starts_with(&to) {
        return Err(format!(
            "Pick a folder outside {} (one cannot hold the other).",
            from.display()
        ));
    }

    if incomplete(&to) {
        return Err(format!(
            "{} holds a move that was interrupted. Delete that folder and try again.",
            to.display()
        ));
    }

    if let Some(old) = leftover_path(state).await {
        return Err(format!(
            "Clear the old game library at {} before copying another library.",
            old.display()
        ));
    }

    if !data_dir::looks_empty(&to, settled).await {
        return Err(format!(
            "{} is not empty. Pick an empty folder.",
            to.display()
        ));
    }

    let bytes = collect(&from, &skipped_names()).await?.total;
    let destination = to.clone();
    let available = tokio::task::spawn_blocking(move || data_dir::available_space(&destination))
        .await
        .map_err(|err| err.to_string())?;

    if let Some(available) = available
        && (available as f64) < bytes as f64 * HEADROOM
    {
        return Err(format!(
            "{} needs {} and only {} is free there.",
            to.display(),
            format_bytes(bytes),
            format_bytes(available)
        ));
    }

    Ok(RelocationPlan {
        from,
        to,
        bytes,
        available,
        warning: checked.warning,
    })
}

/// `on_copied` is handed the bytes written and the total to write, throttled to
/// one call per [`REPORT_EVERY`] bytes plus a final one when the tree lands
#[tracing::instrument(skip(state, plan, on_copied), fields(from = %plan.from.display(), to = %plan.to.display()))]
pub async fn relocate(
    state: &LauncherState,
    plan: &RelocationPlan,
    mut on_copied: impl FnMut(u64, u64),
) -> Result<RelocationOutcome, String> {
    if let Some(reason) = busy_reason(state) {
        return Err(reason);
    }

    if plan.from != current_dir()? {
        return Err("The data folder changed since this move was planned.".to_string());
    }

    if let Some(reason) = restart_pending(state, &plan.from) {
        return Err(reason);
    }

    let _in_progress = InProgress::begin()?;
    let resolved = polyio::canonicalize(&plan.to).unwrap_or_else(|_| plan.to.clone());
    validate_library(&resolved).await?;
    if resolved != plan.to {
        return Err("The destination changed. Choose the folder again.".into());
    }
    let checked = data_dir::check_exact(&plan.to).await?;
    if checked.path != plan.to
        || incomplete(&plan.to)
        || !data_dir::looks_empty(&plan.to, &config_owned_names(&plan.to)).await
    {
        return Err("The destination changed. Choose an empty folder and try again.".into());
    }

    let reused = preserve_source(state, &plan.from).await;
    if !reused {
        drop_materialized_content(state).await;
    }

    let skip = skipped_names();
    let found = collect(&plan.from, &skip).await?;

    polyio::create_dir_all(&plan.to)
        .await
        .map_err(|err| format!("Couldn't create {}: {err}", plan.to.display()))?;

    let marker = plan.to.join(IN_PROGRESS_MARKER);
    tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .await
        .map_err(|err| format!("Couldn't write to {}: {err}", plan.to.display()))?;

    let copied = match write_everything(state, plan, &found, &mut on_copied).await {
        Ok(copied) => copied,
        Err(err) => {
            abandon(&plan.to).await;
            return Err(err);
        }
    };

    polyio::remove_file(&marker)
        .await
        .map_err(|err| format!("Couldn't finish the move at {}: {err}", plan.to.display()))?;

    if let Err(err) = commit(state, &plan.from, &plan.to, reused).await {
        discard_unclaimed(&plan.to).await;
        return Err(err);
    }

    tracing::info!(
        bytes = copied,
        path = %plan.to.display(),
        "the game data moved; a restart picks up the new folder"
    );

    Ok(RelocationOutcome {
        to: plan.to.clone(),
        bytes: copied,
        skipped_links: found.links.len(),
    })
}

pub async fn leftovers(state: &LauncherState) -> Option<Leftovers> {
    let path = leftover_path(state).await?;
    Some(Leftovers {
        bytes: dir_size(&path).await,
        path,
    })
}

async fn leftover_path(state: &LauncherState) -> Option<PathBuf> {
    let path = state.settings.read().previous_data_dir.clone()?;
    if current_dir().is_ok_and(|current| current == path) {
        return None;
    }
    polyio::try_exists(&path)
        .await
        .unwrap_or(false)
        .then_some(path)
}

#[tracing::instrument(skip(state))]
pub async fn discard_leftovers(state: &LauncherState) -> Result<u64, String> {
    let Some(old) = state.settings.read().previous_data_dir.clone() else {
        return Ok(0);
    };

    let current = current_dir()?;
    if old == current {
        return Err("That is the folder you are using now.".to_string());
    }

    let freed = dir_size(&old).await;
    let keep = config_owned_names(&old);

    if keep.is_empty() {
        polyio::remove_dir_all(&old)
            .await
            .map_err(|err| format!("Couldn't remove {}: {err}", old.display()))?;
    } else {
        remove_children_except(&old, &keep).await?;
    }

    {
        let mut settings = state.settings.write();
        settings.previous_data_dir = None;
    }

    save_current_settings(&state.settings)
        .await
        .map_err(|err| format!("Couldn't save your settings: {err}"))?;

    Ok(freed)
}

#[must_use]
pub fn incomplete(dir: &Path) -> bool {
    dir.join(IN_PROGRESS_MARKER).exists()
}

pub async fn adopt_legacy_dir() -> Result<Option<PathBuf>, String> {
    if paths::private_folder_pointer().is_ok_and(|path| path.exists()) {
        return Ok(None);
    }
    let (Some(from), Ok(to)) = (paths::legacy_dir(), paths::standard_dir()) else {
        return Ok(None);
    };

    let Ok(raw) = polyio::read(from.join(paths::SETTINGS_FILE)).await else {
        return Ok(None);
    };

    let chosen_folder = serde_json::from_slice::<serde_json::Value>(&raw)
        .map_or(true, |settings| !settings["data_dir"].is_null());
    if chosen_folder {
        return Ok(None);
    }

    #[cfg(unix)]
    if std::os::unix::net::UnixStream::connect(from.join("ipc.sock")).is_ok() {
        return Ok(None);
    }

    let old = polyio::canonicalize(&from).unwrap_or_else(|_| from.clone());

    if let Some(parent) = to.parent() {
        polyio::create_dir_all(parent)
            .await
            .map_err(|err| format!("Couldn't create {}: {err}", parent.display()))?;
    }
    polyio::remove_dir(&to).await.ok();

    polyio::rename(&from, &to).await.map_err(|err| {
        format!(
            "Couldn't move {} to {}, staying on the old folder: {err}",
            from.display(),
            to.display()
        )
    })?;

    let database = to.join(paths::DATABASE_FILE);
    if database.is_file()
        && let Err(err) = rewrite_java_paths(&database, &from, &to).await
    {
        return match polyio::rename(&to, &from).await {
            Ok(()) => Err(format!("{err} Staying on {}.", from.display())),
            Err(back) => Err(format!(
                "{err} Moving {} back failed too: {back}",
                to.display()
            )),
        };
    }

    for dir in from.ancestors().skip(1).take(2) {
        if polyio::remove_dir(dir).await.is_err() {
            break;
        }
    }

    let new = polyio::canonicalize(&to).unwrap_or_else(|_| to.clone());
    repoint_links(&new, &old, &from).await.map_err(|err| {
        format!(
            "Moved to {} but a link could not be repointed: {err}",
            to.display()
        )
    })?;

    Ok(Some(from))
}

async fn repoint_links(root: &Path, old: &Path, raw_old: &Path) -> Result<(), polyio::IOError> {
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let mut entries = polyio::read_dir(&dir).await?;

        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            let Ok(kind) = entry.file_type().await else {
                continue;
            };

            if kind.is_dir() {
                stack.push(path);
                continue;
            }

            if !kind.is_symlink() {
                continue;
            }

            let Ok(target) = polyio::read_link(&path).await else {
                continue;
            };
            let Ok(rest) = target
                .strip_prefix(old)
                .or_else(|_| target.strip_prefix(raw_old))
            else {
                continue;
            };

            let target = root.join(rest);
            if target.is_dir() {
                polyio::remove_symlink_dir(&path).await?;
                polyio::symlink_dir(&target, &path).await?;
            } else {
                polyio::remove_file(&path).await?;
                polyio::symlink_file(&target, &path).await?;
            }
        }
    }

    Ok(())
}

fn current_dir() -> Result<PathBuf, String> {
    paths::data_dir()
        .map(Path::to_path_buf)
        .map_err(|err| format!("Couldn't work out where your game data lives: {err}"))
}

pub fn restart_pending(state: &LauncherState, current: &Path) -> Option<String> {
    let settled = state.settings.read().data_dir.clone()?;

    (settled != current).then(|| {
        format!(
            "A move to {} is already waiting. Restart OneClient to finish it.",
            settled.display()
        )
    })
}

fn busy_reason(state: &LauncherState) -> Option<String> {
    if state.games.any_syncing() {
        return Some("Wait for the sync from the shared folder to finish first.".to_string());
    }

    if crate::busy::any_cluster_writing()
        || !crate::busy::modpack_job_idle()
        || crate::busy::import_running()
    {
        return Some("Wait for the running install or import to finish first.".to_string());
    }

    let active = state.games.active_ids().len();
    if active == 0 {
        return None;
    }

    Some(format!(
        "Close Minecraft first. {active} instance{} still open.",
        if active == 1 { " is" } else { "s are" }
    ))
}

fn skipped_names() -> Vec<OsString> {
    let mut names = database_names();
    // A shared upstream root can contain its private configuration too. Moving
    // game files must not copy either launcher's accounts/settings into a library.
    names.extend(CONFIG_NAMES.iter().map(OsString::from));
    names
}

fn database_names() -> Vec<OsString> {
    let Ok(db) = paths::database_file() else {
        return Vec::new();
    };
    let Some(name) = db.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };

    ["", "-wal", "-shm", "-journal"]
        .iter()
        .map(|suffix| OsString::from(format!("{name}{suffix}")))
        .collect()
}

fn config_owned_names(dir: &Path) -> Vec<OsString> {
    if paths::config_dir().is_ok_and(|config| config == dir)
        || paths::default_game_folder().is_ok_and(|default| default == dir)
    {
        CONFIG_NAMES.iter().map(OsString::from).collect()
    } else {
        Vec::new()
    }
}

async fn drop_materialized_content(state: &LauncherState) {
    let mut dirs = Vec::new();
    let mut shared_dirs: Vec<_> = paths::shared_minecraft_dir().into_iter().collect();

    match state.clusters.list_shared_groups().await {
        Ok(groups) => shared_dirs.extend(
            groups
                .iter()
                .filter_map(|group| paths::shared_group_dir(Some(group)).ok()),
        ),
        Err(err) => tracing::warn!(%err, "could not list the custom shared folders"),
    }

    match state.clusters.list().await {
        Ok(clusters) => {
            for cluster in &clusters {
                if let Ok(dir) = cluster.dir() {
                    dirs.push((dir, manifest::MODS_MANIFEST_NAME));
                }

                if cluster.uses_dedicated_dir()
                    && let Ok(dir) = cluster.game_dir()
                {
                    {
                        let _manifest = manifest::lock().await;
                        crate::game::unlink_shared_packs(&dir).await;
                    }
                    dirs.push((dir, manifest::MANIFEST_NAME));
                }
            }
        }
        Err(err) => {
            tracing::warn!(%err, "could not list clusters; only clearing the shared folder")
        }
    }

    for shared in &shared_dirs {
        dirs.push((shared.clone(), manifest::MANIFEST_NAME));
        dirs.push((shared.clone(), manifest::GLOBAL_MANIFEST_NAME));
    }

    for (dir, manifest_name) in dirs {
        let Some(loaded) = manifest::load(&dir, manifest_name).await else {
            continue;
        };

        for entry in &loaded.entries {
            let mut path = dir.clone();
            path.extend(entry.path.split('/'));

            if let Err(err) = remove_entry(&path).await {
                tracing::warn!(path = %path.display(), %err, "could not clear linked package");
            }
        }

        manifest::clear(&dir, manifest_name).await;
    }

    for shared in &shared_dirs {
        crate::game::unlink_cluster_logs(shared).await;
    }
}

#[derive(Debug, Default)]
struct Found {
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, u64)>,
    links: Vec<PathBuf>,
    total: u64,
}

async fn collect(root: &Path, skip_top: &[OsString]) -> Result<Found, String> {
    let mut found = Found::default();
    let mut stack = vec![(root.to_path_buf(), true)];

    while let Some((dir, is_top)) = stack.pop() {
        let mut entries = match polyio::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(err) => {
                return Err(format!("Couldn't read {}: {err}", dir.display()));
            }
        };

        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            let name = entry.file_name();

            if is_top && skip_top.contains(&name) {
                continue;
            }

            let Ok(file_type) = entry.file_type().await else {
                continue;
            };

            let Ok(relative) = path.strip_prefix(root).map(Path::to_path_buf) else {
                continue;
            };

            if file_type.is_symlink() {
                found.links.push(relative);
                continue;
            }

            if file_type.is_dir() {
                found.dirs.push(relative);
                stack.push((path, false));
            } else if file_type.is_file() {
                if let Ok(meta) = entry.metadata().await {
                    found.total += meta.len();
                    found.files.push((relative, meta.len()));
                }
            } else {
                tracing::debug!(
                    path = %relative.display(),
                    "leaving a socket or pipe behind"
                );
            }
        }
    }

    Ok(found)
}

async fn copy_tree(
    from: &Path,
    to: &Path,
    found: &Found,
    on_copied: &mut impl FnMut(u64, u64),
) -> Result<u64, String> {
    for relative in &found.dirs {
        let dir = to.join(relative);
        polyio::create_dir_all(&dir)
            .await
            .map_err(|err| format!("Couldn't create {}: {err}", dir.display()))?;
    }

    for link in &found.links {
        tracing::warn!(path = %link.display(), "leaving a link behind; it points outside our tree");
    }

    let mut copied = 0u64;
    let mut reported = 0u64;

    for (relative, size) in &found.files {
        let src = from.join(relative);
        let dest = to.join(relative);

        if let Some(parent) = dest.parent() {
            polyio::create_dir_all(parent).await.ok();
        }

        let written = polyio::copy(&src, &dest)
            .await
            .map_err(|err| format!("Couldn't copy {}: {err}", relative.display()))?;

        if written != *size {
            return Err(format!(
                "{} arrived short. Nothing was removed from the old folder.",
                relative.display()
            ));
        }

        copied += written;

        if copied - reported >= REPORT_EVERY {
            reported = copied;
            on_copied(copied, found.total);
        }
    }

    on_copied(copied, found.total.max(copied));
    Ok(copied)
}

async fn write_everything(
    state: &LauncherState,
    plan: &RelocationPlan,
    found: &Found,
    on_copied: &mut impl FnMut(u64, u64),
) -> Result<u64, String> {
    let copied = copy_tree(&plan.from, &plan.to, found, on_copied).await?;

    if copied != found.total {
        return Err(format!(
            "Only {} of {} arrived at {}.",
            format_bytes(copied),
            format_bytes(found.total),
            plan.to.display()
        ));
    }

    let database = snapshot_database(&state.services.db, &plan.to).await?;

    let rewritten = rewrite_java_paths(&database, &plan.from, &plan.to).await?;
    if rewritten > 0 {
        tracing::info!(
            rows = rewritten,
            "repointed Java runtimes at the new folder"
        );
    }

    Ok(copied)
}

async fn snapshot_database(pool: &DbPool, to: &Path) -> Result<PathBuf, String> {
    let Ok(name) = paths::database_file() else {
        return Err("Couldn't work out where the database lives.".to_string());
    };
    let Some(name) = name.file_name() else {
        return Err("Couldn't work out what the database is called.".to_string());
    };

    let target = to.join(name);

    sqlx::query("VACUUM INTO ?")
        .bind(target.to_string_lossy().as_ref())
        .execute(pool)
        .await
        .map_err(|err| format!("Couldn't copy the database to {}: {err}", target.display()))?;

    Ok(target)
}

async fn rewrite_java_paths(database: &Path, from: &Path, to: &Path) -> Result<u64, String> {
    let old = java_root(from);
    let new = java_root(to);

    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(database)
        .create_if_missing(false)
        .foreign_keys(false);

    let mut conn = <sqlx::SqliteConnection as sqlx::Connection>::connect_with(&options)
        .await
        .map_err(|err| format!("Couldn't open the copied database: {err}"))?;

    let result = swap_java_prefix(&mut conn, &old, &new).await;

    if let Err(err) = sqlx::Connection::close(conn).await {
        tracing::warn!(%err, "failed to close the copied database cleanly");
    }

    result
}

fn java_root(dir: &Path) -> String {
    dir.join("metadata")
        .join("java")
        .to_string_lossy()
        .into_owned()
}

async fn swap_java_prefix(
    conn: &mut sqlx::SqliteConnection,
    old: &str,
    new: &str,
) -> Result<u64, String> {
    let len = i64::try_from(old.chars().count()).unwrap_or(i64::MAX);

    let mut tx = conn
        .begin()
        .await
        .map_err(|err| format!("Couldn't start a database transaction: {err}"))?;

    let profiles = sqlx::query(
        "UPDATE setting_profiles
            SET java_path = ? || substr(java_path, ?)
          WHERE java_path IS NOT NULL AND substr(java_path, 1, ?) = ?",
    )
    .bind(new)
    .bind(len + 1)
    .bind(len)
    .bind(old)
    .execute(&mut *tx)
    .await
    .map_err(|err| format!("Couldn't update your Java settings: {err}"))?;

    let runtimes = sqlx::query(
        "UPDATE java_versions
            SET absolute_path = ? || substr(absolute_path, ?)
          WHERE substr(absolute_path, 1, ?) = ?",
    )
    .bind(new)
    .bind(len + 1)
    .bind(len)
    .bind(old)
    .execute(&mut *tx)
    .await
    .map_err(|err| format!("Couldn't update your Java runtimes: {err}"))?;

    let orphans: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM setting_profiles p
          WHERE p.java_path IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM java_versions j WHERE j.absolute_path = p.java_path)",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| format!("Couldn't check your Java settings: {err}"))?;

    if orphans > 0 {
        tx.rollback().await.ok();
        return Err(format!(
            "{orphans} of your profiles would lose their Java runtime. Nothing was changed."
        ));
    }

    tx.commit()
        .await
        .map_err(|err| format!("Couldn't save the database changes: {err}"))?;

    Ok(profiles.rows_affected() + runtimes.rows_affected())
}

async fn preserve_source(state: &LauncherState, from: &Path) -> bool {
    if state.settings.read().reused_data_dir {
        return true;
    }
    // Also protect selections saved before the shared-library flag existed.
    for upstream in [
        paths::oneclient_default_dir().ok(),
        data_dir::oneclient_folder().await.ok(),
    ]
    .into_iter()
    .flatten()
    {
        if polyio::canonicalize(&upstream).unwrap_or(upstream)
            == polyio::canonicalize(from).unwrap_or_else(|_| from.to_path_buf())
        {
            return true;
        }
    }
    false
}

async fn commit(state: &LauncherState, from: &Path, to: &Path, reused: bool) -> Result<(), String> {
    {
        let mut settings = state.settings.write();
        settings.data_dir = Some(to.to_path_buf());
        settings.previous_data_dir = move_leftovers(from, reused);
        settings.reused_data_dir = false;
    }

    save_current_settings(&state.settings)
        .await
        .map_err(|err| format!("Everything was copied but your settings could not be saved: {err}"))
}

fn move_leftovers(from: &Path, reused: bool) -> Option<PathBuf> {
    (!reused).then(|| from.to_path_buf())
}

async fn abandon(to: &Path) {
    if !incomplete(to) {
        tracing::error!(
            path = %to.display(),
            "leaving the destination alone; it is not carrying our marker"
        );
        return;
    }

    discard_unclaimed(to).await;
}

async fn discard_unclaimed(to: &Path) {
    let keep = config_owned_names(to);
    if !keep.is_empty() {
        if let Err(err) = remove_children_except(to, &keep).await {
            tracing::error!(path = %to.display(), %err, "could not clear the abandoned game files");
        }
        return;
    }
    match polyio::remove_dir_all(to).await {
        Ok(()) => tracing::info!(path = %to.display(), "cleared the abandoned folder"),
        Err(err) => tracing::error!(
            path = %to.display(),
            %err,
            "could not clear the abandoned folder; delete it before trying again"
        ),
    }
}

async fn remove_children_except(dir: &Path, keep: &[OsString]) -> Result<(), String> {
    let mut entries = polyio::read_dir(dir)
        .await
        .map_err(|err| format!("Couldn't read {}: {err}", dir.display()))?;

    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        if keep.contains(&name) {
            continue;
        }

        let path = entry.path();
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };

        let removed = if file_type.is_dir() {
            polyio::remove_dir_all(&path).await
        } else {
            polyio::remove_file(&path).await
        };

        if let Err(err) = removed {
            tracing::warn!(path = %path.display(), %err, "could not remove leftover");
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reused_libraries_never_become_removable_move_leftovers() {
        let source = Path::new("shared-library");
        assert_eq!(move_leftovers(source, true), None);
        assert_eq!(move_leftovers(source, false), Some(source.to_path_buf()));
        for name in CONFIG_NAMES {
            assert!(skipped_names().contains(&OsString::from(name)));
        }
    }

    #[tokio::test]
    async fn a_shared_folder_nobody_uses_forgets_its_links_too() {
        let state = crate::dev::ephemeral_state().await.unwrap();
        let group = state.clusters.create_shared_group("Emptied").await.unwrap();
        let dir = paths::shared_group_dir(Some(&group)).unwrap();
        let pack = dir.join("resourcepacks").join("pack.zip");
        polyio::create_dir_all(pack.parent().unwrap())
            .await
            .unwrap();
        polyio::write(&pack, b"pack".as_slice()).await.unwrap();
        manifest::save(
            &dir,
            manifest::GLOBAL_MANIFEST_NAME,
            &manifest::MaterializedManifest::new(
                1,
                vec![manifest::ManifestEntry {
                    path: "resourcepacks/pack.zip".to_string(),
                    hash: "abc".to_string(),
                    stamp: None,
                }],
            ),
        )
        .await;

        drop_materialized_content(&state).await;

        assert!(!pack.exists());
        assert!(
            manifest::load(&dir, manifest::GLOBAL_MANIFEST_NAME)
                .await
                .is_none()
        );
    }

    #[test]
    fn the_write_ahead_sidecars_are_never_copied_by_hand() {
        let names = database_names();

        assert!(
            names.iter().any(|name| name == "user_data.db-wal"),
            "a copy that took the database but not its log would arrive stale"
        );
        assert!(names.iter().any(|name| name == "user_data.db-shm"));
    }

    #[test]
    fn a_folder_that_is_not_the_config_folder_gives_nothing_up() {
        let names = config_owned_names(Path::new("D:").join("OneClient").as_path());

        assert!(
            names.is_empty(),
            "settings only stay behind when the source folder is the one holding them"
        );
    }

    #[tokio::test]
    async fn the_walk_skips_what_it_is_told_to_and_counts_the_rest() {
        let root = polyio::testing::ScratchDir::new("relocate_collect");
        let dir = root.path();
        polyio::create_dir_all(dir.join("metadata")).await.unwrap();

        polyio::write(dir.join("user_data.db"), b"skipped".as_slice())
            .await
            .unwrap();
        polyio::write(dir.join("metadata").join("kept.bin"), b"1234".as_slice())
            .await
            .unwrap();

        let found = collect(dir, &[OsString::from("user_data.db")])
            .await
            .unwrap();

        assert_eq!(found.total, 4, "only the file we did not skip counts");
        assert_eq!(found.files.len(), 1);
        assert_eq!(
            found.dirs.len(),
            1,
            "the folder itself still has to be made"
        );

        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_socket_is_walked_past_rather_than_queued_for_copying() {
        let root = polyio::testing::ScratchDir::new("relocate_socket");
        let dir = root.path();

        let socket = std::os::unix::net::UnixListener::bind(dir.join("ipc.sock")).unwrap();
        polyio::write(dir.join("kept.bin"), vec![0u8; 100])
            .await
            .unwrap();

        let found = collect(dir, &[]).await.unwrap();

        assert_eq!(
            found.files.len(),
            1,
            "a socket cannot be copied, so it must never reach the copy list"
        );
        assert_eq!(found.total, 100, "nor count towards what has to fit");

        drop(socket);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn a_folder_kept_out_of_the_copy_is_kept_out_of_the_total_too() {
        let root = polyio::testing::ScratchDir::new("relocate_skip_dir");
        let dir = root.path();
        polyio::create_dir_all(dir.join("logs")).await.unwrap();

        polyio::write(dir.join("logs").join("latest.log"), vec![0u8; 900])
            .await
            .unwrap();
        polyio::write(dir.join("kept.bin"), vec![0u8; 100])
            .await
            .unwrap();

        let found = collect(dir, &[OsString::from("logs")]).await.unwrap();

        assert_eq!(found.total, 100, "the skipped folder is not counted");
        assert!(
            found.dirs.is_empty(),
            "nor is it recreated at the destination"
        );

        std::fs::remove_dir_all(dir).ok();
    }
}
