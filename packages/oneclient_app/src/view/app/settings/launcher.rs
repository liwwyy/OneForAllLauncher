use std::path::{Path, PathBuf};

use freya::prelude::*;
use freya::router::RouterContext;
use oneclient_core::relocate::{LibraryPlan, RelocationPlan};
use oneclient_core::settings::{LaunchBehaviour, LauncherSettings, data_dir};
use oneclient_core::storage::format_bytes;

use super::{resettable, section_header, settings_page, settings_row};
use crate::Route;
use crate::components::{
    Button, Dropdown, Icon, IconType, OverlayPopup, onedrive_warning, open_folder_button, toggle,
};
use crate::hooks::{
    Actions, DiscardLeftoversKeys, mutation_error, mutation_is_running, try_leftovers,
    use_cloud_sync, use_discard_leftovers, use_dispatch, use_launcher, use_leftovers,
    use_settings_snapshot,
};
use crate::i18n::{t, tf};
use crate::layout::SearchItem;
use crate::theme::{colors, rounded, text_size};
use crate::ui::{border_all_color, note, path_block};

#[derive(PartialEq)]
pub struct SettingsLauncher;

impl Component for SettingsLauncher {
    fn render(&self) -> impl IntoElement {
        let settings = use_settings_snapshot().settings;
        let defaults = LauncherSettings::default();
        let dispatch = use_dispatch();

        let automatic_updates = use_state({
            let v = settings.auto_update;
            move || v
        });

        let discord_rpc = use_state({
            let v = settings.discord_enabled;
            move || v
        });

        let crash_reporting = use_state({
            let v = settings.crash_reporting;
            move || v
        });

        let start_maximized = use_state({
            let v = settings.start_maximized;
            move || v
        });

        let run_in_background = use_state({
            let v = settings.run_in_background;
            move || v
        });

        let show_tray_icon = use_state({
            let v = settings.show_tray_icon;
            move || v
        });

        let launch_behaviour = use_state({
            let v = settings.launch_behaviour;
            move || v
        });

        let open_game_log = use_state({
            let v = settings.open_game_log_on_launch;
            move || v
        });

        let synced_any = !use_cloud_sync().statuses.is_empty();
        let cloud_sync = use_state({
            let v = settings.cloud_sync.unwrap_or(synced_any);
            move || v
        });

        let mut cloud_first = use_state(|| true);
        let cloud_dispatch = dispatch.clone();
        use_side_effect(move || {
            let on = *cloud_sync.read();
            if *cloud_first.peek() {
                cloud_first.set(false);
                return;
            }
            cloud_dispatch.edit_settings(|next| next.cloud_sync = Some(on));
            if on {
                cloud_dispatch.sync_everything_now();
            }
        });

        let mut first = use_state(|| true);
        use_side_effect(move || {
            let automatic = *automatic_updates.read();
            let discord = *discord_rpc.read();
            let crash = *crash_reporting.read();
            let maximized = *start_maximized.read();
            let background = *run_in_background.read();
            let tray = *show_tray_icon.read();
            let behaviour = *launch_behaviour.read();
            let game_log = *open_game_log.read();
            if *first.peek() {
                first.set(false);
                return;
            }
            dispatch.edit_settings(|next| {
                next.auto_update = automatic;
                next.discord_enabled = discord;
                next.crash_reporting = crash;
                next.start_maximized = maximized;
                next.run_in_background = background;
                next.show_tray_icon = tray;
                next.launch_behaviour = behaviour;
                next.open_game_log_on_launch = game_log;
            });
        });

        // The only way back for someone who declined during onboarding
        let consent_summary = if settings.declined_tos {
            t("oneclient.settings.launcher.terms.declined")
        } else {
            t("oneclient.settings.launcher.terms.accepted")
        };
        let review_terms = Button::new()
            .secondary()
            .small()
            .on_press(|_| {
                let _ = RouterContext::get().replace(Route::OnboardingTerms {});
            })
            .text(t("oneclient.settings.launcher.terms.review"));

        settings_page()
            .child(section_header(t("fork.updates.section")))
            .child(settings_row(
                IconType::DownloadCloud02,
                t("fork.updates.setting_title"),
                t("fork.updates.setting_description"),
                resettable(
                    toggle(automatic_updates),
                    automatic_updates,
                    defaults.auto_update,
                ),
            ))
            .child(settings_row(
                IconType::RefreshCw01,
                t("fork.updates.check"),
                t("fork.updates.check_description"),
                Button::new()
                    .secondary()
                    .small()
                    .text(t("fork.updates.check"))
                    .on_press(move |_| {
                        if let Ok(state) = crate::launcher::state() {
                            crate::updater::spawn_update_check(
                                false,
                                state.services.events.clone(),
                            );
                        }
                    }),
            ))
            .child(section_header(t(
                "oneclient.settings.launcher.section.general",
            )))
            .child(settings_row(
                IconType::Link03,
                t("oneclient.settings.launcher.discord_rpc.title"),
                t("oneclient.settings.launcher.discord_rpc.description"),
                resettable(toggle(discord_rpc), discord_rpc, defaults.discord_enabled),
            ))
            .child(settings_row(
                IconType::DownloadCloud02,
                t("oneclient.settings.launcher.cloud_sync.title"),
                t("oneclient.settings.launcher.cloud_sync.description"),
                resettable(
                    toggle(cloud_sync),
                    cloud_sync,
                    defaults.cloud_sync.unwrap_or(false),
                ),
            ))
            .child(settings_row(
                IconType::AlertTriangle,
                t("oneclient.settings.launcher.crash_reporting.title"),
                t("oneclient.settings.launcher.crash_reporting.description"),
                resettable(
                    toggle(crash_reporting),
                    crash_reporting,
                    defaults.crash_reporting,
                ),
            ))
            .child(settings_row(
                IconType::Maximize01,
                t("oneclient.settings.launcher.start_maximized.title"),
                t("oneclient.settings.launcher.start_maximized.description"),
                resettable(
                    toggle(start_maximized),
                    start_maximized,
                    defaults.start_maximized,
                ),
            ))
            .child(settings_row(
                IconType::File02,
                t("oneclient.settings.launcher.terms.title"),
                consent_summary,
                review_terms,
            ))
            .child(section_header(t(
                "oneclient.settings.launcher.section.system",
            )))
            .child(settings_row(
                IconType::Eye,
                t("oneclient.settings.launcher.launch_behaviour.title"),
                t("oneclient.settings.launcher.launch_behaviour.description"),
                resettable(
                    launch_behaviour_field(launch_behaviour),
                    launch_behaviour,
                    defaults.launch_behaviour,
                ),
            ))
            .child(settings_row(
                IconType::Terminal,
                t("oneclient.settings.launcher.open_game_log.title"),
                t("oneclient.settings.launcher.open_game_log.description"),
                resettable(
                    toggle(open_game_log),
                    open_game_log,
                    defaults.open_game_log_on_launch,
                ),
            ))
            .child(settings_row(
                IconType::Moon01,
                t("oneclient.settings.launcher.close_behaviour.title"),
                t("oneclient.settings.launcher.close_behaviour.description"),
                resettable(
                    close_behaviour_field(run_in_background),
                    run_in_background,
                    defaults.run_in_background,
                ),
            ))
            .child(settings_row(
                IconType::LayoutTop,
                t("oneclient.settings.launcher.tray_icon.title"),
                t("oneclient.settings.launcher.tray_icon.description"),
                resettable(
                    toggle(show_tray_icon),
                    show_tray_icon,
                    defaults.show_tray_icon,
                ),
            ))
            .child(section_header(t(
                "oneclient.settings.launcher.section.folders",
            )))
            .child(PrivateFolder.into_element())
            .child(DataFolder.into_element())
            .into_element()
    }
}

fn launch_behaviour_field(mut selected: State<LaunchBehaviour>) -> impl IntoElement {
    let options: Vec<String> = LaunchBehaviour::ALL
        .iter()
        .map(|behaviour| behaviour.label().to_string())
        .collect();

    Dropdown::new(selected.read().label(), options)
        .width(Size::px(220.))
        .height(Size::px(34.))
        .on_select(move |idx: usize| {
            if let Some(behaviour) = LaunchBehaviour::ALL.get(idx).copied() {
                selected.set(behaviour);
            }
        })
}

/// Backed by `run_in_background` so existing settings files carry over unchanged
fn close_behaviour_field(mut background: State<bool>) -> impl IntoElement {
    let exit = t("oneclient.settings.launcher.close_behaviour.exit");
    let to_background = t("oneclient.settings.launcher.close_behaviour.background");
    let current = if *background.read() {
        to_background
    } else {
        exit
    };

    Dropdown::new(current, vec![exit.to_string(), to_background.to_string()])
        .width(Size::px(220.))
        .height(Size::px(34.))
        .on_select(move |idx: usize| background.set(idx == 1))
}

#[derive(PartialEq)]
struct PrivateFolder;

#[derive(Clone, PartialEq)]
enum FolderPlan {
    Move(RelocationPlan),
    Use(LibraryPlan),
}

impl FolderPlan {
    fn destination(&self) -> &Path {
        match self {
            Self::Move(plan) => &plan.to,
            Self::Use(plan) => &plan.to,
        }
    }
}

impl Component for PrivateFolder {
    fn render(&self) -> impl IntoElement {
        let current = oneclient_common::paths::config_dir()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let pending = use_state(|| None::<LibraryPlan>);
        let onedrive = use_state(|| None::<LibraryPlan>);
        let error = use_state(|| None::<String>);
        let checking = use_state(|| false);
        let saving = use_state(|| false);
        let disabled = *checking.read() || *saving.read();
        let relocated =
            oneclient_common::paths::private_folder_pointer().is_ok_and(|path| path.is_file());
        let at_default =
            oneclient_common::paths::default_private_folder().is_ok_and(|path| path == current);
        let mut buttons = Vec::new();
        if relocated && !at_default {
            buttons.push(
                Button::new()
                    .secondary()
                    .small()
                    .disabled(disabled)
                    .text(t("oneclient.common.reset"))
                    .on_press(move |_| {
                        plan_private_folder(pending, onedrive, error, checking, true)
                    }),
            );
        }
        let change = Button::new()
            .secondary()
            .small()
            .disabled(disabled)
            .text(t(if *checking.read() {
                "oneclient.settings.launcher.data_folder.checking"
            } else {
                "oneclient.settings.launcher.data_folder.change"
            }))
            .on_press(move |_| plan_private_folder(pending, onedrive, error, checking, false));

        buttons.push(change);

        let mut section = rect()
            .vertical()
            .width(Size::fill())
            .spacing(4.)
            .child(settings_row(
                IconType::Folder,
                t("fork.library.private_title"),
                current.display().to_string(),
                row_actions(current, buttons),
            ));
        if let Some(message) = error.read().clone() {
            section = section.child(note(message, colors::danger()));
        }
        if let Some(planned) = pending.read().clone() {
            section = section.child(confirm_library(planned, pending, error, saving, true));
        }
        if let Some(flagged) = onedrive.read().clone() {
            let mut dismiss = onedrive;
            let mut back = onedrive;
            let mut proceed = onedrive;
            let mut confirm = pending;
            section = section.child(onedrive_warning(
                &flagged.to,
                move |()| dismiss.set(None),
                move |()| {
                    back.set(None);
                    plan_private_folder(pending, onedrive, error, checking, false);
                },
                move |()| confirm.set(proceed.write().take()),
            ));
        }
        section.into_element()
    }
}

fn plan_private_folder(
    mut pending: State<Option<LibraryPlan>>,
    mut onedrive: State<Option<LibraryPlan>>,
    mut error: State<Option<String>>,
    mut checking: State<bool>,
    reset: bool,
) {
    if *checking.peek() {
        return;
    }
    spawn(async move {
        let parent = if reset {
            PathBuf::new()
        } else {
            let Some(parent) = pick_folder("fork.library.private_picker").await else {
                return;
            };
            parent
        };
        checking.set(true);
        error.set(None);
        let result = crate::launcher::off_ui(async move {
            let state = crate::launcher::state().map_err(|err| err.to_string())?;
            tokio::time::timeout(
                std::time::Duration::from_secs(12),
                oneclient_core::relocate::plan_private(&state, &parent, reset),
            )
            .await
            .map_err(|_| {
                "Checking the folder took too long. Check that the drive is available.".to_owned()
            })?
        })
        .await;
        checking.set(false);
        match result {
            Ok(plan) if data_dir::in_onedrive(&plan.to) => onedrive.set(Some(plan)),
            Ok(plan) => pending.set(Some(plan)),
            Err(message) => error.set(Some(message)),
        }
    });
}

#[derive(PartialEq)]
struct DataFolder;

impl Component for DataFolder {
    fn render(&self) -> impl IntoElement {
        let discard = use_discard_leftovers();
        let leftovers_query = use_leftovers();
        let data_dir = use_launcher().data_dir;
        let actions = use_dispatch();

        let pending = use_state(|| None::<FolderPlan>);
        let onedrive = use_state(|| None::<FolderPlan>);
        let error = use_state(|| None::<String>);
        let checking = use_state(|| false);

        let checking_now = *checking.read();
        let saving = use_state(|| false);

        let change = Button::new()
            .secondary()
            .small()
            .disabled(checking_now)
            .on_press(move |_| browse(pending, onedrive, error, checking))
            .text(if checking_now {
                t("oneclient.settings.launcher.data_folder.checking")
            } else {
                t("oneclient.settings.launcher.data_folder.change")
            });

        let mut buttons = Vec::new();

        let reset_dir = crate::launcher::state()
            .ok()
            .and_then(|state| state.settings.read().game_library_reset_dir.clone());
        if reset_dir.as_deref() != Some(Path::new(&data_dir)) {
            buttons.push(
                Button::new()
                    .secondary()
                    .small()
                    .disabled(checking_now)
                    .on_press(move |_| plan(pending, onedrive, error, checking, Source::Default))
                    .text(t("oneclient.common.reset")),
            );
        }

        buttons.push(change);

        let mut section = rect()
            .vertical()
            .width(Size::fill())
            .spacing(4.)
            .child(settings_row(
                IconType::Folder,
                t("fork.library.title"),
                data_dir.clone(),
                row_actions(PathBuf::from(data_dir), buttons),
            ));

        if let Some(message) = error.read().clone() {
            section = section.child(note(message, colors::danger()));
        }

        if let Some(left) = try_leftovers(&leftovers_query) {
            let clearing = mutation_is_running(&discard);

            let remove = Button::new()
                .danger()
                .small()
                .disabled(clearing)
                .on_press(move |_| {
                    discard.mutate(DiscardLeftoversKeys);
                })
                .text(if clearing {
                    t("oneclient.settings.launcher.leftovers.removing")
                } else {
                    t("oneclient.common.remove")
                });

            section = section.child(settings_row(
                IconType::Database01,
                t("oneclient.settings.launcher.leftovers.title"),
                tf(
                    "oneclient.settings.launcher.leftovers.description",
                    &[&format_bytes(left.bytes), &left.path.display()],
                ),
                row_actions(left.path, vec![remove]),
            ));
        }

        if let Some(message) = mutation_error(&discard) {
            section = section.child(note(message, colors::danger()));
        }

        if let Some(planned) = pending.read().clone() {
            section = section.child(match planned {
                FolderPlan::Move(planned) => confirm_move(planned, pending, actions),
                FolderPlan::Use(planned) => confirm_library(planned, pending, error, saving, false),
            });
        }

        if let Some(flagged) = onedrive.read().clone() {
            let mut dismiss = onedrive;
            let mut back = onedrive;
            let mut proceed = onedrive;
            let mut confirm = pending;
            section = section.child(onedrive_warning(
                flagged.destination(),
                move |()| dismiss.set(None),
                move |()| {
                    back.set(None);
                    browse(pending, onedrive, error, checking);
                },
                move |()| confirm.set(proceed.write().take()),
            ));
        }

        section.into_element()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Picked,
    Default,
}

fn browse(
    pending: State<Option<FolderPlan>>,
    onedrive: State<Option<FolderPlan>>,
    error: State<Option<String>>,
    checking: State<bool>,
) {
    plan(pending, onedrive, error, checking, Source::Picked);
}

fn plan(
    mut pending: State<Option<FolderPlan>>,
    mut onedrive: State<Option<FolderPlan>>,
    mut error: State<Option<String>>,
    mut checking: State<bool>,
    source: Source,
) {
    if *checking.peek() {
        return;
    }

    spawn(async move {
        let reset_missing = if source == Source::Default {
            match crate::launcher::state() {
                Ok(state) => state.settings.read().game_library_reset_dir.is_none(),
                Err(err) => {
                    error.set(Some(err.to_string()));
                    return;
                }
            }
        } else {
            false
        };
        let picked = if reset_missing || source == Source::Picked {
            let key = if reset_missing {
                "fork.library.reset_picker"
            } else {
                "oneclient.settings.launcher.data_folder.picker_title"
            };
            let Some(path) = pick_folder(key).await else {
                return;
            };
            Some(path)
        } else {
            None
        };

        if reset_missing {
            let Some(path) = picked else {
                return;
            };
            checking.set(true);
            error.set(None);
            let result = crate::launcher::off_ui(async move {
                let state = crate::launcher::state().map_err(|err| err.to_string())?;
                oneclient_core::relocate::remember_library_reset_folder(&state, &path).await
            })
            .await;
            checking.set(false);
            match result {
                Ok(()) => {
                    if let Ok(state) = crate::launcher::state() {
                        state
                            .services
                            .events
                            .notify(t("fork.library.reset_saved"))
                            .send();
                    }
                }
                Err(message) => error.set(Some(message)),
            }
            return;
        }

        checking.set(true);
        error.set(None);

        match crate::launcher::off_ui(async move { plan_move(picked.as_deref()).await }).await {
            Ok(planned) if data_dir::in_onedrive(planned.destination()) => {
                onedrive.set(Some(planned))
            }
            Ok(planned) => pending.set(Some(planned)),
            Err(message) => error.set(Some(message)),
        }

        checking.set(false);
    });
}

async fn plan_move(picked: Option<&Path>) -> Result<FolderPlan, String> {
    let state = crate::launcher::state().map_err(|err| err.to_string())?;

    let destination = match picked {
        Some(picked) => data_dir::resolve(picked).await?,
        None => state
            .settings
            .read()
            .game_library_reset_dir
            .clone()
            .ok_or("Choose a game library reset folder first.")?,
    };
    if data_dir::contains_launcher_library(&destination).await? {
        return oneclient_core::relocate::plan_library(&state, &destination)
            .await
            .map(FolderPlan::Use);
    }
    match picked {
        Some(picked) => oneclient_core::relocate::plan(&state, picked).await,
        None => oneclient_core::relocate::plan_default(&state).await,
    }
    .map(FolderPlan::Move)
}

async fn pick_folder(title: &'static str) -> Option<PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(t(title));
    if let Some(start) = oneclient_common::paths::picker_start_dir() {
        dialog = dialog.set_directory(start);
    }
    dialog
        .pick_folder()
        .await
        .map(|folder| folder.path().to_path_buf())
}

fn row_actions(folder: PathBuf, actions: Vec<Button>) -> impl IntoElement {
    let mut row = rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(8.)
        .child(open_folder_button(folder));

    for action in actions {
        row = row.child(action);
    }

    row
}

fn confirm_move(
    planned: RelocationPlan,
    mut pending: State<Option<FolderPlan>>,
    actions: Actions,
) -> Element {
    let start = planned.clone();

    let free_after = planned
        .available
        .map(|available| available.saturating_sub(planned.bytes));

    let mut card = rect()
        .vertical()
        .width(Size::px(460.))
        .max_width(Size::window_percent(90.))
        .spacing(14.)
        .padding(Gaps::new_all(20.))
        .corner_radius(rounded(14.))
        .background(colors::page_elevated())
        .border(border_all_color(1., colors::component_border()))
        .child(
            rect()
                .horizontal()
                .cross_align(Alignment::Center)
                .spacing(10.)
                .child(Icon::new(IconType::FolderDownload).size(20.))
                .child(
                    label()
                        .text(t("oneclient.settings.launcher.move.title"))
                        .font_size(text_size(16.))
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(colors::fg_primary()),
                ),
        )
        .child(path_block(
            t("oneclient.settings.launcher.move.from"),
            &planned.from,
        ))
        .child(path_block(
            t("oneclient.settings.launcher.move.to"),
            &planned.to,
        ))
        .child(
            label()
                .text(match free_after {
                    Some(free) => tf(
                        "oneclient.settings.launcher.move.size_with_free",
                        &[&format_bytes(planned.bytes), &format_bytes(free)],
                    ),
                    None => tf(
                        "oneclient.settings.launcher.move.size",
                        &[&format_bytes(planned.bytes)],
                    ),
                })
                .font_size(text_size(12.))
                .color(colors::fg_secondary()),
        );

    if let Some(warning) = planned.warning.clone() {
        card = card.child(note(warning, colors::code_warn()));
    }

    card = card
        .child(
            label()
                .text(t("oneclient.settings.launcher.move.explanation"))
                .font_size(text_size(12.))
                .max_lines(4)
                .color(colors::fg_secondary()),
        )
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .main_align(Alignment::End)
                .spacing(8.)
                .child(
                    Button::new()
                        .secondary()
                        .on_press(move |_| pending.set(None))
                        .text(t("oneclient.common.cancel")),
                )
                .child(
                    Button::new()
                        .primary()
                        .on_press(move |_| {
                            actions.relocate(start.clone());
                            pending.set(None);
                            let _ = RouterContext::get().replace(Route::Relocating {});
                        })
                        .text(t("oneclient.settings.launcher.move.confirm")),
                ),
        );

    OverlayPopup::new()
        .on_close(move |_| pending.set(None))
        .child(
            rect()
                .width(Size::window_percent(100.))
                .height(Size::window_percent(100.))
                .center()
                .child(card),
        )
        .into_element()
}

fn confirm_library<P: 'static>(
    planned: LibraryPlan,
    mut pending: State<Option<P>>,
    mut error: State<Option<String>>,
    mut saving: State<bool>,
    private: bool,
) -> Element {
    let busy = *saving.read();
    let to = planned.to.clone();
    let mut card = rect()
        .vertical()
        .width(Size::px(460.))
        .max_width(Size::window_percent(90.))
        .spacing(14.)
        .padding(Gaps::new_all(20.))
        .corner_radius(rounded(14.))
        .background(colors::page_elevated())
        .border(border_all_color(1., colors::component_border()))
        .child(
            label()
                .text(t(if private {
                    "fork.library.private_confirm_title"
                } else {
                    "fork.library.confirm_title"
                }))
                .font_size(text_size(16.))
                .font_weight(FontWeight::SEMI_BOLD),
        )
        .child(path_block(
            t("oneclient.settings.launcher.move.from"),
            &planned.from,
        ))
        .child(path_block(t("oneclient.settings.launcher.move.to"), &to))
        .child(note(
            t(if private {
                "fork.library.private_confirm_description"
            } else {
                "fork.library.confirm_description"
            })
            .to_owned(),
            colors::fg_secondary(),
        ));
    if let Some(warning) = &planned.warning {
        card = card.child(note(warning.clone(), colors::code_warn()));
    }
    if let Some(message) = error.read().clone() {
        card = card.child(note(message, colors::danger()));
    }
    card = card.child(
        rect()
            .horizontal()
            .width(Size::fill())
            .main_align(Alignment::End)
            .spacing(8.)
            .child(
                Button::new()
                    .secondary()
                    .disabled(busy)
                    .on_press(move |_| pending.set(None))
                    .text(t("oneclient.common.cancel")),
            )
            .child(
                Button::new()
                    .primary()
                    .disabled(busy)
                    .on_press(move |_| {
                        if *saving.peek() {
                            return;
                        }
                        saving.set(true);
                        error.set(None);
                        let planned = planned.clone();
                        spawn_in_window(async move {
                            let result = crate::launcher::off_ui(async move {
                                let state =
                                    crate::launcher::state().map_err(|error| error.to_string())?;
                                if private {
                                    oneclient_core::relocate::move_private(&state, &planned).await
                                } else {
                                    oneclient_core::relocate::use_library(&state, &planned).await
                                }
                            })
                            .await;
                            match result {
                                Ok(()) => crate::platform::quit(),
                                Err(message) => {
                                    error.set(Some(message));
                                    saving.set(false);
                                }
                            }
                        });
                    })
                    .text(if busy {
                        t("oneclient.settings.launcher.data_folder.checking")
                    } else {
                        t(if private {
                            "fork.library.private_confirm"
                        } else {
                            "fork.library.confirm"
                        })
                    }),
            ),
    );
    OverlayPopup::new()
        .on_close(move |_| {
            if !*saving.peek() {
                pending.set(None);
            }
        })
        .child(
            rect()
                .width(Size::window_percent(100.))
                .height(Size::window_percent(100.))
                .center()
                .child(card),
        )
        .into_element()
}

inventory::submit! {
    SearchItem {
        id: "launcher.discord_rpc",
        icon: IconType::Link03,
        title: "oneclient.settings.launcher.discord_rpc.title",
        description: "oneclient.settings.launcher.discord_rpc.description",
        keywords: &["discord", "rpc", "rich presence"],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.cloud_sync",
        icon: IconType::DownloadCloud02,
        title: "oneclient.settings.launcher.cloud_sync.title",
        description: "oneclient.settings.launcher.cloud_sync.description",
        keywords: &["cloud", "sync", "backup", "devices", "computers"],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.folder",
        icon: IconType::Folder,
        title: "oneclient.settings.launcher.data_folder.title",
        description: "oneclient.layout.search.launcher.folder.description",
        keywords: &[
            "data dir",
            "directory",
            "folder",
            "open",
            "move",
            "change",
            "relocate",
            "location",
            "drive",
            "disk",
        ],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.crash_reporting",
        icon: IconType::AlertTriangle,
        title: "oneclient.settings.launcher.crash_reporting.title",
        description: "oneclient.settings.launcher.crash_reporting.description",
        keywords: &["crash", "report", "sentry", "telemetry", "errors"],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.start_maximized",
        icon: IconType::Maximize01,
        title: "oneclient.settings.launcher.start_maximized.title",
        description: "oneclient.settings.launcher.start_maximized.description",
        keywords: &["maximized", "window", "fullscreen", "startup"],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.terms",
        icon: IconType::File02,
        title: "oneclient.settings.launcher.terms.title",
        description: "oneclient.layout.search.launcher.terms.description",
        keywords: &["terms", "privacy", "tos", "policy", "consent"],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.launch_behaviour",
        icon: IconType::Eye,
        title: "oneclient.settings.launcher.launch_behaviour.title",
        description: "oneclient.settings.launcher.launch_behaviour.description",
        keywords: &["while playing", "hide", "close", "minimize", "launch behaviour", "launch behavior"],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.open_game_log",
        icon: IconType::Terminal,
        title: "oneclient.settings.launcher.open_game_log.title",
        description: "oneclient.settings.launcher.open_game_log.description",
        keywords: &["log", "console", "output", "game log"],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.close_behaviour",
        icon: IconType::Moon01,
        title: "oneclient.settings.launcher.close_behaviour.title",
        description: "oneclient.settings.launcher.close_behaviour.description",
        keywords: &["background", "tray", "close", "exit", "quit", "minimize"],
        route: Route::SettingsLauncher {},
    }
}

inventory::submit! {
    SearchItem {
        id: "launcher.tray_icon",
        icon: IconType::LayoutTop,
        title: "oneclient.settings.launcher.tray_icon.title",
        description: "oneclient.settings.launcher.tray_icon.description",
        keywords: &["tray", "system tray", "menu bar", "icon"],
        route: Route::SettingsLauncher {},
    }
}
