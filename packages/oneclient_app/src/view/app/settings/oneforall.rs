use freya::prelude::*;
use oneclient_auth::CustomServer;
use oneclient_core::game::oneforall::{
    AgentSource, DEFAULT_AUTH_URL, DEFAULT_PLUS_API, LastAgentLaunch, Settings,
    bundled_agent_version, check_for_agent_updates,
};

use super::{section_header, settings_page, settings_row};
use crate::components::{Button, IconType, TextInput, toggle_controlled};
use crate::i18n::{t, tf};
use crate::launcher::off_ui;
use crate::theme::{colors, text_size};

pub(crate) async fn auth_server() -> Result<CustomServer, String> {
    let settings = Settings::load().await?;
    CustomServer::oneforall(&settings.auth_url).map_err(|error| error.to_string())
}

#[derive(Clone, PartialEq, Default)]
pub struct SettingsOneForAll;

impl Component for SettingsOneForAll {
    fn render(&self) -> impl IntoElement {
        let mut address = use_state(|| DEFAULT_AUTH_URL.to_owned());
        let mut plus_api = use_state(|| DEFAULT_PLUS_API.to_owned());
        let mut agent_override = use_state(String::new);
        let mut last_launch = use_state(|| None::<LastAgentLaunch>);
        let stages = crate::hooks::use_game_snapshot().stages;
        use_side_effect_with_deps(&stages, move |_| {
            spawn(async move {
                last_launch.set(off_ui(LastAgentLaunch::load()).await);
            });
        });
        let mut enable_eos_agent = use_state(|| true);
        let mut update_eos_agent = use_state(|| true);
        let mut status = use_state(|| None::<Result<String, String>>);
        let mut busy = use_state(|| true);
        use_hook(move || {
            spawn(async move {
                match off_ui(Settings::load()).await {
                    Ok(settings) => {
                        agent_override.set(settings.agent_override);
                        address.set(settings.auth_url);
                        plus_api.set(settings.plus_api_url);
                        enable_eos_agent.set(settings.enable_eos_agent);
                        update_eos_agent.set(settings.update_eos_agent);
                    }
                    Err(error) => status.set(Some(Err(error))),
                }
                busy.set(false);
            });
        });

        let disabled = *busy.read();
        let mut checking = use_state(|| false);
        let save = move |change: Change| {
            let (
                mut busy,
                mut status,
                mut address,
                mut plus_api,
                mut agent_override,
                mut enable_eos_agent,
                mut update_eos_agent,
            ) = (
                busy,
                status,
                address,
                plus_api,
                agent_override,
                enable_eos_agent,
                update_eos_agent,
            );
            if *busy.peek() {
                return;
            }
            busy.set(true);
            spawn(async move {
                let result = off_ui(async move {
                    let mut settings = Settings::load().await?;
                    match change {
                        Change::Auth(value) => {
                            settings.auth_url = CustomServer::oneforall(value.trim())
                                .map_err(|err| err.to_string())?
                                .api_url
                        }
                        Change::Plus(value) => settings.plus_api_url = value.trim().to_owned(),
                        Change::Override(value) => {
                            settings.agent_override = value.trim().to_owned()
                        }
                        Change::Eos(value) => settings.enable_eos_agent = value,
                        Change::Auto(value) => settings.update_eos_agent = value,
                    }
                    settings.save().await?;
                    Ok::<_, String>(settings)
                })
                .await;
                status.set(Some(result.map(|settings| {
                    address.set(settings.auth_url);
                    plus_api.set(settings.plus_api_url);
                    agent_override.set(settings.agent_override);
                    enable_eos_agent.set(settings.enable_eos_agent);
                    update_eos_agent.set(settings.update_eos_agent);
                    t("fork.oneforall.saved").to_owned()
                })));
                busy.set(false);
            });
        };
        let bundled = tf("fork.oneforall.bundled", &[&bundled_agent_version()]);
        let description = last_launch.read().as_ref().map_or_else(
            || bundled.clone(),
            |last| {
                let source = t(match last.source {
                    AgentSource::Bundled => "fork.oneforall.agent_source.bundled",
                    AgentSource::Downloaded => "fork.oneforall.agent_source.downloaded",
                    AgentSource::Override => "fork.oneforall.agent_source.override",
                });
                let version = if last.guard_only {
                    format!("{} · {}", last.version, t("fork.oneforall.mode.guard"))
                } else {
                    last.version.clone()
                };
                let launch = tf("fork.oneforall.last_version", &[&version, &source]);
                format!("{bundled} · {launch}")
            },
        );

        settings_page()
            .child(section_header("OneForAll"))
            .child(settings_row(
                IconType::Key01,
                t("fork.oneforall.auth_server"),
                t("fork.oneforall.auth_server.description"),
                endpoint_input(address, DEFAULT_AUTH_URL, !disabled)
                    .on_submit(move |value| save(Change::Auth(value))),
            ))
            .child(settings_row(
                IconType::Globe01,
                t("fork.oneforall.plus_backend"),
                t("fork.oneforall.plus_backend.description"),
                endpoint_input(plus_api, DEFAULT_PLUS_API, !disabled)
                    .on_submit(move |value| save(Change::Plus(value))),
            ))
            .child(settings_row(
                IconType::CodeSnippet02,
                t("fork.oneforall.agent_override"),
                t("fork.oneforall.agent_override.description"),
                endpoint_input(agent_override, "", !disabled)
                    .on_submit(move |value| save(Change::Override(value))),
            ))
            .child(settings_row(
                IconType::DownloadCloud02,
                t("fork.oneforall.eos_enabled"),
                t("fork.oneforall.eos_enabled.description"),
                toggle_controlled(
                    *enable_eos_agent.read(),
                    (move |()| save(Change::Eos(!*enable_eos_agent.peek()))).into(),
                )
                .disabled(disabled),
            ))
            .child(settings_row(
                IconType::RefreshCw01,
                t("fork.oneforall.agent_updates"),
                t("fork.oneforall.agent_updates.description"),
                toggle_controlled(
                    *update_eos_agent.read(),
                    (move |()| save(Change::Auto(!*update_eos_agent.peek()))).into(),
                )
                .disabled(disabled),
            ))
            .child(settings_row(
                IconType::InfoCircle,
                t("fork.oneforall.agent_status"),
                description,
                Button::new()
                    .secondary()
                    .small()
                    .text(t(if *checking.read() {
                        "fork.oneforall.checking"
                    } else {
                        "fork.oneforall.check"
                    }))
                    .enabled(!disabled && !*checking.read())
                    .on_press(move |_| {
                        if *checking.peek() {
                            return;
                        }
                        checking.set(true);
                        spawn(async move {
                            let result = off_ui(check_for_agent_updates()).await;
                            status.set(Some(match result {
                                Ok(Some(version)) => {
                                    Ok(tf("fork.oneforall.downloaded", &[&version]))
                                }
                                Ok(None) => Ok(t("fork.oneforall.up_to_date").to_owned()),
                                Err(error) => Err(error.to_owned()),
                            }));
                            checking.set(false);
                        });
                    }),
            ))
            .maybe_child(status.read().clone().map(|result| {
                let (message, color) = match result {
                    Ok(message) => (message, colors::fg_secondary()),
                    Err(message) => (message, colors::danger()),
                };
                label()
                    .width(Size::fill())
                    .text(message)
                    .font_size(text_size(13.))
                    .color(color)
            }))
    }
}

fn endpoint_input(value: State<String>, placeholder: &'static str, enabled: bool) -> TextInput {
    TextInput::new(value)
        .placeholder(placeholder)
        .enabled(enabled)
        .expandable(true)
        .width(Size::px(220.))
}

enum Change {
    Auth(String),
    Plus(String),
    Override(String),
    Eos(bool),
    Auto(bool),
}
