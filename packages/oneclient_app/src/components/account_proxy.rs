use freya::prelude::*;
use oneclient_net::{AccountProxy, ProxyProtocol};
use uuid::Uuid;

use crate::components::{
    Button, OverlayPopup, Segment, SegmentedControl, TextInput, checkbox_controlled,
};
use crate::i18n::t;
use crate::theme::{colors, rounded, text_size};
use crate::ui::border_all_color;

#[derive(Clone, Copy)]
pub struct ProxyFields {
    pub enabled: State<bool>,
    pub protocol: State<ProxyProtocol>,
    pub address: State<String>,
}

pub fn use_proxy_fields() -> ProxyFields {
    ProxyFields {
        enabled: use_state(|| false),
        protocol: use_state(ProxyProtocol::default),
        address: use_state(String::new),
    }
}

impl ProxyFields {
    pub fn set(&mut self, proxy: Option<&AccountProxy>) {
        self.enabled.set(proxy.is_some());
        self.protocol
            .set(proxy.map_or(ProxyProtocol::Http, AccountProxy::protocol));
        self.address
            .set(proxy.map_or_else(String::new, |proxy| proxy.address().to_owned()));
    }

    pub fn value(&self) -> Result<Option<AccountProxy>, &'static str> {
        if !*self.enabled.read() {
            return Ok(None);
        }
        AccountProxy::new(*self.protocol.read(), &self.address.read()).map(Some)
    }

    pub fn panel(&self, disabled: bool) -> impl IntoElement {
        let mut enabled = self.enabled;
        let checked = *enabled.read();
        let validation = self.value().err();
        rect()
            .vertical()
            .width(Size::fill())
            .spacing(8.)
            .child(checkbox_controlled(
                checked,
                t("fork.account.proxy.use"),
                move |_| {
                    if !disabled {
                        enabled.toggle();
                    }
                },
            ))
            .maybe_child((*self.enabled.read()).then(|| {
                rect()
                    .vertical()
                    .width(Size::fill())
                    .spacing(8.)
                    .child(
                        SegmentedControl::new(self.protocol)
                            .disabled(disabled)
                            .segment(Segment::new(ProxyProtocol::Http).label("HTTP"))
                            .segment(Segment::new(ProxyProtocol::Https).label("HTTPS"))
                            .segment(Segment::new(ProxyProtocol::Socks5).label("SOCKS5")),
                    )
                    .child(
                        TextInput::new(self.address)
                            .mode(InputMode::new_password())
                            .enabled(!disabled)
                            .placeholder("user:pass@host:port")
                            .width(Size::fill()),
                    )
                    .maybe_child(
                        validation.map(|error| label().text(error).color(colors::danger())),
                    )
            }))
    }
}

#[derive(Clone, Copy)]
pub struct AccountProxyEditor {
    id: State<Option<Uuid>>,
    fields: ProxyFields,
    status: State<Option<String>>,
    busy: State<bool>,
}

pub fn use_account_proxy_editor() -> AccountProxyEditor {
    AccountProxyEditor {
        id: use_state(|| None),
        fields: use_proxy_fields(),
        status: use_state(|| None),
        busy: use_state(|| false),
    }
}

impl AccountProxyEditor {
    pub fn open(&mut self, id: Uuid, proxy: Option<&AccountProxy>) {
        self.fields.set(proxy);
        self.status.set(None);
        self.id.set(Some(id));
    }

    pub fn popup(&self) -> Option<Element> {
        let id = (*self.id.read())?;
        let mut close = self.id;
        let mut reset = self.fields;
        let mut test = *self;
        let mut save = *self;
        let busy = *self.busy.read();
        let status = self.status.read().clone();
        Some(
            OverlayPopup::new()
                .on_close(move |_| close.set(None))
                .child(
                    rect()
                        .width(Size::window_percent(100.))
                        .height(Size::window_percent(100.))
                        .center()
                        .child(
                            rect()
                                .vertical()
                                .width(Size::px(480.))
                                .max_width(Size::window_percent(90.))
                                .spacing(12.)
                                .padding(Gaps::new_all(24.))
                                .corner_radius(rounded(16.))
                                .background(colors::page_elevated())
                                .border(border_all_color(1., colors::component_border()))
                                .child(
                                    label()
                                        .text(t("fork.account.proxy.title"))
                                        .font_size(text_size(20.))
                                        .font_weight(FontWeight::SEMI_BOLD),
                                )
                                .child(self.fields.panel(busy))
                                .maybe_child(
                                    status.map(|text| {
                                        label().text(text).color(colors::fg_secondary())
                                    }),
                                )
                                .child(
                                    rect()
                                        .horizontal()
                                        .spacing(8.)
                                        .child(
                                            Button::new()
                                                .secondary()
                                                .text(t("fork.account.proxy.test"))
                                                .enabled(
                                                    !busy
                                                        && self
                                                            .fields
                                                            .value()
                                                            .is_ok_and(|p| p.is_some()),
                                                )
                                                .on_press(move |_| test.run(id, true)),
                                        )
                                        .child(
                                            Button::new()
                                                .secondary()
                                                .text(t("oneclient.common.reset"))
                                                .enabled(!busy)
                                                .on_press(move |_| reset.set(None)),
                                        )
                                        .child(
                                            Button::new()
                                                .primary()
                                                .text(t("oneclient.common.save"))
                                                .enabled(!busy && self.fields.value().is_ok())
                                                .on_press(move |_| save.run(id, false)),
                                        ),
                                ),
                        ),
                )
                .into_element(),
        )
    }

    fn run(&mut self, id: Uuid, test: bool) {
        let Ok(proxy) = self.fields.value() else {
            return;
        };
        self.busy.set(true);
        self.status.set(None);
        let mut editor = *self;
        spawn(async move {
            let result = crate::launcher::off_ui(async move {
                if test {
                    return proxy
                        .ok_or("Enter a proxy.")?
                        .test()
                        .await
                        .map_err(str::to_owned);
                }
                let state = crate::launcher::state().map_err(|e| e.to_string())?;
                state
                    .auth
                    .set_account_proxy(id, proxy)
                    .await
                    .map_err(|e| e.to_string())
            })
            .await;
            editor.busy.set(false);
            match result {
                Ok(()) if test => editor
                    .status
                    .set(Some(t("fork.account.proxy.connected").into())),
                Ok(()) => {
                    crate::hooks::invalidate_auth_queries(Some(id)).await;
                    oneclient_polyplus::account_credentials_changed(id).await;
                    editor.id.set(None);
                }
                Err(error) => editor.status.set(Some(error)),
            }
        });
    }
}
