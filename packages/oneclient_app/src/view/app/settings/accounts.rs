use chrono::{DateTime, Utc};
use freya::animation::{AnimNum, Function, OnFinish, use_animation};
use freya::prelude::*;
use oneclient_auth::{AccountKind, MinecraftAccount};
use uuid::Uuid;

use super::{section_header, settings_page};
use crate::Route;
use crate::components::{
    AccountProxyEditor, Avatar, Button, CustomLogin, ElybyLogin, Icon, IconType, MicrosoftLogin,
    MinecraftTokenLogin, OfflineLogin, OverlayPopup, PlayerModel, TextInput,
    use_account_proxy_editor, use_custom_login, use_elyby_login, use_microsoft_login,
    use_minecraft_token_login, use_offline_login,
};
use crate::hooks::{
    RefreshAccountKeys, RemoveAccountKeys, SetDefaultAccountKeys, try_accounts,
    try_default_account, use_accounts, use_current_account, use_refresh_account,
    use_remove_account, use_set_default_account,
};
use crate::i18n::t;
use crate::layout::SearchItem;
use crate::theme::{colors, rounded, text_size};
use crate::ui::border_all_color;

/// The shader scales the model off `res.y` alone so height makes the player bigger width only needs to clear the arms
const MODEL_WIDTH_PX: f32 = 160.;
const MODEL_HEIGHT_PX: f32 = 264.;

const AVATAR_SIZE_PX: f32 = 36.;

#[derive(PartialEq)]
pub struct SettingsAccounts;

impl Component for SettingsAccounts {
    fn render(&self) -> impl IntoElement {
        let accounts_query = use_accounts();
        let default_query = use_current_account();

        let msa = use_microsoft_login();
        let elyby = use_elyby_login();
        let custom = use_custom_login();
        let minecraft_token = use_minecraft_token_login();
        let proxy_editor = use_account_proxy_editor();
        let oneforall = use_custom_login();
        let set_default = use_set_default_account();
        let remove = use_remove_account();
        let refresh = use_refresh_account();

        let offline = use_offline_login();
        let editing = use_state(|| None::<(Uuid, AccountKind, String)>);
        let accounts = try_accounts(&accounts_query).unwrap_or_default();
        let default_account = try_default_account(&default_query);
        let default_id = default_account.as_ref().map(|a| a.id);

        let mut rows: Vec<Element> = accounts
            .iter()
            .map(|account| {
                AccountRow {
                    id: account.id,
                    username: account.username.clone(),
                    kind: account.kind,
                    expires: account.expires,
                    skin_key: account.skin_profile_key(),
                    signed_out: account.needs_sign_in(),
                    is_default: Some(account.id) == default_id,
                    set_default,
                    remove,
                    refresh,
                    sign_in: msa.clone(),
                    minecraft_token,
                    proxy_editor,
                    proxy: account.proxy.clone(),
                    editing,
                }
                .into_element()
            })
            .collect();
        if rows.is_empty() {
            rows.push(empty_state());
        }

        settings_page()
            .child(hero(
                default_account,
                msa.clone(),
                elyby.clone(),
                custom.clone(),
                oneforall.clone(),
                offline.clone(),
                &minecraft_token,
            ))
            .child(section_header(t(
                "oneclient.settings.accounts.section.your_accounts",
            )))
            .children(rows)
            .maybe_child(offline.popup())
            .maybe_child(msa.popup())
            .maybe_child(elyby.popup())
            .maybe_child(custom.popup())
            .maybe_child(minecraft_token.popup())
            .maybe_child(proxy_editor.popup())
            .maybe_child(editing.read().clone().map(|(id, kind, name)| {
                RenameAccount { id, kind, name, editing }
            }))
            .maybe_child(oneforall.popup())
            .into_element()
    }
}

fn hero(
    account: Option<MinecraftAccount>,
    msa: MicrosoftLogin,
    elyby: ElybyLogin,
    custom: CustomLogin,
    oneforall: CustomLogin,
    offline: OfflineLogin,
    minecraft_token: &MinecraftTokenLogin,
) -> impl IntoElement {
    let microsoft_pending = msa.pending;
    let elyby_pending = elyby.pending;
    let error = msa.error.clone();
    let elyby_error = elyby.error.clone();
    let on_open_offline = move |_| offline.open();
    let on_add_microsoft = move |_| msa.start();
    let on_add_elyby = move |_| elyby.start();
    let on_add_custom = move |_| custom.open();
    let (name, subtitle) = match &account {
        Some(account) if account.needs_sign_in() => (
            account.username.clone(),
            t("oneclient.settings.accounts.hero.signed_out"),
        ),
        Some(account) => (account.username.clone(), kind_label(account.kind)),
        None => (
            t("oneclient.settings.accounts.hero.no_account").to_string(),
            t("oneclient.settings.accounts.hero.no_account_hint"),
        ),
    };

    rect()
        .horizontal()
        .width(Size::fill())
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(16.)
        .padding(Gaps::new_all(16.))
        .corner_radius(rounded(12.))
        .background(colors::page_elevated())
        .child(model_frame(
            account.as_ref().map(|account| account.skin_profile_key()),
        ))
        .child(
            rect()
                .vertical()
                .width(Size::flex(1.0))
                .spacing(16.)
                .child(
                    rect()
                        .vertical()
                        .width(Size::fill())
                        .spacing(2.)
                        .child(
                            label()
                                .text(t("oneclient.settings.accounts.hero.active_account"))
                                .font_size(text_size(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .color(colors::fg_secondary()),
                        )
                        .child(
                            label()
                                .text(name)
                                .font_size(text_size(24.))
                                .font_weight(FontWeight::SEMI_BOLD)
                                .max_lines(1)
                                .color(colors::fg_primary()),
                        )
                        .child(
                            label()
                                .text(subtitle)
                                .font_size(text_size(12.))
                                .color(colors::fg_secondary()),
                        ),
                )
                .child(
                    rect()
                        .vertical()
                        .width(Size::fill())
                        .spacing(8.)
                        .child(
                            // Keep all account providers together, wrapping at narrow widths.
                            rect()
                                .horizontal()
                                .width(Size::fill())
                                .content(Content::wrap_spacing(8.))
                                .spacing(8.)
                                .child(
                                    Button::new()
                                        .primary()
                                        .enabled(!microsoft_pending)
                                        .on_press(on_add_microsoft)
                                        .child(Icon::new(IconType::Globe01).size(16.))
                                        .text(if microsoft_pending {
                                            t("oneclient.settings.accounts.signing_in")
                                        } else {
                                            t("oneclient.settings.accounts.add_microsoft")
                                        }),
                                )
                                .child(
                                    Button::new()
                                        .secondary()
                                        .on_press(on_open_offline)
                                        .child(Icon::new(IconType::Offline).size(16.))
                                        .text(t("oneclient.settings.accounts.add_offline")),
                                )
                                .child(
                                    Button::new()
                                        .secondary()
                                        .enabled(!elyby_pending)
                                        .on_press(on_add_elyby)
                                        .child(Icon::new(IconType::Elyby).size(16.))
                                        .text(if elyby_pending {
                                            t("fork.account.signing_in")
                                        } else {
                                            t("fork.account.elyby.add")
                                        }),
                                )
                                .child(oneforall.oneforall_button(16.))
                                .child(
                                    Button::new()
                                        .secondary()
                                        .on_press(on_add_custom)
                                        .child(Icon::new(IconType::CodeSnippet02).size(16.))
                                        .text(t("fork.account.custom.add")),
                                )
                                .child(minecraft_token.add_button(16.)),
                        )
                        .map(error, |el, msg| {
                            el.child(hint_line(IconType::AlertTriangle, msg, colors::danger()))
                        })
                        .map(elyby_error, |el, msg| {
                            el.child(hint_line(IconType::AlertTriangle, msg, colors::danger()))
                        }),
                ),
        )
        .into_element()
}

fn model_frame(id: Option<String>) -> impl IntoElement {
    rect()
        .vertical()
        .cross_align(Alignment::Center)
        .spacing(6.)
        .child(
            rect()
                .width(Size::px(MODEL_WIDTH_PX))
                .height(Size::px(MODEL_HEIGHT_PX))
                .center()
                .overflow(Overflow::Clip)
                .corner_radius(rounded(12.))
                .background(colors::component_bg())
                .border(border_all_color(1., colors::component_border()))
                .child(match id.clone() {
                    Some(id) => PlayerModel::new(id)
                        .yaw(-0.5)
                        .width(Size::fill())
                        .height(Size::fill())
                        .into_element(),
                    None => Icon::new(IconType::Users01)
                        .size(28.)
                        .color(colors::fg_secondary())
                        .into_element(),
                }),
        )
        .maybe_child(id.map(|_| {
            label()
                .text(t("oneclient.settings.accounts.drag_to_rotate"))
                .font_size(text_size(10.))
                .color(colors::fg_secondary())
                .into_element()
        }))
        .into_element()
}

/// Sits in whatever is left of the hero beside the model so the text must wrap
fn hint_line(icon: IconType, text: String, color: Color) -> impl IntoElement {
    rect()
        .horizontal()
        .width(Size::fill())
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(6.)
        .child(Icon::new(icon).size(13.).color(color))
        .child(
            label()
                .text(text)
                .font_size(text_size(12.))
                .width(Size::flex(1.0))
                .color(color),
        )
        .into_element()
}

const REFRESH_SPIN_TIME: u64 = 800;

const REFRESHING_OPACITY: f32 = 0.7;

/// Only the identity half fades the sign-in and remove buttons stay crisp
const SIGNED_OUT_OPACITY: f32 = 0.45;

struct AccountRow {
    id: Uuid,
    username: String,
    kind: AccountKind,
    expires: DateTime<Utc>,
    skin_key: String,
    signed_out: bool,
    is_default: bool,
    set_default: crate::hooks::UseSetDefaultAccount,
    remove: crate::hooks::UseRemoveAccount,
    refresh: crate::hooks::UseRefreshAccount,
    sign_in: MicrosoftLogin,
    minecraft_token: MinecraftTokenLogin,
    proxy_editor: AccountProxyEditor,
    proxy: Option<oneclient_net::AccountProxy>,
    editing: State<Option<(Uuid, AccountKind, String)>>,
}

impl PartialEq for AccountRow {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.username == other.username
            && self.kind == other.kind
            && self.proxy == other.proxy
            && self.skin_key == other.skin_key
            && self.expires == other.expires
            && self.signed_out == other.signed_out
            && self.is_default == other.is_default
            && self.sign_in.pending == other.sign_in.pending
    }
}

impl Component for AccountRow {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.id)
    }

    fn render(&self) -> impl IntoElement {
        let id = self.id;
        let mut editing = self.editing;
        let editable = matches!(
            self.kind,
            AccountKind::Offline | AccountKind::OneForAll | AccountKind::MinecraftToken
        );
        let edit_account = (id, self.kind, self.username.clone());
        let is_default = self.is_default;
        let set_default = self.set_default;
        let remove = self.remove;
        let refresh = self.refresh;

        let is_online = self.kind != AccountKind::Offline;
        let is_microsoft = self.kind == AccountKind::Microsoft;
        let is_minecraft_token = self.kind == AccountKind::MinecraftToken;
        let is_oneforall = self.kind == AccountKind::OneForAll;
        let signed_out = (is_microsoft || is_minecraft_token || is_oneforall) && self.signed_out;
        let mut minecraft_token = self.minecraft_token;
        let mut proxy_editor = self.proxy_editor;
        let proxy = self.proxy.clone();
        // A signed-out entry has no token left to call expired
        let expired = is_online && !signed_out && self.expires <= Utc::now();
        let identity_opacity = if signed_out { SIGNED_OUT_OPACITY } else { 1. };
        let sign_in = self.sign_in.clone();

        let mut refreshing = use_state(|| false);
        let is_refreshing = *refreshing.read();

        let spin = use_animation(|conf| {
            conf.on_finish(OnFinish::restart());
            AnimNum::new(0., 360.)
                .time(REFRESH_SPIN_TIME)
                .function(Function::Linear)
        });

        use_side_effect_with_deps(&is_refreshing, move |&is_refreshing| {
            let mut spin = spin;
            if is_refreshing {
                spin.start();
            } else {
                spin.reset();
            }
        });

        let rotation = if is_refreshing {
            spin.get().value()
        } else {
            0.
        };

        let border_color = if signed_out {
            colors::component_border()
        } else if expired {
            colors::danger()
        } else if is_default {
            colors::brand()
        } else {
            colors::component_border()
        };

        rect()
            .horizontal()
            .width(Size::fill())
            .cross_align(Alignment::Center)
            .content(Content::Flex)
            .spacing(12.)
            .padding(Gaps::new_all(12.))
            .corner_radius(rounded(12.))
            .background(colors::page_elevated())
            .border(border_all_color(1., border_color))
            .opacity(if is_refreshing {
                REFRESHING_OPACITY
            } else {
                1.
            })
            .a11y_role(AccessibilityRole::Button)
            .maybe(!is_default && (!signed_out || is_oneforall), |el| {
                el.cursor(CursorIcon::Pointer)
                    .on_press(move |_| set_default.mutate(SetDefaultAccountKeys { id: Some(id) }))
            })
            .child(
                rect().opacity(identity_opacity).child(
                    Avatar::new(self.skin_key.clone())
                        .width(Size::px(AVATAR_SIZE_PX))
                        .height(Size::px(AVATAR_SIZE_PX)),
                ),
            )
            .child(
                rect()
                    .vertical()
                    .width(Size::flex(1.0))
                    .spacing(4.)
                    .opacity(identity_opacity)
                    .child(
                        rect()
                            .horizontal()
                            .cross_align(Alignment::Center)
                            .spacing(6.)
                            .child(
                                label()
                                    .text(self.username.clone())
                                    .font_size(text_size(15.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .max_lines(1)
                                    .color(colors::fg_primary()),
                            )
                            .maybe_child(is_default.then(default_badge))
                            .maybe_child(expired.then(expired_badge))
                            .maybe_child(signed_out.then(signed_out_badge)),
                    )
                    // The kind rides with the id a third badge and a full uuid do not both fit
                    .child(
                        label()
                            .text(if signed_out && !is_minecraft_token {
                                t("oneclient.settings.accounts.session_expired").to_string()
                            } else {
                                format!("{} · {id}", kind_label(self.kind))
                            })
                            .font_size(text_size(11.))
                            .max_lines(1)
                            .color(colors::fg_secondary()),
                    ),
            )
            .maybe_child((is_microsoft && signed_out).then(|| {
                let pending = sign_in.pending;
                Button::new()
                    .secondary()
                    .enabled(!pending)
                    .tooltip(t("oneclient.settings.accounts.sign_in_again"))
                    .on_press(move |e: Event<PressEventData>| {
                        e.stop_propagation();
                        sign_in.start_for(Some(id));
                    })
                    .child(Icon::new(IconType::Globe01).size(16.))
                    .text(if pending {
                        t("oneclient.settings.accounts.signing_in")
                    } else {
                        t("oneclient.settings.accounts.sign_in")
                    })
                    .into_element()
            }))
            .maybe_child((is_online && !signed_out && !is_minecraft_token).then(|| {
                Button::new()
                    .ghost()
                    .icon()
                    .tooltip(t("oneclient.settings.accounts.refresh"))
                    .on_press(move |e: Event<PressEventData>| {
                        e.stop_propagation();
                        if *refreshing.peek() {
                            return;
                        }
                        refreshing.set(true);
                        spawn(async move {
                            refresh.mutate_async(RefreshAccountKeys { id }).await;
                            refreshing.set(false);
                        });
                    })
                    .child(
                        rect().rotate(rotation).child(
                            Icon::new(IconType::RefreshCw01)
                                .size(18.)
                                .color(if expired {
                                    colors::danger()
                                } else {
                                    colors::fg_secondary()
                                }),
                        ),
                    )
                    .into_element()
            }))
            .child(
                Button::new()
                    .ghost()
                    .icon()
                    .enabled(editable && (!self.signed_out || is_minecraft_token))
                    .tooltip(t("oneclient.common.edit"))
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        if is_minecraft_token {
                            minecraft_token.replace(id);
                        } else {
                            editing.set(Some(edit_account.clone()));
                        }
                    })
                    .child(
                        Icon::new(IconType::Pencil01)
                            .size(18.)
                            .color(colors::fg_secondary()),
                    ),
            )
            .maybe_child(is_minecraft_token.then(|| {
                Button::new()
                    .ghost()
                    .icon()
                    .tooltip(t("fork.account.proxy.title"))
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        proxy_editor.open(id, proxy.as_ref());
                    })
                    .child(Icon::new(IconType::Globe02).size(18.).color(colors::fg_secondary()))
            }))
            .child(
                Button::new()
                    .ghost()
                    .icon()
                    .tooltip(t("oneclient.settings.accounts.remove"))
                    .on_press(move |e: Event<PressEventData>| {
                        e.stop_propagation();
                        remove.mutate(RemoveAccountKeys { id });
                    })
                    .child(
                        Icon::new(IconType::Trash01)
                            .size(18.)
                            .color(colors::fg_secondary()),
                    ),
            )
            .into_element()
    }
}

#[derive(PartialEq)]
struct RenameAccount {
    id: Uuid,
    kind: AccountKind,
    name: String,
    editing: State<Option<(Uuid, AccountKind, String)>>,
}

impl Component for RenameAccount {
    fn render(&self) -> impl IntoElement {
        let id = self.id;
        let initial = self.name.clone();
        let username = use_state(|| initial);
        let mut editing = self.editing;
        let mut busy = use_state(|| false);
        let mut error = use_state(|| None::<String>);
        let name = username.read().trim().to_owned();
        let validation = oneclient_auth::validate_offline_username(&name);
        let valid = validation.is_ok() && name != self.name;
        let hint = if name.is_empty() {
            t("fork.account.offline.rules").to_owned()
        } else {
            validation.err().map_or_else(
                || t("fork.account.offline.rules").to_owned(),
                |error| error.to_string(),
            )
        };
        let pending = *busy.read();
        OverlayPopup::new()
            .on_close(move |()| {
                if !*busy.peek() {
                    editing.set(None);
                }
            })
            .child(rect().width(Size::fill()).height(Size::fill()).center().child(
                rect().vertical().width(Size::px(410.)).max_width(Size::window_percent(90.))
                    .padding(Gaps::new_all(20.)).spacing(12.).corner_radius(rounded(16.))
                    .background(colors::page_elevated())
                    .child(section_header(t("fork.account.rename")))
                    .child(label().text(hint).color(colors::fg_secondary()).font_size(text_size(13.)))
                    .child(TextInput::new(username).enabled(!pending).width(Size::fill())
                        .on_validate(|validator: InputValidator| {
                            validator.set_valid(oneclient_auth::offline_username_input_allowed(&validator.text(), false));
                        }))
                    .maybe_child((self.kind == AccountKind::Offline).then(|| label()
                        .text(t("fork.account.rename.offline_warning"))
                        .color(colors::fg_secondary()).font_size(text_size(13.))))
                    .maybe_child(error.read().clone().map(|message| label()
                        .text(message).color(colors::danger()).font_size(text_size(13.))))
                    .child(rect().horizontal().spacing(10.)
                        .child(Button::new().secondary().enabled(!pending).text(t("oneclient.common.cancel"))
                            .on_press(move |_| editing.set(None)))
                        .child(Button::new().primary().enabled(valid && !pending).text(t("oneclient.common.save"))
                            .on_press(move |_| {
                                if *busy.peek() { return; }
                                let name = username.peek().trim().to_owned();
                                busy.set(true);
                                error.set(None);
                                spawn(async move {
                                    let result = match crate::launcher::state() {
                                        Ok(state) => crate::launcher::off_ui(async move {
                                            oneclient_core::oneforall_appearance::rename_account(&state, id, name).await
                                        }).await,
                                        Err(err) => Err(err.to_string()),
                                    };
                                    busy.set(false);
                                    match result {
                                        Ok(()) => {
                                            crate::hooks::invalidate_auth_queries(Some(id)).await;
                                            editing.set(None);
                                        }
                                        Err(message) => error.set(Some(message)),
                                    }
                                });
                            }))),
            ))
    }
}

pub(crate) fn kind_label(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Microsoft => "Microsoft",
        AccountKind::Elyby => "Ely.by",
        AccountKind::Offline => t("fork.accounts.provider.offline"),
        AccountKind::OneForAll => "OneForAll",
        AccountKind::Custom => t("fork.accounts.provider.custom"),
        AccountKind::MinecraftToken => t("fork.accounts.provider.minecraft_token"),
    }
}

fn default_badge() -> impl IntoElement {
    badge(
        Icon::new(IconType::CheckCircle)
            .size(12.)
            .color(colors::brand())
            .into_element(),
        t("oneclient.common.default").to_string(),
        colors::brand(),
        colors::brand(),
    )
}

fn expired_badge() -> impl IntoElement {
    badge(
        Icon::new(IconType::AlertTriangle)
            .size(12.)
            .color(colors::danger())
            .into_element(),
        t("oneclient.settings.accounts.badge.expired").to_string(),
        colors::danger(),
        colors::danger(),
    )
}

fn signed_out_badge() -> impl IntoElement {
    badge(
        Icon::new(IconType::AlertTriangle)
            .size(12.)
            .color(colors::fg_secondary())
            .into_element(),
        t("oneclient.settings.accounts.badge.signed_out").to_string(),
        colors::component_border(),
        colors::fg_secondary(),
    )
}

fn badge(icon: impl IntoElement, text: String, border: Color, fg: Color) -> impl IntoElement {
    rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(4.)
        .padding(Gaps::new_symmetric(2., 8.))
        .corner_radius(rounded(999.))
        .border(border_all_color(1., border))
        .background(colors::component_bg())
        .child(icon)
        .child(
            label()
                .text(text)
                .font_size(text_size(10.))
                .font_weight(FontWeight::MEDIUM)
                .color(fg),
        )
        .into_element()
}

fn empty_state() -> Element {
    rect()
        .vertical()
        .width(Size::fill())
        .center()
        .padding(Gaps::new_all(32.))
        .spacing(8.)
        .corner_radius(rounded(12.))
        .background(colors::page_elevated())
        .child(
            Icon::new(IconType::Users01)
                .size(32.)
                .color(colors::fg_secondary()),
        )
        .child(
            label()
                .text(t("oneclient.settings.accounts.empty"))
                .font_size(text_size(14.))
                .color(colors::fg_secondary()),
        )
        .into_element()
}

inventory::submit! {
    SearchItem {
        id: "nav.accounts",
        icon: IconType::Users01,
        title: "oneclient.layout.settings.tab.accounts",
        description: "oneclient.layout.search.nav.accounts.description",
        keywords: &["account", "login", "microsoft", "msa"],
        route: Route::SettingsAccounts {},
    }
}
