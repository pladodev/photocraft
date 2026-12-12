//! `mask.luminosity`: luminosity masks (Lights, Darks, Midtones at several degrees) and colour
//! masks narrowed by a tonal degree, built from the composite or the active layer.
//!
//! The masks are computed by [`photocraft_algo::luminosity`]. The result goes to one of three
//! places, each a single history step:
//!
//! * `layerMask`: the mask of the targeted layer(s), replacing a mask already there;
//! * `channel`: a new alpha channel (white = selected), ready to load as a selection;
//! * `selection`: the selection, combined with the current one by `operation`.

use photocraft_algo::luminosity::{self, MAX_DEGREE, Tone};
use photocraft_algo::selection::{self as sel, SelectionMode};
use photocraft_doc::{AlphaChannel, Document, LayerMask};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const CMD: &str = "mask.luminosity";

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

/// What the mask follows: a tonal range, or a colour family (hue centre in degrees).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Tone(Tone),
    Colour(f32),
}

fn parse_kind(p: &Value) -> Result<(Kind, String)> {
    let name = match p.get("kind") {
        None | Some(Value::Null) => "lights",
        Some(Value::String(s)) => s.as_str(),
        Some(v) => return Err(bad(format!("kind: want a string (got {v})"))),
    };
    let lower = name.to_ascii_lowercase();
    if let Some(t) = Tone::parse(&lower) {
        return Ok((Kind::Tone(t), lower));
    }
    let centre = match lower.as_str() {
        "reds" => 0.0,
        "yellows" => 60.0,
        "greens" => 120.0,
        "cyans" => 180.0,
        "blues" => 240.0,
        "magentas" => 300.0,
        _ => return Err(bad(format!("unknown kind `{name}` (lights, darks, midtones, reds, yellows, greens, cyans, blues, magentas)"))),
    };
    Ok((Kind::Colour(centre), lower))
}

/// A degree 1..=[`MAX_DEGREE`], refused (never clamped) when it is anything else.
fn parse_degree(p: &Value, key: &str) -> Result<u32> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(1),
        Some(v) => v
            .as_u64()
            .filter(|d| (1..=u64::from(MAX_DEGREE)).contains(d))
            .map(|d| d as u32)
            .ok_or_else(|| bad(format!("{key}: want a whole number 1..{MAX_DEGREE} (got {v})"))),
    }
}

/// A string param, `default` when absent or null; any other type is refused, never defaulted.
fn str_param<'a>(p: &'a Value, key: &str, default: &'a str) -> Result<&'a str> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(v) => Err(bad(format!("{key}: want a string (got {v})"))),
    }
}

/// A boolean param, `default` when absent or null; any other type is refused, never defaulted.
fn flag(p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(v) => Err(bad(format!("{key}: want true or false (got {v})"))),
    }
}

/// A channel name not yet used in the document: `base`, then `base (2)`, `base (3)`, …
fn unique_channel_name(doc: &Document, base: &str) -> String {
    if !doc.channels.iter().any(|c| c.name == base) {
        return base.to_string();
    }
    (2..=doc.channels.len().saturating_add(2))
        .map(|n| format!("{base} ({n})"))
        .find(|n| !doc.channels.iter().any(|c| &c.name == n))
        .unwrap_or_else(|| base.to_string())
}

fn title(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let (kind, kind_name) = parse_kind(p)?;
    let degree = parse_degree(p, "degree")?;
    // A colour mask may be narrowed by a tonal degree; a tonal mask has no use for one, so asking for it is refused.
    // `tone` and `toneDegree` are checked for every kind, so a wrong type or an out-of-range degree never passes silently.
    let tone = str_param(p, "tone", "none")?;
    let tone_degree = parse_degree(p, "toneDegree")?;
    let narrow = if tone.eq_ignore_ascii_case("none") {
        None
    } else {
        let t = Tone::parse(tone).ok_or_else(|| bad(format!("tone: want lights, darks, midtones or none (got `{tone}`)")))?;
        if !matches!(kind, Kind::Colour(_)) {
            return Err(bad("tone: only a colour mask can be narrowed by a tone"));
        }
        Some((t, tone_degree))
    };
    let source = str_param(p, "source", "luminosity")?;
    let channel = match source {
        "luminosity" => None,
        "red" => Some(0),
        "green" => Some(1),
        "blue" => Some(2),
        _ => return Err(bad(format!("unknown source `{source}` (luminosity, red, green, blue)"))),
    };
    if channel.is_some() && !matches!(kind, Kind::Tone(_)) {
        return Err(bad("source: only a tonal mask can follow a single channel"));
    }
    let output = str_param(p, "output", "layerMask")?;
    if !matches!(output, "layerMask" | "channel" | "selection") {
        return Err(bad(format!("unknown output `{output}` (layerMask, channel, selection)")));
    }
    let operation = str_param(p, "operation", "new")?;
    if !matches!(operation, "new" | "replace" | "add" | "subtract" | "intersect") {
        return Err(bad(format!("unknown operation `{operation}`")));
    }
    let name = Some(str_param(p, "name", "")?.trim()).filter(|n| !n.is_empty()).map(str::to_string);

    // Resolve the layers a layer mask goes to before any pixels are read. Every targeted layer
    // gets the mask, replacing one it already has (unlike adding a mask, which skips those).
    let targets = if output == "layerMask" { crate::layer_multi_cmds::targets(s, p)? } else { Vec::new() };

    let all_layers = flag(p, "sampleAllLayers", true)?;
    if !all_layers {
        let has_pixels = s.active().and_then(|d| d.active_layer.and_then(|id| d.doc.layer(id))).is_some_and(|l| l.surface().is_some());
        if !has_pixels {
            return Err(bad("sampleAllLayers is false but the active layer has no pixels to sample"));
        }
    }
    let (area, mut px) = crate::selection_cmds::sample_pixels(s, all_layers, None)?;
    if area.is_empty() || px.is_empty() {
        return Err(bad("the canvas is empty"));
    }
    // A single channel is read as a gray image of its own, so the luminance the masks start from is that channel.
    if let Some(c) = channel {
        for p in &mut px {
            let v = p[c];
            p[..3].fill(v);
        }
    }
    let mask: Vec<f32> = match (kind, narrow) {
        (Kind::Tone(t), _) => luminosity::tone_mask(&px, t, degree),
        (Kind::Colour(c), tone) => luminosity::colour_mask(&px, c, tone),
    };
    drop(px);

    let label = match (kind, narrow) {
        (Kind::Tone(_), _) => format!("{} {degree}", title(&kind_name)),
        (Kind::Colour(_), Some((t, d))) => format!(
            "{} {} {d}",
            title(&kind_name),
            title(match t {
                Tone::Lights => "lights",
                Tone::Darks => "darks",
                Tone::Midtones => "midtones",
            })
        ),
        (Kind::Colour(_), None) => title(&kind_name),
    };

    match output {
        "layerMask" => {
            let count = targets.len();
            s.edit("Luminosity Mask", |doc, _| {
                let mut surface_mask = crate::commands::mask_at_depth(LayerMask::hide_all(), doc.depth)?;
                surface_mask.surface.write_region(area, &mask);
                surface_mask.surface.prune();
                for id in &targets {
                    crate::commands::check_all_unlocked(doc, *id)?;
                    crate::extra_cmds::background_to_layer_for_mask(doc, *id);
                    doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?.mask = Some(surface_mask.clone());
                }
                Ok(())
            })?;
            Ok(json!({ "output": "layerMask", "kind": kind_name, "degree": degree, "layers": count }))
        }
        "channel" => {
            let index = s.edit("Luminosity Mask", |doc, _| {
                let channel_name = name.clone().unwrap_or_else(|| unique_channel_name(doc, &label));
                let mut surface = Surface::new(crate::channel_cmds::channel_format(doc));
                surface.write_region(area, &mask);
                surface.prune();
                doc.channels.push(AlphaChannel::new(channel_name, surface));
                Ok(doc.channels.len() - 1)
            })?;
            let channel_name = s.active().and_then(|d| d.doc.channels.get(index)).map(|c| c.name.clone()).unwrap_or_default();
            Ok(json!({ "output": "channel", "kind": kind_name, "degree": degree, "channel": index, "name": channel_name }))
        }
        _ => {
            let mode = SelectionMode::parse(if operation == "new" { "replace" } else { operation });
            let selected = s.edit("Luminosity Mask", |doc, _| {
                doc.selection = sel::combine(doc.selection.as_ref(), &mask, area, mode);
                Ok(doc.selection.is_some())
            })?;
            Ok(json!({ "output": "selection", "kind": kind_name, "degree": degree, "selected": selected }))
        }
    }
}

const REFINE: &str = "mask.refine";

/// A number param in `lo..=hi`, `default` when absent or null; anything else is refused, never clamped.
fn number(p: &Value, key: &str, default: f32, lo: f32, hi: f32) -> Result<f32> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_f64()
            .map(|n| n as f32)
            .filter(|n| n.is_finite() && (lo..=hi).contains(n))
            .ok_or_else(|| EngineError::BadParams { cmd: REFINE.into(), msg: format!("{key}: want a number {lo}..{hi} (got {v})") }),
    }
}

/// `mask.refine`: touches up a mask in place, whichever of the three places it lives in. Invert flips
/// it, contrast pushes its values toward 0 and 1 along an S-curve, feather blurs its edges.
fn refine(s: &mut Session, p: &Value) -> Result<Value> {
    let err = |msg: String| EngineError::BadParams { cmd: REFINE.into(), msg };
    let target = str_param(p, "target", "layerMask").map_err(|_| err("target: want a string".into()))?;
    if !matches!(target, "layerMask" | "selection" | "channel") {
        return Err(err(format!("unknown target `{target}` (layerMask, selection, channel)")));
    }
    let operation = str_param(p, "operation", "").map_err(|_| err("operation: want a string".into()))?;
    let amount = match operation {
        "invert" => 0.0,
        "contrast" => number(p, "amount", 0.5, 0.0, 1.0)?,
        "feather" => number(p, "amount", 4.0, 0.0, 250.0)?,
        _ => return Err(err(format!("unknown operation `{operation}` (invert, contrast, feather)"))),
    };
    let targets = if target == "layerMask" { crate::layer_multi_cmds::targets(s, p)? } else { Vec::new() };
    let area = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
    if area.is_empty() {
        return Err(err("the canvas is empty".into()));
    }
    let (w, h) = (area.width() as usize, area.height() as usize);
    let change = |mut v: Vec<f32>| -> Vec<f32> {
        match operation {
            "invert" => v.iter_mut().for_each(|x| *x = 1.0 - *x),
            "contrast" => v.iter_mut().for_each(|x| *x += amount * (*x * *x * (3.0 - 2.0 * *x) - *x)),
            _ => v = photocraft_algo::matting::gaussian_blur(&v, w, h, amount),
        }
        v
    };
    let label = format!("Refine Mask: {operation}");
    match target {
        "layerMask" => {
            let ids = targets.clone();
            s.edit(&label, |doc, _| {
                for id in &ids {
                    crate::commands::check_all_unlocked(doc, *id)?;
                    let layer = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?;
                    let Some(mask) = layer.mask.as_mut() else { return Err(err("the layer has no mask".into())) };
                    let v = change(sel::mask_from_surface(Some(&mask.surface), area));
                    mask.surface.write_region(area, &v);
                    mask.surface.prune();
                }
                Ok(())
            })?;
            Ok(json!({ "target": "layerMask", "operation": operation, "layers": targets.len() }))
        }
        "selection" => {
            let selected = s.edit(&label, |doc, _| {
                if doc.selection.is_none() {
                    return Err(err("there is no selection".into()));
                }
                let v = change(sel::mask_from_surface(doc.selection.as_ref(), area));
                doc.selection = sel::combine(None, &v, area, SelectionMode::parse("replace"));
                Ok(doc.selection.is_some())
            })?;
            Ok(json!({ "target": "selection", "operation": operation, "selected": selected }))
        }
        _ => {
            let index = s.edit(&label, |doc, _| {
                let index = match p.get("channel").and_then(Value::as_u64) {
                    Some(i) => i as usize,
                    None => doc.channels.len().checked_sub(1).ok_or_else(|| err("the document has no channels".into()))?,
                };
                let channel = doc.channels.get_mut(index).ok_or_else(|| err(format!("no channel {index}")))?;
                let v = change(sel::mask_from_surface(Some(&channel.surface), area));
                channel.surface.write_region(area, &v);
                channel.surface.prune();
                Ok(index)
            })?;
            Ok(json!({ "target": "channel", "operation": operation, "channel": index }))
        }
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: CMD,
            label: "Luminosity Mask…",
            menu: &[],
            shortcut: None,
            params: r##"{"kind":"lights|darks|midtones|reds|yellows|greens|cyans|blues|magentas"="lights","degree":1..6=1,"tone":"lights|darks|midtones|none"="none" (colour kinds only),"toneDegree":1..6=1,"output":"layerMask|channel|selection"="layerMask" (layerMask replaces the layer's mask),"operation":"new|add|subtract|intersect"="new" (selection output),"name":str? (channel output),"layer":id|name?,"sampleAllLayers":bool=true,"source":"luminosity|red|green|blue"="luminosity" (tonal kinds)}"##,
            enabled: has_doc,
            run,
            journal: true,
        },
        CommandSpec {
            id: REFINE,
            label: "Refine Mask…",
            menu: &[],
            shortcut: None,
            params: r##"{"target":"layerMask|selection|channel"="layerMask","operation":"invert|contrast|feather","amount":number? (contrast 0..1=0.5, feather radius in pixels 0..250=4),"channel":index? (channel target, default the last),"layer":id|name?}"##,
            enabled: has_doc,
            run: refine,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests;
