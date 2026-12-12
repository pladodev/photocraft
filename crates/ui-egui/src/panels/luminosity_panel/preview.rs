//! The picture a tone button shows while the pointer rests on it: the mask it would make, worked out
//! on a small reduced copy of the composite. The copy is made when a button is first hovered after
//! the document changed, never while it is being edited, so dragging a curve does not pay for it.

use std::sync::Arc;

use egui::{ColorImage, TextureHandle, TextureOptions, Vec2};
use photocraft_algo::luminosity::{self, Tone};

use super::Source;
use crate::PhotocraftApp;

/// The longest side of the reduced copy, in pixels.
const SIDE: u32 = 160;

/// A reduced copy of the composite, for the document revision it was made at.
pub(super) struct Proxy {
    pub(super) key: (usize, u64),
    pub(super) size: [usize; 2],
    pub(super) px: Vec<[f32; 4]>,
}

/// The proxy and the pictures made from it; both go when the document changes.
#[derive(Clone, Default)]
struct Cache {
    proxy: Option<Arc<Proxy>>,
    pictures: Vec<((Tone, u32, Source), TextureHandle)>,
}

fn cache_id() -> egui::Id {
    egui::Id::new("luminosity-preview-cache")
}

pub(super) fn proxy_for(app: &PhotocraftApp) -> Option<Arc<Proxy>> {
    let (index, state) = (app.session.active_index()?, app.session.active()?);
    let key = (index, state.revision);
    let bounds = state.doc.bounds();
    if bounds.is_empty() {
        return None;
    }
    let factor = (bounds.width().max(bounds.height()) as u32).div_ceil(SIDE).max(1);
    let reduced = photocraft_compose::render_reduced_by(&state.doc, bounds, factor);
    let size = [reduced.rect.width() as usize, reduced.rect.height() as usize];
    (size[0] > 0 && size[1] > 0).then(|| Arc::new(Proxy { key, size, px: reduced.into_px() }))
}

/// The gray picture of Lights, Darks or Midtones `degree` of `source` on the reduced composite.
pub(super) fn picture(proxy: &Proxy, tone: Tone, degree: u32, source: Source) -> ColorImage {
    let channel = match source {
        Source::Luminosity => None,
        Source::Red => Some(0),
        Source::Green => Some(1),
        Source::Blue => Some(2),
    };
    let px: Vec<[f32; 4]> = match channel {
        None => proxy.px.clone(),
        Some(c) => proxy.px.iter().map(|p| [p[c], p[c], p[c], p[3]]).collect(),
    };
    let gray: Vec<u8> = luminosity::tone_mask(&px, tone, degree).into_iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    ColorImage::from_gray(proxy.size, &gray)
}

/// Draws the preview inside a tooltip. Nothing is drawn when there is no document or `kind` is not a tone.
pub(super) fn hover(ui: &mut egui::Ui, app: &PhotocraftApp, kind: &str, degree: u32, source: Source) {
    let Some(tone) = Tone::parse(kind) else { return };
    let Some(current) = app.session.active_index().zip(app.session.active()).map(|(i, s)| (i, s.revision)) else { return };
    let ctx = ui.ctx().clone();
    let mut cache = ctx.data_mut(|d| d.get_temp::<Cache>(cache_id())).unwrap_or_default();
    if cache.proxy.as_ref().map(|p| p.key) != Some(current) {
        cache = Cache { proxy: proxy_for(app), pictures: Vec::new() };
    }
    let Some(proxy) = cache.proxy.clone() else { return };
    let key = (tone, degree, source);
    let texture = match cache.pictures.iter().find(|(k, _)| *k == key) {
        Some((_, t)) => t.clone(),
        None => {
            let t =
                ctx.load_texture(format!("luminosity-preview-{kind}-{degree}-{}", source.id()), picture(&proxy, tone, degree, source), TextureOptions::LINEAR);
            cache.pictures.push((key, t.clone()));
            t
        }
    };
    let scale = (SIDE as f32 / proxy.size[0].max(proxy.size[1]) as f32).min(2.0);
    ui.image((texture.id(), Vec2::new(proxy.size[0] as f32 * scale, proxy.size[1] as f32 * scale)));
    ctx.data_mut(|d| d.insert_temp(cache_id(), cache));
}
