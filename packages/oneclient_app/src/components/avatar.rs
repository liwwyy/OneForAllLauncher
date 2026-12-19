use bytes::Bytes;
use freya::elements::image::{ImageHandle, image};
use freya::engine::prelude::{Paint, SamplingOptions, SkData, SkImage, SkRect, raster_n32_premul};
use freya::prelude::*;
use skia_safe::canvas::SrcRectConstraint;

use crate::hooks::use_player_skin_when;
use crate::theme::rounded;

const AVATAR_SIZE: f32 = 32.;
const FACE: f32 = 8.;
const SKIN_WIDTH: f32 = 64.;
const HEAD_FACE: (f32, f32) = (8., 8.);
const HEAD_OVERLAY: (f32, f32) = (40., 8.);

#[derive(PartialEq, Clone)]
pub struct Avatar {
    uuid: String,
    preview_skin: Option<Option<Bytes>>,
    size: f32,
    radius: Option<f32>,
    layout: LayoutData,
}

impl Avatar {
    pub fn new(uuid: impl Into<String>) -> Self {
        Self {
            uuid: uuid.into(),
            preview_skin: None,
            size: AVATAR_SIZE,
            radius: None,
            layout: LayoutData::default(),
        }
    }

    /// Use a preloaded preview; an absent skin uses the local default, never a network lookup.
    pub fn preview_skin(mut self, bytes: Option<Bytes>) -> Self {
        self.preview_skin = Some(bytes);
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = Some(radius);
        self
    }
}

impl LayoutExt for Avatar {
    fn layout_mut(&mut self) -> &mut LayoutData {
        &mut self.layout
    }
}

impl ContainerSizeExt for Avatar {}

impl Component for Avatar {
    fn render(&self) -> impl IntoElement {
        let (default, _is_slim) =
            use_player_skin_when(self.uuid.clone(), self.preview_skin.is_none());
        let skin_bytes = self
            .preview_skin
            .as_ref()
            .and_then(|skin| skin.clone())
            .unwrap_or(default);

        let scale_factor = *Platform::get().current_window().scale_factor.read() as f32;
        let texel = texel_px(self.size, scale_factor);
        let face = face_size(texel, scale_factor);

        let mut cache = use_state(|| None::<(usize, u32, ImageHandle)>);
        let src_ptr = skin_bytes.as_ptr() as usize;
        let cached = cache.read().clone();
        let head = match cached {
            Some((ptr, scale, holder)) if ptr == src_ptr && scale == texel => Some(holder),
            _ => {
                let holder = compose_head(&skin_bytes, texel);
                if let Some(holder) = &holder {
                    cache.set(Some((src_ptr, texel, holder.clone())));
                }
                holder
            }
        };

        let radius = rounded(self.radius.unwrap_or(self.size / 4.));
        let mut nudge = use_state(|| (0f32, 0f32));
        let inset = (self.size - face) / 2.;
        let (dx, dy) = *nudge.read();

        let slot = rect()
            .width(Size::px(self.size))
            .height(Size::px(self.size))
            .corner_radius(radius);
        if self.preview_skin.is_some() {
            // Paint in the slot's own coordinates inside the scrolling popup.
            return slot.background(RenderCallback::new(move |ctx: &mut FillRenderContext| {
                let RenderTarget::Background { canvas, .. } = &ctx.target else {
                    return;
                };
                let Some(head) = &head else {
                    return;
                };
                let side = face.min(ctx.size.width).min(ctx.size.height);
                if side <= 0. {
                    return;
                }
                let x = (ctx.size.width - side) / 2.;
                let y = (ctx.size.height - side) / 2.;
                canvas.draw_image_rect_with_sampling_options(
                    &head.image,
                    None,
                    SkRect::new(x, y, x + side, y + side),
                    SamplingOptions::default(),
                    &Paint::default(),
                );
            }));
        }

        slot.on_sized(move |e: Event<SizedEventData>| {
            let snap = |at: f32| {
                let physical = (at + inset) * scale_or_one(scale_factor);
                (physical.round() - physical) / scale_or_one(scale_factor)
            };
            nudge.set_if_modified((snap(e.area.min_x()), snap(e.area.min_y())));
        })
        .maybe_child(head.map(|holder| {
            image(holder)
                .position(Position::new_absolute().left(inset + dx).top(inset + dy))
                .width(Size::px(face))
                .height(Size::px(face))
                .aspect_ratio(AspectRatio::None)
                .sampling_mode(SamplingMode::Nearest)
                .corner_radius(radius)
        }))
    }
}

fn scale_or_one(scale_factor: f32) -> f32 {
    if scale_factor > 0. { scale_factor } else { 1. }
}

fn texel_px(size: f32, scale_factor: f32) -> u32 {
    (size * scale_or_one(scale_factor) / FACE).floor().max(1.) as u32
}

fn face_size(texel: u32, scale_factor: f32) -> f32 {
    texel as f32 * FACE / scale_or_one(scale_factor)
}

fn head_region((x, y): (f32, f32), texture_width: i32) -> SkRect {
    // Classic 64×32 skins and modern 64×64 skins use the same head coordinates.
    let scale = texture_width as f32 / SKIN_WIDTH;
    SkRect::new(x * scale, y * scale, (x + FACE) * scale, (y + FACE) * scale)
}

fn compose_head(skin_bytes: &Bytes, texel: u32) -> Option<ImageHandle> {
    let data = unsafe { SkData::new_bytes(skin_bytes) };
    let skin = SkImage::from_encoded(data)?;
    let skin = skin.make_raster_image(None, None).unwrap_or(skin);

    let side = (FACE as u32 * texel) as i32;
    let mut surface = raster_n32_premul((side, side))?;
    {
        let canvas = surface.canvas();
        let paint = Paint::default();
        let target = SkRect::new(0., 0., side as f32, side as f32);
        for origin in [HEAD_FACE, HEAD_OVERLAY] {
            let source = head_region(origin, skin.width());
            canvas.draw_image_rect_with_sampling_options(
                &skin,
                Some((&source, SrcRectConstraint::Strict)),
                target,
                SamplingOptions::default(),
                &paint,
            );
        }
    }

    let head = surface.image_snapshot();
    Some(ImageHandle::new(head, skin_bytes.clone()))
}

#[cfg(test)]
mod tests {
    use super::{HEAD_FACE, HEAD_OVERLAY, face_size, head_region, texel_px};
    use freya::engine::prelude::SkRect;

    #[test]
    fn head_crop_uses_the_texture_scale_for_both_layers() {
        assert_eq!(head_region(HEAD_FACE, 64), SkRect::new(8., 8., 16., 16.));
        assert_eq!(head_region(HEAD_FACE, 128), SkRect::new(16., 16., 32., 32.));
        assert_eq!(
            head_region(HEAD_OVERLAY, 128),
            SkRect::new(80., 16., 96., 32.)
        );
    }

    #[test]
    fn faces_snap_down_to_whole_texels() {
        assert_eq!(texel_px(28., 1.), 3);
        assert_eq!(face_size(3, 1.), 24.);
        assert_eq!(texel_px(32., 1.), 4);
        assert_eq!(texel_px(16., 1.), 2);
    }

    #[test]
    fn snapping_follows_the_display_scale() {
        assert_eq!(texel_px(28., 1.25), 4);
        assert_eq!(face_size(4, 1.25), 25.6);
        assert_eq!(texel_px(32., 1.5), 6);
    }
}
