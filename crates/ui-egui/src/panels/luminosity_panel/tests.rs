use super::*;

fn app_with_doc() -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 16})).unwrap();
    // Left half mid gray, right half the white Background.
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16, "mode": "replace"})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    *app
}

fn draw(app: &mut PhotocraftApp, ctx: &egui::Context) {
    crate::theme::install_fonts(ctx);
    let mut out = ctx.run_ui(Default::default(), |ui| show(app, ui));
    out.textures_delta.clear();
}

#[test]
fn params_for_a_tonal_mask() {
    let st = PanelState::default();
    let p = mask_params("lights", 3, &st);
    assert_eq!(p, json!({"kind": "lights", "output": "layerMask", "sampleAllLayers": true, "degree": 3}));
}

#[test]
fn params_for_a_colour_mask_follow_the_narrowing() {
    let mut st = PanelState { output: Output::Channel, composite: false, ..PanelState::default() };
    let plain = mask_params("reds", 1, &st);
    assert_eq!(plain, json!({"kind": "reds", "output": "channel", "sampleAllLayers": false}));
    st.colour_tone = Some("darks");
    st.colour_degree = 4;
    let narrowed = mask_params("reds", 1, &st);
    assert_eq!(narrowed["tone"], "darks");
    assert_eq!(narrowed["toneDegree"], 4);
    assert!(narrowed.get("degree").is_none());
}

#[test]
fn every_params_the_panel_can_build_is_accepted_by_the_engine() {
    let mut app = app_with_doc();
    for output in Output::ALL {
        for composite in [true, false] {
            for (_, kind) in TONES {
                for degree in 1..=MAX_DEGREE {
                    let mut st = PanelState { output, composite, ..PanelState::default() };
                    create(&mut app, kind, degree, &mut st);
                    assert_eq!(st.error, None, "{kind} {degree} -> {output:?}");
                }
            }
            for (_, kind, _) in COLOURS {
                for tone in [None, Some("lights"), Some("darks"), Some("midtones")] {
                    let mut st = PanelState { output, composite, colour_tone: tone, colour_degree: MAX_DEGREE, ..PanelState::default() };
                    create(&mut app, kind, 1, &mut st);
                    assert_eq!(st.error, None, "{kind} {tone:?} -> {output:?}");
                }
            }
        }
    }
}

#[test]
fn a_click_puts_the_mask_where_the_output_says() {
    let mut app = app_with_doc();
    let mut st = PanelState { output: Output::Channel, ..PanelState::default() };
    create(&mut app, "lights", 1, &mut st);
    assert_eq!(app.session.active().unwrap().doc.channels.len(), 1);

    st.output = Output::LayerMask;
    create(&mut app, "darks", 2, &mut st);
    let d = app.session.active().unwrap();
    assert!(d.doc.layer(d.active_layer.unwrap()).unwrap().mask.is_some());
}

#[test]
fn a_refusal_is_kept_for_display_and_cleared_by_the_next_success() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut st = PanelState::default();
    create(&mut app, "lights", 1, &mut st);
    assert!(st.error.is_some(), "no document open");
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    create(&mut app, "lights", 1, &mut st);
    assert_eq!(st.error, None);
}

#[test]
fn the_panel_draws_with_and_without_a_document() {
    let ctx = egui::Context::default();
    let mut empty = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    draw(&mut empty, &ctx);
    let mut app = app_with_doc();
    draw(&mut app, &ctx);
    draw(&mut app, &ctx);
}

#[test]
fn a_selection_click_carries_the_operation_and_a_channel_source_only_when_chosen() {
    let st = PanelState { output: Output::Selection, operation: Operation::Subtract, source: Source::Blue, ..PanelState::default() };
    let p = mask_params("darks", 2, &st);
    assert_eq!(p["operation"], "subtract");
    assert_eq!(p["source"], "blue");
    // A colour mask follows hue, not a channel, so it never carries a source.
    assert!(mask_params("reds", 1, &st).get("source").is_none());
    // Layer mask and channel outputs have no combining operation.
    let st = PanelState { output: Output::Channel, ..PanelState::default() };
    assert!(mask_params("lights", 1, &st).get("operation").is_none());
}

#[test]
fn shift_adds_alt_subtracts_and_both_intersect() {
    let none = egui::Modifiers::NONE;
    assert_eq!(Operation::New.with_modifiers(none), Operation::New);
    assert_eq!(Operation::Intersect.with_modifiers(none), Operation::Intersect);
    assert_eq!(Operation::New.with_modifiers(egui::Modifiers::SHIFT), Operation::Add);
    assert_eq!(Operation::New.with_modifiers(egui::Modifiers::ALT), Operation::Subtract);
    assert_eq!(Operation::New.with_modifiers(egui::Modifiers::SHIFT | egui::Modifiers::ALT), Operation::Intersect);
}

#[test]
fn every_source_and_operation_the_panel_offers_is_accepted_by_the_engine() {
    let mut app = app_with_doc();
    for source in Source::ALL {
        for operation in Operation::ALL {
            let mut st = PanelState { output: Output::Selection, operation, source, ..PanelState::default() };
            create(&mut app, "lights", 2, &mut st);
            assert_eq!(st.error, None, "{source:?} {operation:?}");
        }
    }
}

#[test]
fn a_mask_can_be_made_on_a_new_adjustment_layer_of_each_kind() {
    for (_, id) in ADJUSTMENTS {
        let mut app = app_with_doc();
        let before = app.session.active().unwrap().doc.layers.len();
        let mut st = PanelState { adjustment: Some(id), ..PanelState::default() };
        create(&mut app, "lights", 1, &mut st);
        assert_eq!(st.error, None, "{id}");
        let d = app.session.active().unwrap();
        assert_eq!(d.doc.layers.len(), before + 1, "{id}");
        let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
        assert!(layer.mask.is_some(), "{id}: the mask is on the new layer");
        assert!(layer.surface().is_none(), "{id}: and it is an adjustment layer, not a pixel layer");
    }
}

#[test]
fn a_refused_mask_takes_back_the_adjustment_layer() {
    let mut app = app_with_doc();
    let before = app.session.active().unwrap().doc.layers.len();
    // Sampling only the active layer is refused for a layer without pixels, which the new adjustment layer is.
    let mut st = PanelState { adjustment: Some("curves"), composite: false, ..PanelState::default() };
    create(&mut app, "lights", 1, &mut st);
    assert!(st.error.is_some());
    assert_eq!(app.session.active().unwrap().doc.layers.len(), before);
}

#[test]
fn touch_ups_work_on_the_mask_the_output_points_at() {
    let mut app = app_with_doc();
    let mut st = PanelState::default();
    create(&mut app, "lights", 1, &mut st);
    let mask_sum = |app: &PhotocraftApp| {
        let d = app.session.active().unwrap();
        let m = d.doc.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
        (0..32).map(|x| m.surface.sample_channel(x, 8, 0)).sum::<f32>()
    };
    let before = mask_sum(&app);
    refine(&mut app, "invert", 0.0, &mut st);
    assert_eq!(st.error, None);
    assert!((mask_sum(&app) - (32.0 - before)).abs() < 0.5);
    refine(&mut app, "contrast", 0.8, &mut st);
    refine(&mut app, "feather", 3.0, &mut st);
    assert_eq!(st.error, None);

    // No selection yet: the engine's refusal is kept for display.
    st.output = Output::Selection;
    refine(&mut app, "invert", 0.0, &mut st);
    assert!(st.error.is_some());
}

#[test]
fn the_hover_picture_shows_the_mask_on_a_reduced_copy_of_the_composite() {
    use photocraft_algo::luminosity::Tone;
    let mut app = app_with_doc();
    let proxy = preview::proxy_for(&app).expect("a document");
    assert!(proxy.size[0] > 0 && proxy.size[1] > 0 && proxy.size[0] * proxy.size[1] == proxy.px.len());
    let at = |img: &egui::ColorImage, left: bool| {
        let x = if left { 2 } else { img.size[0] - 3 };
        img.pixels[(img.size[1] / 2) * img.size[0] + x].r()
    };
    // Left half mid gray, right half white.
    let lights = preview::picture(&proxy, Tone::Lights, 1, Source::Luminosity);
    assert!(at(&lights, true) < at(&lights, false));
    let darks = preview::picture(&proxy, Tone::Darks, 1, Source::Luminosity);
    assert!(at(&darks, true) > at(&darks, false));
    // A gray image is the same through every channel.
    for source in [Source::Red, Source::Green, Source::Blue] {
        let img = preview::picture(&proxy, Tone::Lights, 2, source);
        let plain = preview::picture(&proxy, Tone::Lights, 2, Source::Luminosity);
        assert!(img.pixels.iter().zip(&plain.pixels).all(|(a, b)| a.r().abs_diff(b.r()) <= 1), "{source:?}");
    }
    // Another edit is another proxy: the cache is keyed on the revision.
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    let after = preview::proxy_for(&app).unwrap();
    assert_ne!(after.key, proxy.key);
    assert!(preview::picture(&after, Tone::Lights, 1, Source::Luminosity).pixels.iter().all(|p| p.r() == 0));
}
