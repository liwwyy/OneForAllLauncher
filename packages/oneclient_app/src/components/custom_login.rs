use super::elyby_login::{copy_device_code, device_code, device_login_panel};
use crate::i18n::t;
use crate::view::app::settings::oneforall::auth_server;
use crate::{
    components::{Button, Icon, IconType, OverlayPopup, TextInput, checkbox_controlled},
    theme::{colors, rounded, text_size},
    ui::border_all_color,
};
use freya::prelude::*;
use oneclient_auth::{CustomLoginResponse, CustomServer};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct CustomLogin {
    cancel: State<CancellationToken>,
    visible: State<bool>,
    oneforall: State<bool>,
    oneforall_portal: State<String>,
    browser_approval: State<Option<(String, String)>>,
    manual: State<bool>,
    busy: State<bool>,
    attempt: State<u64>,
    username: State<String>,
    password: State<String>,
    api: State<String>,
    login_path: State<String>,
    refresh_path: State<String>,
    server: State<Option<CustomServer>>,
    consent: State<bool>,
    response: State<Option<CustomLoginResponse>>,
    error: State<Option<String>>,
}

pub fn use_custom_login() -> CustomLogin {
    let handle = CustomLogin {
        cancel: use_state(CancellationToken::new),
        visible: use_state(|| false),
        oneforall: use_state(|| false),
        oneforall_portal: use_state(String::new),
        browser_approval: use_state(|| None),
        manual: use_state(|| false),
        busy: use_state(|| false),
        attempt: use_state(|| 0),
        username: use_state(String::new),
        password: use_state(String::new),
        api: use_state(String::new),
        login_path: use_state(String::new),
        refresh_path: use_state(String::new),
        server: use_state(|| None),
        consent: use_state(|| false),
        response: use_state(|| None),
        error: use_state(|| None),
    };
    let mut last_api = use_state(String::new);
    let api = handle.api;
    let mut server = handle.server;
    let mut consent = handle.consent;
    let mut login_path = handle.login_path;
    let mut refresh_path = handle.refresh_path;
    use_side_effect(move || {
        let current = api.read().clone();
        if current == *last_api.peek() {
            return;
        }
        last_api.set(current);
        server.set(None);
        consent.set(false);
        let (login, refresh) = oneclient_auth::custom_auth_paths_on_server_change(
            &login_path.peek(),
            &refresh_path.peek(),
        );
        if let Some(login) = login {
            login_path.set(login);
        }
        if let Some(refresh) = refresh {
            refresh_path.set(refresh);
        }
    });
    let cancel = handle.cancel;
    use_drop(move || cancel.peek().cancel());
    handle
}

impl CustomLogin {
    pub fn open(&self) {
        let mut cancel = self.cancel;
        cancel.set(CancellationToken::new());
        let mut visible = self.visible;
        visible.set(true);
    }

    pub fn oneforall_button(&self, icon_size: f32) -> Button {
        self.labeled_oneforall_button(icon_size, t("fork.account.oneforall.add_short"))
    }

    pub fn labeled_oneforall_button(&self, icon_size: f32, label: &'static str) -> Button {
        let mut login = self.clone();
        Button::new()
            .primary()
            .on_press(move |_| login.open_configured_oneforall())
            .child(Icon::new(IconType::OneForAll).size(icon_size))
            .text(label)
    }

    fn open_configured_oneforall(&mut self) {
        if *self.busy.peek() || *self.visible.peek() {
            return;
        }
        self.open();
        self.oneforall.set(true);
        self.manual.set(false);
        self.api.set(String::new());
        self.busy.set(true);
        let mut handle = self.clone();
        let attempt = *self.attempt.peek();
        spawn(async move {
            let result = crate::launcher::off_ui(auth_server()).await;
            if *handle.attempt.peek() != attempt {
                return;
            }
            handle.busy.set(false);
            match result {
                Ok(server) => handle.open_oneforall(server),
                Err(err) => handle.error.set(Some(err)),
            }
        });
    }

    fn open_oneforall(&mut self, server: CustomServer) {
        self.oneforall_portal.set(
            server
                .api_url
                .strip_suffix("/authlib-injector")
                .unwrap_or(&server.api_url)
                .to_owned(),
        );
        self.api.set(server.api_url);
        self.start_browser();
    }

    fn start_browser(&mut self) {
        self.cancel.peek().cancel();
        self.cancel.set(CancellationToken::new());
        let attempt = self.attempt.peek().wrapping_add(1);
        self.attempt.set(attempt);
        self.browser_approval.set(None);
        self.error.set(None);
        self.busy.set(true);
        let server = CustomServer::oneforall(&self.api.peek());
        let mut handle = self.clone();
        let cancel = self.cancel.peek().clone();
        spawn(async move {
            let result = crate::launcher::off_ui({
                let cancel = cancel.clone();
                async move {
                    let server = server?;
                    let device = tokio::select! {
                        () = cancel.cancelled() => return Ok::<_, oneclient_auth::CustomAuthError>(None),
                        result = oneclient_auth::begin_oneforall_device(&server) => result?,
                    };
                    let url = device.verification_url(&server)?.to_string();
                    Ok(Some((server, device, url)))
                }
            }).await;
            if *handle.attempt.peek() != attempt {
                return;
            }
            let (server, device, url) = match result {
                Ok(Some(payload)) => payload,
                Ok(None) => return,
                Err(error) => {
                    use oneclient_auth::CustomAuthError;
                    let message = match error {
                        CustomAuthError::Request(ref request)
                            if request.is_connect() || request.is_timeout() =>
                        {
                            "Could not reach the OneForAll account portal. Check the Drasl address in OneForAll settings."
                        }
                        CustomAuthError::Rejected(404 | 405) => {
                            "This Drasl server does not offer launcher browser sign-in. Use your Minecraft Token to continue."
                        }
                        _ => "Could not start browser sign-in. Retry or use your Minecraft Token.",
                    };
                    handle.error.set(Some(message.to_owned()));
                    handle.busy.set(false);
                    return;
                }
            };
            handle
                .browser_approval
                .set(Some((device.user_code.clone(), url.clone())));
            crate::platform::open_url(&url);
            let result = crate::launcher::off_ui(async move {
                tokio::select! {
                    () = cancel.cancelled() => None,
                    result = oneclient_auth::poll_oneforall_device(server, device) => Some(result),
                }
            })
            .await;
            if *handle.attempt.peek() != attempt {
                return;
            }
            handle.busy.set(false);
            handle.browser_approval.set(None);
            match result {
                Some(Ok(response)) => {
                    let only = (response.profiles.len() == 1).then(|| response.profiles[0].id);
                    handle.response.set(Some(response));
                    if let Some(profile) = only {
                        handle.select(profile);
                    }
                }
                Some(Err(_)) => handle.error.set(Some(
                    "Browser sign-in expired or was interrupted. Try again.".to_owned(),
                )),
                None => {}
            }
        });
    }

    fn use_manual_token(&mut self) {
        self.cancel.peek().cancel();
        self.cancel.set(CancellationToken::new());
        let attempt = self.attempt.peek().wrapping_add(1);
        self.attempt.set(attempt);
        self.busy.set(false);
        self.error.set(None);
        self.browser_approval.set(None);
        self.manual.set(true);
    }

    fn close(&mut self) {
        self.cancel.peek().cancel();
        let next = *self.attempt.peek() + 1;
        self.attempt.set(next);
        self.visible.set(false);
        self.busy.set(false);
        self.password.set(String::new());
        if *self.oneforall.peek() {
            self.username.set(String::new());
            self.api.set(String::new());
        }
        self.oneforall.set(false);
        self.response.set(None);
        self.browser_approval.set(None);
        self.server.set(None);
        self.consent.set(false);
        self.error.set(None);
    }

    fn add(&mut self) {
        if !*self.consent.peek() || *self.busy.peek() {
            return;
        }
        let api = self.api.peek().trim().to_string();
        let login = self.login_path.peek().trim().to_string();
        let refresh = self.refresh_path.peek().trim().to_string();
        let oneforall = *self.oneforall.peek();
        if !oneforall && CustomServer::new(&api, &login, &refresh).is_err() {
            return;
        }
        let user = self.username.peek().clone();
        let password = self.password.peek().clone();
        if user.is_empty() || password.is_empty() {
            return;
        }
        self.password.set(String::new());
        self.busy.set(true);
        self.server.set(None);
        self.error.set(None);
        let mut handle = self.clone();
        let attempt = *handle.attempt.peek();
        let cancel = handle.cancel.peek().clone();
        spawn(async move {
            let result = crate::launcher::off_ui(async move {
                if oneforall {
                    let server = CustomServer::oneforall(&api).map_err(|e| e.to_string())?;
                    return tokio::select! {
                        () = cancel.cancelled() => Err("Login cancelled".to_owned()),
                        result = oneclient_auth::login_oneforall_with_token(&server, user.trim(), password.trim()) =>
                            result.map_err(|_| "Could not sign in. Check the username and Minecraft Token, then try again.".to_owned()),
                    };
                }
                let state = crate::launcher::state().map_err(|e| e.to_string())?;
                let server = tokio::select! {
                    () = cancel.cancelled() => return Err("Login cancelled".to_owned()),
                    result = state.auth.discover_custom_server(&api, &login, &refresh) => result.map_err(|e| e.to_string())?,
                };
                tokio::select! {
                    () = cancel.cancelled() => Err("Login cancelled".to_owned()),
                    result = state.auth.begin_custom_login(server, &user, &password) => result.map_err(|e| e.to_string()),
                }
            }).await;
            if *handle.attempt.peek() != attempt {
                return;
            }
            match result {
                Ok(response) => {
                    let only = (response.profiles.len() == 1).then(|| response.profiles[0].id);
                    handle.server.set(Some(response.server.clone()));
                    handle.response.set(Some(response));
                    handle.busy.set(false);
                    if let Some(profile) = only {
                        handle.select(profile);
                    }
                }
                Err(error) => {
                    handle.error.set(Some(error));
                    handle.busy.set(false);
                }
            }
        });
    }

    fn select(&mut self, profile: uuid::Uuid) {
        if *self.busy.peek() {
            return;
        }
        let Some(response) = self.response.peek().clone() else {
            return;
        };
        self.busy.set(true);
        self.error.set(None);
        let mut handle = self.clone();
        let attempt = *handle.attempt.peek();
        let cancel = handle.cancel.peek().clone();
        let oneforall = *handle.oneforall.peek();
        spawn(async move {
            let result = crate::launcher::off_ui(async move {
                let state = crate::launcher::state().map_err(|e| e.to_string())?;
                if oneforall {
                    state
                        .auth
                        .finish_oneforall_login(response, profile, cancel)
                        .await
                } else {
                    state
                        .auth
                        .finish_custom_login(response, profile, cancel)
                        .await
                }
                .map_err(|e| e.to_string())
            })
            .await;
            if *handle.attempt.peek() != attempt {
                return;
            }
            match result {
                Ok(account) => {
                    crate::hooks::invalidate_auth_queries(Some(account.id)).await;
                    crate::hooks::notify_account_added(&account).await;
                    handle.close();
                }
                Err(e) => {
                    handle.error.set(Some(e));
                    handle.busy.set(false);
                }
            }
        });
    }

    pub fn popup(&self) -> Option<Element> {
        if !*self.visible.read() {
            return None;
        }
        let busy = *self.busy.read();
        let oneforall = *self.oneforall.read();
        let server = self.server.read().clone();
        let response = self.response.read().clone();
        let mut close = self.clone();
        let mut cancel = self.clone();
        let mut action = self.clone();
        let mut consent = self.consent;
        let valid = !self.username.read().is_empty() && !self.password.read().is_empty();
        let can_review = if oneforall {
            CustomServer::oneforall(&self.api.read()).is_ok()
        } else {
            CustomServer::new(
                &self.api.read(),
                &self.login_path.read(),
                &self.refresh_path.read(),
            )
            .is_ok()
        };
        let panel = if oneforall {
            device_login_panel(IconType::OneForAll)
        } else {
            rect()
                .vertical()
                .width(Size::px(480.))
                .max_width(Size::window_percent(90.))
                .spacing(12.)
                .padding(Gaps::new_all(24.))
                .corner_radius(rounded(16.))
                .background(colors::page_elevated())
                .border(border_all_color(1., colors::component_border()))
        };
        let mut form = panel.child(
            label()
                .text(if oneforall {
                    "Sign in to OneForAll"
                } else {
                    t("fork.account.custom.title")
                })
                .font_size(text_size(20.))
                .font_weight(FontWeight::SEMI_BOLD),
        );
        if let Some(response) = response {
            form = form.child(
                label()
                    .text(t("fork.account.custom.profile"))
                    .font_size(text_size(14.)),
            );
            for profile in response.profiles {
                let mut handle = self.clone();
                form = form.child(
                    Button::new()
                        .secondary()
                        .enabled(!busy)
                        .text(profile.name)
                        .on_press(move |_| handle.select(profile.id)),
                );
            }
        } else if oneforall && !*self.manual.read() {
            if let Some((code, url)) = self.browser_approval.read().clone() {
                form = form
                    .child(
                        label()
                            .text("Confirm this code in your browser.")
                            .font_size(text_size(13.))
                            .color(colors::fg_secondary()),
                    )
                    .child(device_code(code.clone()))
                    .child(copy_device_code(code));
                if url.starts_with("https://")
                    && let Ok(qr) = qrcode::QrCode::new(url.as_bytes())
                {
                    let svg = qr
                        .render::<qrcode::render::svg::Color>()
                        .min_dimensions(176, 176)
                        .build();
                    form = form.child(
                        SvgViewer::new((url.clone(), bytes::Bytes::from(svg)))
                            .width(Size::px(176.))
                            .height(Size::px(176.)),
                    );
                }
                form = form
                    .child(
                        Button::new()
                            .primary()
                            .text("Open browser")
                            .on_press(move |_| crate::platform::open_url(&url)),
                    )
                    .child(
                        label()
                            .text("Waiting for browser approval…")
                            .font_size(text_size(12.))
                            .color(colors::fg_secondary()),
                    );
            } else if busy {
                form = form.child(label().text("Starting browser sign-in…"));
            } else {
                let mut retry = self.clone();
                form = form.child(
                    Button::new()
                        .primary()
                        .enabled(!self.api.read().is_empty())
                        .text("Try again")
                        .on_press(move |_| retry.start_browser()),
                );
            }
        } else {
            form = form
                .maybe_child(oneforall.then(|| {
                    let portal = self.oneforall_portal.read().clone();
                    Button::new()
                        .secondary()
                        .text("Open account portal")
                        .on_press(move |_| crate::platform::open_url(&portal))
                        .into_element()
                }))
                .child(field(
                    if oneforall {
                        "Minecraft username"
                    } else {
                        t("fork.account.custom.username")
                    },
                    TextInput::new(self.username).enabled(!busy),
                ))
                .child(field(
                    if oneforall {
                        "Minecraft Token"
                    } else {
                        t("fork.account.custom.password")
                    },
                    TextInput::new(self.password)
                        .mode(InputMode::new_password())
                        .enabled(!busy),
                ))
                .child(field(
                    t("fork.account.custom.server"),
                    TextInput::new(self.api)
                        .enabled(!busy && !oneforall)
                        .placeholder("https://auth.example.com"),
                ))
                .maybe(!oneforall, |form| {
                    form.child(
                        rect()
                            .vertical()
                            .width(Size::fill())
                            .spacing(8.)
                            .padding(Gaps::new_all(12.))
                            .corner_radius(rounded(8.))
                            .background(colors::component_bg())
                            .child(
                                label()
                                    .text(t("fork.account.custom.options"))
                                    .font_size(text_size(14.))
                                    .font_weight(FontWeight::SEMI_BOLD),
                            )
                            .child(
                                label()
                                    .text(t("fork.account.custom.defaults"))
                                    .font_size(text_size(12.))
                                    .color(colors::fg_secondary()),
                            )
                            .child(field(
                                t("fork.account.custom.login_path"),
                                TextInput::new(self.login_path)
                                    .enabled(!busy)
                                    .placeholder("/authserver/authenticate"),
                            ))
                            .child(field(
                                t("fork.account.custom.refresh_path"),
                                TextInput::new(self.refresh_path)
                                    .enabled(!busy)
                                    .placeholder("/authserver/refresh"),
                            )),
                    )
                })
                .child(checkbox_controlled(
                    *self.consent.read(),
                    t("fork.account.custom.trust"),
                    move |()| {
                        if !busy {
                            consent.toggle();
                        }
                    },
                ))
                .child(
                    label()
                        .text(t("fork.account.custom.disclosure"))
                        .width(Size::fill())
                        .font_size(text_size(12.))
                        .color(colors::fg_secondary()),
                )
                .maybe_child(self.api.read().starts_with("http:").then(|| {
                    label()
                        .text(t("fork.account.custom.http_warning"))
                        .font_size(text_size(12.))
                        .color(colors::danger())
                        .into_element()
                }))
                .maybe_child(server.map(|server| {
                    label()
                        .text(format!("Authentication endpoint: {}", server.api_url))
                        .width(Size::fill())
                        .font_size(text_size(12.))
                        .color(colors::fg_secondary())
                        .into_element()
                }))
                .child(
                    Button::new()
                        .primary()
                        .enabled(valid && can_review && *self.consent.read() && !busy)
                        .text(if busy {
                            t("fork.account.signing_in")
                        } else {
                            t("oneclient.settings.accounts.offline.confirm")
                        })
                        .child(Icon::new(IconType::CodeSnippet02).size(16.))
                        .on_press(move |_| action.add()),
                );
        }
        if oneforall && self.response.read().is_none() && !self.api.read().is_empty() {
            let is_manual = *self.manual.read();
            let mut handle = self.clone();
            form = form.child(checkbox_controlled(
                is_manual,
                "Use Minecraft Token",
                move |()| {
                    if is_manual {
                        handle.password.set(String::new());
                        handle.manual.set(false);
                        handle.start_browser();
                    } else {
                        handle.use_manual_token();
                    }
                },
            ));
        }
        form = form
            .maybe_child(self.error.read().clone().map(|e| {
                label()
                    .text(e)
                    .font_size(text_size(12.))
                    .color(colors::danger())
                    .into_element()
            }))
            .child(
                Button::new()
                    .ghost()
                    .text(t("oneclient.common.cancel"))
                    .on_press(move |_| cancel.close()),
            );
        Some(
            OverlayPopup::new()
                .on_close(move |()| close.close())
                .child(
                    rect()
                        .width(Size::window_percent(100.))
                        .height(Size::window_percent(100.))
                        .center()
                        .child(
                            ScrollView::new()
                                .width(Size::px(if oneforall { 420. } else { 480. }))
                                .max_width(Size::window_percent(90.))
                                .height(Size::Inner)
                                .max_height(Size::window_percent(90.))
                                .child(form),
                        ),
                )
                .into_element(),
        )
    }
}

fn field(name: &str, input: TextInput) -> impl IntoElement {
    rect()
        .vertical()
        .width(Size::fill())
        .spacing(6.)
        .child(
            label()
                .text(name.to_string())
                .font_size(text_size(12.))
                .color(colors::fg_secondary()),
        )
        .child(input)
}
