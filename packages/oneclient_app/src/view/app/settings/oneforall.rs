use freya::prelude::*;
use oneclient_auth::CustomServer;
use oneclient_core::game::oneforall::{
    DEFAULT_AUTH_URL, DEFAULT_PLUS_API, Settings, bundled_agent_version,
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
        let mut enable_eos_agent = use_state(|| true);
        let mut update_eos_agent = use_state(|| true);
        let mut saved_eos_mode = use_state(|| None::<bool>);
        let mut status = use_state(|| None::<Result<(), String>>);
        let mut busy = use_state(|| true);
        use_hook(move || {
            spawn(async move {
                match off_ui(Settings::load()).await {
                    Ok(settings) => {
                        saved_eos_mode.set(Some(settings.uses_official_eos()));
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
        let mode = match *saved_eos_mode.read() {
            Some(true) => t("fork.oneforall.mode.eos"),
            Some(false) => t("fork.oneforall.mode.guard"),
            None => t("fork.oneforall.mode.unknown"),
        };

        settings_page()
            .child(section_header("OneForAll"))
            .child(settings_row(
                IconType::Key01,
                t("fork.oneforall.auth_server"),
                t("fork.oneforall.auth_server.description"),
                rect().width(Size::px(0.)),
            ))
            .child(endpoint_input(address, DEFAULT_AUTH_URL, !disabled))
            .child(settings_row(
                IconType::Globe01,
                t("fork.oneforall.plus_backend"),
                t("fork.oneforall.plus_backend.description"),
                rect().width(Size::px(0.)),
            ))
            .child(endpoint_input(plus_api, DEFAULT_PLUS_API, !disabled))
            .child(settings_row(
                IconType::DownloadCloud02,
                t("fork.oneforall.eos_enabled"),
                t("fork.oneforall.eos_enabled.description"),
                toggle_controlled(
                    *enable_eos_agent.read(),
                    (move |()| enable_eos_agent.toggle()).into(),
                )
                .disabled(disabled),
            ))
            .child(settings_row(
                IconType::RefreshCw01,
                t("fork.oneforall.agent_updates"),
                t("fork.oneforall.agent_updates.description"),
                toggle_controlled(
                    *update_eos_agent.read(),
                    (move |()| update_eos_agent.toggle()).into(),
                )
                .disabled(disabled),
            ))
            .child(settings_row(
                IconType::InfoCircle,
                t("fork.oneforall.agent_status"),
                tf(
                    "fork.oneforall.agent_status.description",
                    &[&bundled_agent_version(), &mode],
                ),
                Button::new()
                    .primary()
                    .small()
                    .text(t("oneclient.common.save"))
                    .enabled(!disabled)
                    .on_press(move |_| {
                        if *busy.peek() {
                            return;
                        }
                        let value = address.peek().trim().to_owned();
                        let mut settings = Settings {
                            auth_url: String::new(),
                            plus_api_url: plus_api.peek().trim().to_owned(),
                            enable_eos_agent: *enable_eos_agent.peek(),
                            update_eos_agent: *update_eos_agent.peek(),
                        };
                        busy.set(true);
                        spawn(async move {
                            let result = off_ui(async move {
                                settings.auth_url = CustomServer::oneforall(&value)
                                    .map_err(|e| e.to_string())?
                                    .api_url;
                                settings.save().await?;
                                Ok::<_, String>(settings)
                            })
                            .await;
                            status.set(Some(match result {
                                Ok(settings) => {
                                    saved_eos_mode.set(Some(settings.uses_official_eos()));
                                    address.set(settings.auth_url);
                                    plus_api.set(settings.plus_api_url);
                                    Ok(())
                                }
                                Err(error) => Err(error),
                            }));
                            busy.set(false);
                        });
                    }),
            ))
            .maybe_child(status.read().clone().map(|result| {
                let (message, color) = match result {
                    Ok(()) => (t("fork.oneforall.saved").to_owned(), colors::fg_secondary()),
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

fn endpoint_input(
    value: State<String>,
    placeholder: &'static str,
    enabled: bool,
) -> impl IntoElement {
    rect()
        .width(Size::fill())
        .padding(Gaps::new_symmetric(8., 16.))
        .child(
            TextInput::new(value)
                .placeholder(placeholder)
                .enabled(enabled)
                .width(Size::fill()),
        )
}
