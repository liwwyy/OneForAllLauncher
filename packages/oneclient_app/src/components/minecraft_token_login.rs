use bytes::Bytes;
use freya::prelude::*;
use oneclient_auth::{AuthError, MinecraftTokenInput, TokenPreview};
use oneclient_net::AccountProxy;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::components::{
    Avatar, Button, Icon, IconType, OverlayPopup, ProxyFields, Segment, SegmentedControl,
    TextInput, account_preview, checkbox_labeled, use_proxy_fields,
};
use crate::i18n::t;
use crate::theme::{colors, rounded, text_size};
use crate::ui::border_all_color;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoginMode {
    Add,
    Replace(Uuid),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Token,
    File,
}

#[derive(Clone)]
struct Preview {
    id: Uuid,
    name: String,
    skin: Option<Bytes>,
}
impl From<TokenPreview> for Preview {
    fn from(p: TokenPreview) -> Self {
        Self {
            id: p.id,
            name: p.name,
            skin: p.skin.map(Bytes::from),
        }
    }
}

// Kept in memory for this popup only. Never log or persist this key.
#[derive(PartialEq, Eq)]
struct PreviewRequest {
    token: String,
    uuid: Option<Uuid>,
    proxy: Option<AccountProxy>,
    expired: bool,
}

#[derive(Clone, Copy)]
pub struct MinecraftTokenLogin {
    mode: State<Option<LoginMode>>,
    input: State<String>,
    refresh: State<String>,
    client_id: State<String>,
    expiry: State<String>,
    expected_uuid: State<Option<Uuid>>,
    advanced: State<bool>,
    source: State<Source>,
    file: State<Option<String>>,
    remember: State<bool>,
    proxy: ProxyFields,
    preview: State<Option<Preview>>,
    pending: State<bool>,
    checking: State<bool>,
    preview_failed: State<bool>,
    error: State<Option<String>>,
    cancel: State<CancellationToken>,
    preview_cancel: State<CancellationToken>,
    preview_request: State<Option<PreviewRequest>>,
}

pub fn use_minecraft_token_login() -> MinecraftTokenLogin {
    let login = MinecraftTokenLogin {
        mode: use_state(|| None),
        input: use_state(String::new),
        refresh: use_state(String::new),
        client_id: use_state(|| oneclient_common::constants::MICROSOFT_CLIENT_ID.into()),
        expiry: use_state(String::new),
        expected_uuid: use_state(|| None),
        advanced: use_state(|| false),
        source: use_state(|| Source::Token),
        file: use_state(|| None),
        remember: use_state(|| false),
        proxy: use_proxy_fields(),
        preview: use_state(|| None),
        pending: use_state(|| false),
        checking: use_state(|| false),
        preview_failed: use_state(|| false),
        error: use_state(|| None),
        cancel: use_state(CancellationToken::new),
        preview_cancel: use_state(CancellationToken::new),
        preview_request: use_state(|| None),
    };
    use_drop(move || {
        login.cancel.peek().cancel();
        login.preview_cancel.peek().cancel();
    });
    let mut observer = login;
    use_side_effect(move || observer.schedule_preview());
    login
}

impl MinecraftTokenLogin {
    pub fn add_button(&self, icon_size: f32) -> Button {
        let mut login = *self;
        Button::new()
            .secondary()
            .on_press(move |_| login.open(LoginMode::Add))
            .child(Icon::new(IconType::CodeSnippet02).size(icon_size))
            .text(t("fork.account.minecraft_token.add"))
    }
    pub fn replace(&mut self, id: Uuid) {
        self.open(LoginMode::Replace(id));
        let mut login = *self;
        spawn(async move {
            let Ok(state) = crate::launcher::state() else {
                return;
            };
            let Some(account) = state.auth.get_account(id).await else {
                return;
            };
            if *login.mode.peek() != Some(LoginMode::Replace(id)) {
                return;
            }
            login.proxy.set(account.proxy.as_ref());
            login.remember.set(state.auth.is_remembered(id).await);
            login.expected_uuid.set(Some(account.game_id()));
            login.advanced.set(!account.refresh_token.is_empty());
            login.refresh.set(account.refresh_token.clone());
            if account.expires != chrono::DateTime::<chrono::Utc>::MAX_UTC {
                login.expiry.set(account.expires.to_rfc3339());
            }
            login.input.set(account.access_token);
        });
    }

    fn open(&mut self, mode: LoginMode) {
        self.close();
        self.cancel.set(CancellationToken::new());
        self.mode.set(Some(mode));
    }
    fn close(&mut self) {
        self.cancel.peek().cancel();
        self.preview_cancel.peek().cancel();
        self.preview_request.set(None);
        self.mode.set(None);
        self.input.set(String::new());
        self.refresh.set(String::new());
        self.expiry.set(String::new());
        self.expected_uuid.set(None);
        self.advanced.set(false);
        self.client_id
            .set(oneclient_common::constants::MICROSOFT_CLIENT_ID.into());
        self.source.set(Source::Token);
        self.file.set(None);
        self.preview.set(None);
        self.remember.set(false);
        self.proxy.set(None);
        self.pending.set(false);
        self.checking.set(false);
        self.preview_failed.set(false);
        self.error.set(None);
    }

    fn credentials(&self) -> Result<MinecraftTokenInput, AuthError> {
        let input = self.input.read().clone();
        let refresh = self.refresh.read().clone();
        let client_id = self.client_id.read().clone();
        let expiry = self.expiry.read().clone();
        let expected = *self.expected_uuid.read();
        let mut parsed = if input.trim().is_empty() {
            MinecraftTokenInput::default()
        } else {
            MinecraftTokenInput::parse(&input)?
        };
        if !refresh.trim().is_empty() {
            parsed.refresh_token = refresh.trim().into();
            parsed.client_id = Some(client_id.trim().into());
        }
        if !expiry.trim().is_empty() {
            parsed.expires_at = Some(
                expiry
                    .parse()
                    .map_err(|_| AuthError::InvalidMinecraftToken)?,
            );
        }
        if let Some(expected) = expected {
            if parsed.uuid.is_some_and(|id| id != expected) {
                return Err(AuthError::MinecraftTokenProfileMismatch);
            }
            parsed.uuid = Some(expected);
        }
        parsed.validate()?;
        Ok(parsed)
    }

    fn schedule_preview(&mut self) {
        if self.mode.read().is_none() {
            return;
        }
        let input = self.credentials();
        let proxy = self.proxy.value();
        if *self.pending.peek() {
            return;
        }
        let request = match (input, proxy) {
            (Ok(input), Ok(proxy)) if !input.access_token.is_empty() => Ok(PreviewRequest {
                token: input.access_token,
                uuid: input.uuid,
                proxy,
                expired: input.expires_at.is_some_and(|expiry| expiry <= chrono::Utc::now()),
            }),
            (Ok(_), Ok(_)) => Err(None),
            (Err(_), _) if self.input.peek().trim().is_empty() => Err(None),
            (Err(error), _) => Err(Some(token_error(&error))),
            (_, Err(error)) => Err(Some(error.into())),
        };
        if let Ok(request) = &request
            && self.preview_request.peek().as_ref() == Some(request)
        {
            return;
        }

        self.preview_cancel.peek().cancel();
        self.preview_request.set(None);
        self.preview.set(None);
        self.checking.set(false);
        self.preview_failed.set(false);
        self.error.set(None);
        let request = match request {
            Ok(request) => request,
            Err(error) => {
                self.error.set(error);
                return;
            }
        };
        let expired = request.expired;
        let input = MinecraftTokenInput {
            access_token: request.token.clone(),
            uuid: request.uuid,
            ..Default::default()
        };
        let proxy = request.proxy.clone();
        self.preview_request.set(Some(request));
        if expired {
            self.error.set(Some(t("fork.account.minecraft_token.expired").into()));
            return;
        }
        let cancel = CancellationToken::new();
        self.preview_cancel.set(cancel.clone());
        self.checking.set(true);
        let mut login = *self;
        spawn(async move {
            let task = cancel.clone();
            let result = crate::launcher::off_ui(async move {
                tokio::select! {
                    () = task.cancelled() => Err(AuthError::LoginCancelled),
                    result = async {
                        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                        let state = crate::launcher::state().map_err(|_| AuthError::MinecraftTokenUnavailable)?;
                        tokio::time::timeout(
                            std::time::Duration::from_secs(35),
                            state.auth.preview_minecraft_token(&input, proxy.as_ref()),
                        )
                        .await
                        .map_err(|_| AuthError::MinecraftTokenUnavailable)?
                    } => result,
                }
            }).await;
            if cancel.is_cancelled() {
                return;
            }
            login.checking.set(false);
            match result {
                Ok(profile) => login.preview.set(Some(profile.into())),
                Err(error) => {
                    login.preview_failed.set(true);
                    login.error.set(Some(token_error(&error)));
                }
            }
        });
    }

    fn read_file(&mut self, path: std::path::PathBuf) {
        let mut login = *self;
        let cancel = self.cancel.peek().clone();
        spawn(async move {
            let result = crate::launcher::off_ui(async move {
                use tokio::io::AsyncReadExt;
                let mut file = tokio::fs::File::open(path)
                    .await
                    .map_err(|_| "Could not read token file.")?;
                let mut bytes = Vec::new();
                (&mut file)
                    .take(65537)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|_| "Could not read token file.")?;
                if bytes.len() > 65536 {
                    return Err("Token file is too large.");
                }
                String::from_utf8(bytes).map_err(|_| "Token file must contain UTF-8 text.")
            })
            .await;
            if cancel.is_cancelled() {
                return;
            }
            match result {
                Ok(contents) => match MinecraftTokenInput::parse(&contents) {
                    Ok(parsed) => {
                        login.input.set(parsed.access_token);
                        login
                            .advanced
                            .set(!parsed.refresh_token.is_empty() || parsed.expires_at.is_some());
                        login.refresh.set(parsed.refresh_token);
                        login.client_id.set(parsed.client_id.unwrap_or_else(|| {
                            oneclient_common::constants::MICROSOFT_CLIENT_ID.into()
                        }));
                        login.expiry.set(
                            parsed
                                .expires_at
                                .map_or_else(String::new, |expiry| expiry.to_rfc3339()),
                        );
                        if !matches!(*login.mode.peek(), Some(LoginMode::Replace(_))) {
                            login.expected_uuid.set(parsed.uuid);
                        }
                        login
                            .file
                            .set(Some(t("fork.account.minecraft_token.file_loaded").into()));
                        login.source.set(Source::File);
                    }
                    Err(error) => login.error.set(Some(token_error(&error))),
                },
                Err(error) => login.error.set(Some(error.into())),
            }
        });
    }
    fn check_refresh(&mut self) {
        let (Ok(input), Ok(proxy)) = (self.credentials(), self.proxy.value()) else {
            return;
        };
        if input.refresh_token.is_empty() {
            return;
        }
        let replace = match *self.mode.peek() {
            Some(LoginMode::Replace(id)) => Some(id),
            _ => None,
        };
        let cancel = self.cancel.peek().clone();
        self.pending.set(true);
        self.error.set(None);
        let mut login = *self;
        spawn(async move {
            let result = crate::launcher::off_ui(async move {
                let state =
                    crate::launcher::state().map_err(|_| AuthError::MinecraftTokenUnavailable)?;
                state
                    .auth
                    .verify_minecraft_token_import(&input, proxy.as_ref(), replace)
                    .await
            })
            .await;
            if cancel.is_cancelled() {
                return;
            }
            login.pending.set(false);
            match result {
                Ok(account) => {
                    login.expected_uuid.set(Some(account.game_id()));
                    login.input.set(account.access_token);
                    login.refresh.set(account.refresh_token);
                    login.expiry.set(account.expires.to_rfc3339());
                }
                Err(error) => login.error.set(Some(token_error(&error))),
            }
        });
    }

    fn submit(&mut self, mode: LoginMode) {
        if *self.pending.peek() || self.preview.peek().is_none() {
            return;
        }
        let (mut input, proxy) = match (self.credentials(), self.proxy.value()) {
            (Ok(input), Ok(proxy)) => (input, proxy),
            (Err(error), _) => {
                self.error.set(Some(token_error(&error)));
                return;
            }
            (_, Err(error)) => {
                self.error.set(Some(error.into()));
                return;
            }
        };
        input.uuid = self.preview.peek().as_ref().map(|profile| profile.id);
        self.preview_cancel.peek().cancel();
        self.checking.set(false);
        self.pending.set(true);
        self.error.set(None);
        let replace = match mode {
            LoginMode::Add => None,
            LoginMode::Replace(id) => Some(id),
        };
        let remember = *self.remember.peek();
        let cancel = self.cancel.peek().clone();
        let task_cancel = cancel.clone();
        let mut login = *self;
        spawn(async move {
            let result = crate::launcher::off_ui(async move {
                let state =
                    crate::launcher::state().map_err(|_| AuthError::MinecraftTokenUnavailable)?;
                state
                    .auth
                    .add_minecraft_token(input, proxy, replace, remember, task_cancel)
                    .await
            })
            .await;
            if let Ok(account) = &result {
                crate::hooks::invalidate_auth_queries(Some(account.id)).await;
                oneclient_polyplus::account_credentials_changed(account.id).await;
            }
            if cancel.is_cancelled() {
                return;
            }
            match result {
                Ok(_) => login.close(),
                Err(error) => {
                    login.pending.set(false);
                    login.error.set(Some(token_error(&error)));
                }
            }
        });
    }

    pub fn popup(&self) -> Option<Element> {
        let mode = (*self.mode.read())?;
        let pending = *self.pending.read();
        let checking = *self.checking.read();
        let source = *self.source.read();
        let valid = self.credentials().is_ok() && self.proxy.value().is_ok();
        let enabled = !pending
            && !checking
            && valid
            && self.preview.read().is_some()
            && (source != Source::File || self.file.read().is_some());
        let can_refresh = !pending
            && !checking
            && valid
            && self
                .credentials()
                .is_ok_and(|input| !input.refresh_token.is_empty());
        let title = match mode {
            LoginMode::Add => t("fork.account.minecraft_token.add"),
            LoginMode::Replace(_) => t("fork.account.minecraft_token.replace"),
        };
        let mut close = *self;
        let mut cancel = *self;
        let mut submit = *self;
        let mut enter = *self;
        let mut pick = *self;
        let mut drop = *self;
        let mut verify_refresh = *self;
        let mut retry = *self;
        let can_retry = !pending
            && !checking
            && valid
            && *self.preview_failed.read();
        let preview = self.preview.read().clone();
        let error = self.error.read().clone();
        Some(OverlayPopup::new().a11y_label(title).on_close(move |_| close.close())
            .child(rect().width(Size::window_percent(100.)).height(Size::window_percent(100.)).center()
                .child(ScrollView::new().width(Size::px(480.)).max_width(Size::window_percent(90.))
                    .height(Size::Inner).max_height(Size::window_percent(90.))
                    .child(rect().vertical().width(Size::fill()).spacing(12.).padding(Gaps::new_all(24.))
                        .corner_radius(rounded(16.)).background(colors::page_elevated()).border(border_all_color(1., colors::component_border()))
                        .on_file_drop(move |e: Event<FileEventData>| {
                            e.stop_propagation();
                            if pending { return; }
                            if let Some(path) = e.file_paths.first() { drop.read_file(path.clone()); }
                        })
                        .child(label().text(title).font_size(text_size(20.)).font_weight(FontWeight::SEMI_BOLD))
                        .child(label().text(t("fork.account.minecraft_token.hint")).color(colors::fg_secondary()))
                        .child(self.proxy.panel(pending))
                        .maybe_child(preview.map(|p| account_preview(p.name, p.id, Avatar::new(p.id.to_string()).preview_skin(p.skin))))
                        .maybe_child(checking.then(|| label().text(t("fork.account.minecraft_token.checking")).color(colors::fg_secondary())))
                        .child(SegmentedControl::new(self.source).disabled(pending)
                            .segment(Segment::new(Source::Token).icon(IconType::CodeSnippet02).label(t("fork.account.minecraft_token.source.token")))
                            .segment(Segment::new(Source::File).icon(IconType::Folder).label(t("fork.account.minecraft_token.source.file"))))
                        .child(match source {
                            Source::Token => TextInput::new(self.input).mode(InputMode::new_password()).placeholder(t("fork.account.minecraft_token.field")).enabled(!pending).on_submit(move |_| enter.submit(mode)).into_element(),
                            Source::File => rect().horizontal().width(Size::fill()).cross_align(Alignment::Center).spacing(8.)
                                .child(Button::new().secondary().child(Icon::new(IconType::Folder).size(14.)).text(t("oneclient.wardrobe.add_skin.choose_file")).enabled(!pending)
                                    .on_press(move |_| { spawn(async move {
                                        if let Some(handle) = rfd::AsyncFileDialog::new().add_filter("Token files", &["txt","json"]).pick_file().await { pick.read_file(handle.path().to_path_buf()); }
                                    }); }))
                                .child(label().text(self.file.read().clone().unwrap_or_else(|| t("oneclient.wardrobe.add_skin.no_file").into())).color(colors::fg_secondary())).into_element(),
                        })
                        .child(checkbox_labeled(self.advanced, t("fork.account.minecraft_token.advanced")))
                        .maybe_child((*self.advanced.read()).then(|| rect().vertical().width(Size::fill()).spacing(8.)
                            .child(TextInput::new(self.refresh).mode(InputMode::new_password()).enabled(!pending).placeholder(t("fork.account.minecraft_token.refresh")))
                            .child(TextInput::new(self.client_id).enabled(!pending).placeholder(t("fork.account.minecraft_token.client")))
                            .child(TextInput::new(self.expiry).enabled(!pending).placeholder(t("fork.account.minecraft_token.expiry")))
                            .maybe_child(can_refresh.then(|| Button::new().secondary().text(t("fork.account.minecraft_token.verify_refresh")).on_press(move |_| verify_refresh.check_refresh())))))
                        .child(checkbox_labeled(self.remember, t("fork.account.minecraft_token.remember")))
                        .maybe_child(error.map(|message| rect().vertical().spacing(6.)
                            .child(label().text(message).color(colors::danger()))
                            .maybe_child(can_retry.then(|| Button::new().secondary()
                                .text(t("fork.account.minecraft_token.retry"))
                                .on_press(move |_| {
                                    retry.preview_request.set(None);
                                    retry.schedule_preview();
                                })))))
                        .child(rect().horizontal().spacing(8.)
                            .child(Button::new().secondary().text(t("oneclient.common.cancel")).on_press(move |_| cancel.close()))
                            .child(Button::new().primary().text(if pending { t("fork.account.minecraft_token.checking") } else { title }).enabled(enabled).on_press(move |_| submit.submit(mode))))))).into_element())
    }
}

fn token_error(error: &AuthError) -> String {
    match error {
        AuthError::InvalidMinecraftToken => t("fork.account.minecraft_token.invalid").into(),
        AuthError::MinecraftTokenRejected => t("fork.account.minecraft_token.rejected").into(),
        AuthError::MinecraftTokenNoProfile => t("fork.account.minecraft_token.no_profile").into(),
        AuthError::MinecraftTokenProfileMismatch => {
            t("fork.account.minecraft_token.mismatch").into()
        }
        AuthError::MinecraftTokenUnavailable => {
            t("fork.account.minecraft_token.unavailable").into()
        }
        other => other.to_string(),
    }
}
