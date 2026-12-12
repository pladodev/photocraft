use super::*;
use photocraft_doc::LayerId;

/// A 40×20 document of the given depth: x 0..10 dark gray (#404040), x 10..20 mid gray
/// (#808080), x 20..30 pure red, the rest the white Background.
fn session_depth(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "depth": depth})).unwrap();
    s.edit("paint", |doc, _| {
        let bg = doc.layers[0].surface_mut().unwrap();
        let n = bg.channels();
        for (x, rgb) in [(0, [0x40, 0x40, 0x40]), (10, [0x80, 0x80, 0x80]), (20, [0xff, 0, 0])] {
            let mut data = Vec::with_capacity(10 * 20 * n);
            for _ in 0..10 * 20 {
                data.extend(rgb.iter().map(|&c| c as f32 / 255.0));
                if n == 4 {
                    data.push(1.0);
                }
            }
            bg.write_region(photocraft_geom::Rect::new(x, 0, x + 10, 20), &data);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn channel_at(s: &Session, i: usize, x: i32) -> f32 {
    doc(s).channels[i].surface.sample_channel(x, 5, 0)
}

fn mask_at(s: &Session, x: i32) -> f32 {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, 5, 0)
}

fn near(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn specs_are_documented_and_registered() {
    for sp in specs() {
        assert!(crate::commands::find(sp.id).is_some(), "{} not registered", sp.id);
        assert!(sp.params.starts_with('{'), "{}", sp.id);
    }
}

#[test]
fn lights_into_a_layer_mask_at_every_depth() {
    for depth in [8, 16, 32] {
        let mut s = session_depth(depth);
        let r = s.execute(CMD, json!({"kind": "lights", "degree": 1, "output": "layerMask"})).unwrap();
        assert_eq!(r["layers"], 1);
        // #404040 ≈ 0.251, #808080 ≈ 0.502, white = 1.
        assert!(near(mask_at(&s, 5), 0.251, 0.02), "depth {depth}: {}", mask_at(&s, 5));
        assert!(near(mask_at(&s, 15), 0.502, 0.02), "depth {depth}: {}", mask_at(&s, 15));
        assert!(near(mask_at(&s, 35), 1.0, 0.01), "depth {depth}: {}", mask_at(&s, 35));
    }
}

#[test]
fn a_higher_degree_is_tighter() {
    let mut s = session_depth(8);
    s.execute(CMD, json!({"kind": "lights", "degree": 1, "output": "channel"})).unwrap();
    s.execute(CMD, json!({"kind": "lights", "degree": 3, "output": "channel"})).unwrap();
    assert!(channel_at(&s, 1, 15) < channel_at(&s, 0, 15), "Lights 3 is below Lights 1 on a midtone");
    assert!(near(channel_at(&s, 1, 35), 1.0, 0.01), "white stays fully selected");
}

#[test]
fn darks_and_midtones_into_channels() {
    let mut s = session_depth(8);
    let r = s.execute(CMD, json!({"kind": "darks", "degree": 2, "output": "channel"})).unwrap();
    assert_eq!(r["name"], "Darks 2");
    assert!(near(channel_at(&s, 0, 5), 0.749f32.powi(2), 0.03));
    assert!(near(channel_at(&s, 0, 35), 0.0, 0.01));
    s.execute(CMD, json!({"kind": "midtones", "output": "channel"})).unwrap();
    assert!(near(channel_at(&s, 1, 15), 1.0, 0.03), "mid gray is the peak of Midtones");
    assert!(near(channel_at(&s, 1, 35), 0.0, 0.01));
}

#[test]
fn a_second_mask_of_the_same_name_gets_a_free_name() {
    let mut s = session_depth(8);
    s.execute(CMD, json!({"kind": "lights", "output": "channel"})).unwrap();
    let r = s.execute(CMD, json!({"kind": "lights", "output": "channel"})).unwrap();
    assert_eq!(r["name"], "Lights 1 (2)");
    let r = s.execute(CMD, json!({"kind": "lights", "output": "channel", "name": "Mine"})).unwrap();
    assert_eq!(r["name"], "Mine");
}

#[test]
fn colour_masks_with_and_without_a_tone() {
    let mut s = session_depth(8);
    s.execute(CMD, json!({"kind": "reds", "output": "channel"})).unwrap();
    assert!(channel_at(&s, 0, 25) > 0.5, "the red patch is selected");
    assert!(near(channel_at(&s, 0, 35), 0.0, 0.01), "white is no colour");
    assert!(near(channel_at(&s, 0, 5), 0.0, 0.01), "gray is no colour");
    s.execute(CMD, json!({"kind": "reds", "tone": "darks", "toneDegree": 2, "output": "channel"})).unwrap();
    assert!(channel_at(&s, 1, 25) < channel_at(&s, 0, 25), "toning only lowers the mask");
}

#[test]
fn selection_output_combines_by_operation() {
    let mut s = session_depth(8);
    let r = s.execute(CMD, json!({"kind": "lights", "output": "selection"})).unwrap();
    assert_eq!(r["selected"], true);
    let at = |s: &Session, x: i32| doc(s).selection.as_ref().map_or(0.0, |m| m.sample_channel(x, 5, 0));
    assert!(near(at(&s, 35), 1.0, 0.01));
    assert!(at(&s, 5) < 0.5);
    s.execute(CMD, json!({"kind": "darks", "degree": 3, "output": "selection", "operation": "subtract"})).unwrap();
    assert!(near(at(&s, 35), 1.0, 0.01), "white is not dark, so subtracting Darks keeps it");
}

#[test]
fn one_history_step_and_undo() {
    let mut s = session_depth(8);
    s.execute(CMD, json!({"kind": "lights", "output": "channel"})).unwrap();
    assert_eq!(doc(&s).channels.len(), 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(doc(&s).channels.len(), 0, "one undo removes the whole mask");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(doc(&s).channels.len(), 1);

    s.execute(CMD, json!({"kind": "darks", "output": "layerMask"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let d = s.active().unwrap();
    assert!(d.doc.layer(d.active_layer.unwrap()).unwrap().mask.is_none());
}

#[test]
fn bad_params_are_errors_not_panics() {
    let mut s = session_depth(8);
    for p in [
        json!({"degree": 0}),
        json!({"degree": 7}),
        json!({"degree": 2.5}),
        json!({"degree": "2"}),
        json!({"degree": -1}),
        json!({"kind": "bogus"}),
        json!({"kind": 3}),
        json!({"output": "bogus"}),
        json!({"output": 3}),
        json!({"operation": 3}),
        json!({"operation": "bogus"}),
        json!({"kind": "reds", "tone": "bogus"}),
        json!({"kind": "reds", "tone": 4}),
        json!({"kind": "reds", "tone": "lights", "toneDegree": 9}),
        json!({"layer": "no such layer"}),
    ] {
        assert!(s.execute(CMD, p.clone()).is_err(), "{p} should be refused");
    }
    assert_eq!(doc(&s).channels.len(), 0, "a refused command leaves the document alone");
}

#[test]
fn no_document_is_an_error() {
    let mut s = crate::session();
    assert!(s.execute(CMD, json!({})).is_err());
}

#[test]
fn a_non_string_output_leaves_an_existing_mask_alone() {
    let mut s = session_depth(8);
    s.execute(CMD, json!({"kind": "lights"})).unwrap();
    let before = mask_at(&s, 15);
    assert!(s.execute(CMD, json!({"kind": "darks", "output": 3})).is_err());
    assert_eq!(mask_at(&s, 15), before, "the refused call did not replace the mask");
}

#[test]
fn several_selected_layers_all_get_the_mask_even_with_existing_masks() {
    let mut s = session_depth(8);
    let a = s.active().unwrap().active_layer.unwrap();
    let b = LayerId(s.execute("layer.new.layer", json!({"name": "Second"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
    // Both already have a mask once the first run is done; the second run must replace both.
    let sample = |s: &Session, id: LayerId, x: i32| doc(s).layer(id).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, 5, 0);
    let mut lights = Vec::new();
    for kind in ["lights", "darks"] {
        let r = s.execute(CMD, json!({"kind": kind, "output": "layerMask"})).unwrap();
        assert_eq!(r["layers"], 2, "{kind}: both layers are masked");
        for id in [a, b] {
            assert!(doc(&s).layer(id).unwrap().mask.is_some());
        }
        let now: Vec<f32> = [a, b].iter().map(|id| sample(&s, *id, 5)).collect();
        if kind == "lights" {
            lights = now;
        } else {
            // Darks is the mirror of Lights on the dark gray patch: both masks really were replaced.
            for (before, after) in lights.iter().zip(&now) {
                assert!(*after > *before + 0.2, "mask contents changed: {before} -> {after}");
            }
        }
    }
}

#[test]
fn layer_only_sampling_refuses_a_layer_without_pixels() {
    let mut s = session_depth(8);
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let err = s.execute(CMD, json!({"kind": "lights", "output": "channel", "sampleAllLayers": false}));
    assert!(err.is_err(), "an adjustment layer has no pixels of its own");
    assert_eq!(doc(&s).channels.len(), 0);
    assert!(s.execute(CMD, json!({"kind": "lights", "output": "channel"})).is_ok(), "the composite still works");
}

#[test]
fn a_non_boolean_sample_flag_is_refused_not_defaulted() {
    let mut s = session_depth(8);
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let err = s.execute(CMD, json!({"kind": "lights", "output": "channel", "sampleAllLayers": "false"}));
    assert!(err.is_err(), "a string is not a boolean");
    assert_eq!(doc(&s).channels.len(), 0, "the refused call made no channel");
}

#[test]
fn tone_tone_degree_and_name_are_checked_for_every_kind() {
    let mut s = session_depth(8);
    for bad in [
        json!({"kind": "lights", "tone": 4}),
        json!({"kind": "lights", "toneDegree": 9}),
        json!({"kind": "lights", "tone": "lights"}),
        json!({"kind": "reds", "tone": "none", "toneDegree": 9}),
        json!({"kind": "reds", "tone": 4}),
        json!({"kind": "reds", "output": "channel", "name": 3}),
    ] {
        assert!(s.execute(CMD, bad.clone()).is_err(), "{bad} must be refused");
    }
    assert_eq!(doc(&s).channels.len(), 0, "a refused call made no channel");
    assert!(s.execute(CMD, json!({"kind": "reds", "tone": "none", "toneDegree": 3, "output": "channel"})).is_ok());
    assert!(s.execute(CMD, json!({"kind": "reds", "tone": "lights", "toneDegree": 3, "output": "channel"})).is_ok());
}

#[test]
fn a_single_channel_can_be_the_source() {
    let mask_for = |source: Option<&str>, x: i32| {
        let mut s = session_depth(8);
        let mut p = json!({"kind": "lights", "degree": 1, "output": "layerMask"});
        if let Some(source) = source {
            p["source"] = json!(source);
        }
        s.execute(CMD, p).unwrap();
        mask_at(&s, x)
    };
    // Pure red: luminosity 0.299, but the whole of the red channel and none of the green or blue.
    assert!(near(mask_for(None, 25), 0.299, 0.02));
    assert!(near(mask_for(Some("luminosity"), 25), 0.299, 0.02));
    assert!(near(mask_for(Some("red"), 25), 1.0, 0.01));
    assert!(near(mask_for(Some("green"), 25), 0.0, 0.01));
    assert!(near(mask_for(Some("blue"), 25), 0.0, 0.01));
    // Gray follows every channel alike.
    assert!(near(mask_for(Some("blue"), 15), 0.502, 0.02));
}

#[test]
fn a_source_is_checked_and_belongs_to_tonal_masks() {
    let mut s = session_depth(8);
    assert!(s.execute(CMD, json!({"kind": "lights", "source": "cyan"})).is_err());
    assert!(s.execute(CMD, json!({"kind": "lights", "source": 3})).is_err());
    assert!(s.execute(CMD, json!({"kind": "reds", "source": "red"})).is_err());
}

const REFINE_CMD: &str = "mask.refine";

#[test]
fn refine_invert_contrast_and_feather_on_a_layer_mask() {
    for depth in [8, 16, 32] {
        let mut s = session_depth(depth);
        s.execute(CMD, json!({"kind": "lights", "degree": 1, "output": "layerMask"})).unwrap();
        let before = [mask_at(&s, 5), mask_at(&s, 15), mask_at(&s, 35)];
        s.execute(REFINE_CMD, json!({"operation": "invert"})).unwrap();
        for (i, x) in [5, 15, 35].into_iter().enumerate() {
            assert!(near(mask_at(&s, x), 1.0 - before[i], 0.02), "depth {depth} x {x}");
        }
        s.execute(REFINE_CMD, json!({"operation": "invert"})).unwrap();
        // Contrast: below the middle goes down, above goes up, the ends stay.
        s.execute(REFINE_CMD, json!({"operation": "contrast", "amount": 1.0})).unwrap();
        assert!(mask_at(&s, 5) < before[0] - 0.05, "depth {depth}: {}", mask_at(&s, 5));
        assert!(near(mask_at(&s, 35), 1.0, 0.01));
    }
}

#[test]
fn refine_feather_softens_an_edge() {
    let mut s = session_depth(8);
    // Pure red under a red-channel mask: x 20..30 is 1.0 and its neighbours 0.
    s.execute(CMD, json!({"kind": "lights", "degree": 6, "output": "layerMask", "source": "red"})).unwrap();
    let (left, inside) = (mask_at(&s, 19), mask_at(&s, 20));
    s.execute(REFINE_CMD, json!({"operation": "feather", "amount": 3})).unwrap();
    assert!(mask_at(&s, 19) > left + 0.05, "{} vs {left}", mask_at(&s, 19));
    assert!(mask_at(&s, 20) < inside - 0.05, "{} vs {inside}", mask_at(&s, 20));
}

#[test]
fn refine_works_on_a_selection_and_a_channel_in_one_history_step_each() {
    let mut s = session_depth(8);
    s.execute(CMD, json!({"kind": "lights", "degree": 1, "output": "selection"})).unwrap();
    let before = sel::mask_from_surface(doc(&s).selection.as_ref(), doc(&s).bounds());
    s.execute(REFINE_CMD, json!({"target": "selection", "operation": "invert"})).unwrap();
    let after = sel::mask_from_surface(doc(&s).selection.as_ref(), doc(&s).bounds());
    assert!(near(before[5 + 5 * 40], 1.0 - after[5 + 5 * 40], 0.02));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(sel::mask_from_surface(doc(&s).selection.as_ref(), doc(&s).bounds()), before);

    s.execute(CMD, json!({"kind": "darks", "degree": 1, "output": "channel"})).unwrap();
    let c = doc(&s).channels.len() - 1;
    let was = channel_at(&s, c, 5);
    s.execute(REFINE_CMD, json!({"target": "channel", "operation": "invert"})).unwrap();
    assert!(near(channel_at(&s, c, 5), 1.0 - was, 0.02));
}

#[test]
fn refine_refuses_what_it_cannot_do() {
    let mut s = session_depth(8);
    assert!(s.execute(REFINE_CMD, json!({"operation": "invert"})).is_err(), "no mask yet");
    assert!(s.execute(REFINE_CMD, json!({"target": "selection", "operation": "invert"})).is_err(), "no selection");
    s.execute(CMD, json!({"kind": "lights", "output": "layerMask"})).unwrap();
    assert!(s.execute(REFINE_CMD, json!({"operation": "sharpen"})).is_err());
    assert!(s.execute(REFINE_CMD, json!({"operation": "contrast", "amount": 2})).is_err());
    assert!(s.execute(REFINE_CMD, json!({"operation": "feather", "amount": -1})).is_err());
    assert!(s.execute(REFINE_CMD, json!({"target": "paper", "operation": "invert"})).is_err());
}
