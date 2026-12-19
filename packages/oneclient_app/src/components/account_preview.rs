use crate::components::Avatar;
use crate::theme::{colors, text_size};
use freya::prelude::*;

pub fn account_preview(name: String, uuid: uuid::Uuid, avatar: Avatar) -> impl IntoElement {
    rect()
        .horizontal()
        .width(Size::fill())
        .spacing(12.)
        .cross_align(Alignment::Center)
        .child(avatar.size(48.))
        .child(
            rect()
                .vertical()
                .width(Size::flex(1.))
                .spacing(4.)
                .child(
                    label()
                        .text(name)
                        .font_size(text_size(16.))
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(colors::fg_primary()),
                )
                .child(
                    label()
                        .text(uuid.to_string())
                        .font_size(text_size(12.))
                        .color(colors::fg_secondary()),
                ),
        )
}
