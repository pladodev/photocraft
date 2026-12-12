//! The Luminosity Masks panel (a tab of the Layers card, after Paths): one click makes a Lights,
//! Darks or Midtones mask of degree 1 to 6, or a colour mask, from the composite or the active
//! layer, and puts it on the active layer's mask, in a new alpha channel or in the selection.
//!
//! The panel computes nothing: every click runs the engine's `mask.luminosity` command, so agents
//! and scripts get the same masks through the control channel, the CLI and MCP. What the panel
//! remembers (output, source, colour narrowing) lives in egui's per-session memory, not in the
//! document, so it is not saved or recorded.

mod preview;

use egui::{Color32, RichText};
use photocraft_algo::luminosity::MAX_DEGREE;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::theme::Tokens;

/// Where a mask goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    LayerMask,
    Channel,
    Selection,
}

impl Output {
    const ALL: [Output; 3] = [Output::LayerMask, Output::Channel, Output::Selection];

    /// The `output` value `mask.luminosity` takes.
    fn id(self) -> &'static str {
        match self {
            Output::LayerMask => "layerMask",
            Output::Channel => "channel",
            Output::Selection => "selection",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Output::LayerMask => "Layer mask",
            Output::Channel => "Channel",
            Output::Selection => "Selection",
        }
    }
}

/// How a selection output combines with the selection already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    New,
    Add,
    Subtract,
    Intersect,
}

impl Operation {
    const ALL: [Operation; 4] = [Operation::New, Operation::Add, Operation::Subtract, Operation::Intersect];

    fn id(self) -> &'static str {
        match self {
            Operation::New => "new",
            Operation::Add => "add",
            Operation::Subtract => "subtract",
            Operation::Intersect => "intersect",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Operation::New => "New",
            Operation::Add => "Add",
            Operation::Subtract => "Subtract",
            Operation::Intersect => "Intersect",
        }
    }

    /// The operation a click makes with `modifiers` held: Shift adds, Alt subtracts, both intersect.
    fn with_modifiers(self, m: egui::Modifiers) -> Operation {
        match (m.shift, m.alt) {
            (true, true) => Operation::Intersect,
            (true, false) => Operation::Add,
            (false, true) => Operation::Subtract,
            _ => self,
        }
    }
}

/// The gray the tonal masks follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Luminosity,
    Red,
    Green,
    Blue,
}

impl Source {
    const ALL: [Source; 4] = [Source::Luminosity, Source::Red, Source::Green, Source::Blue];

    fn id(self) -> &'static str {
        match self {
            Source::Luminosity => "luminosity",
            Source::Red => "red",
            Source::Green => "green",
            Source::Blue => "blue",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Source::Luminosity => "Luminosity",
            Source::Red => "Red",
            Source::Green => "Green",
            Source::Blue => "Blue",
        }
    }
}

/// Adjustment layers the mask can be made for: label and the `layer.newAdjustmentLayer.` suffix.
const ADJUSTMENTS: [(&str, &str); 8] = [
    ("Curves", "curves"),
    ("Levels", "levels"),
    ("Hue/Saturation", "hueSaturation"),
    ("Brightness/Contrast", "brightnessContrast"),
    ("Color Balance", "colorBalance"),
    ("Vibrance", "vibrance"),
    ("Exposure", "exposure"),
    ("Black & White", "blackWhite"),
];

/// What the panel remembers between frames.
#[derive(Clone, Debug)]
struct PanelState {
    output: Output,
    /// Sample the composite (true) or only the active layer.
    composite: bool,
    /// The tone a colour mask is narrowed by (`lights`, `darks`, `midtones`), if any.
    colour_tone: Option<&'static str>,
    colour_degree: u32,
    /// How a selection output combines with the current selection; Shift adds, Alt subtracts and
    /// both intersect for one click.
    operation: Operation,
    /// The gray the tonal masks follow: the luminosity or one colour channel.
    source: Source,
    /// An adjustment layer to create under the mask (layer mask output only).
    adjustment: Option<&'static str>,
    /// Contrast strength 0..1 and feather radius in pixels for the touch-ups.
    contrast: f32,
    feather: f32,
    /// The last refusal from the engine, shown until the next click.
    error: Option<String>,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            output: Output::LayerMask,
            composite: true,
            colour_tone: None,
            colour_degree: 1,
            operation: Operation::New,
            source: Source::Luminosity,
            adjustment: None,
            contrast: 0.5,
            feather: 4.0,
            error: None,
        }
    }
}

const TONES: [(&str, &str); 3] = [("Lights", "lights"), ("Darks", "darks"), ("Midtones", "midtones")];

/// Colour families: label, command kind, button fill.
const COLOURS: [(&str, &str, Color32); 6] = [
    ("Reds", "reds", Color32::from_rgb(190, 60, 60)),
    ("Yellows", "yellows", Color32::from_rgb(180, 150, 30)),
    ("Greens", "greens", Color32::from_rgb(60, 150, 70)),
    ("Cyans", "cyans", Color32::from_rgb(40, 150, 160)),
    ("Blues", "blues", Color32::from_rgb(70, 100, 190)),
    ("Magentas", "magentas", Color32::from_rgb(170, 70, 160)),
];

fn state_id() -> egui::Id {
    egui::Id::unique("luminosity-panel-state")
}

/// The `mask.luminosity` params for one click. A tonal kind carries its `degree`; a colour kind
/// carries the panel's narrowing tone and degree instead.
fn mask_params(kind: &str, degree: u32, st: &PanelState) -> Value {
    let mut p = json!({ "kind": kind, "output": st.output.id(), "sampleAllLayers": st.composite });
    if st.output == Output::Selection {
        p["operation"] = json!(st.operation.id());
    }
    let coloured = COLOURS.iter().any(|(_, k, _)| *k == kind);
    if !coloured && st.source != Source::Luminosity {
        p["source"] = json!(st.source.id());
    }
    if coloured {
        if let Some(tone) = st.colour_tone {
            p["tone"] = json!(tone);
            p["toneDegree"] = json!(st.colour_degree);
        }
    } else {
        p["degree"] = json!(degree);
    }
    p
}

/// Runs one mask; the engine's refusal (no layer to mask, a locked layer…) is kept for the panel.
fn create(app: &mut PhotocraftApp, kind: &str, degree: u32, st: &mut PanelState) {
    // An adjustment layer is made first so the mask lands on it; if the mask is refused the empty
    // layer is taken back, so a failed click leaves the document as it was.
    let adjustment = st.adjustment.filter(|_| st.output == Output::LayerMask);
    if let Some(id) = adjustment {
        if let Err(e) = app.run(&format!("layer.newAdjustmentLayer.{id}"), json!({})) {
            st.error = Some(e.to_string());
            return;
        }
    }
    st.error = app.run("mask.luminosity", mask_params(kind, degree, st)).err();
    if st.error.is_some() && adjustment.is_some() {
        let _ = app.run("edit.undo", json!({}));
    }
}

/// Touches up the mask the output setting points at.
fn refine(app: &mut PhotocraftApp, operation: &str, amount: f32, st: &mut PanelState) {
    let mut p = json!({ "target": st.output.id(), "operation": operation });
    if operation != "invert" {
        p["amount"] = json!(amount);
    }
    st.error = app.run("mask.refine", p).err();
}

pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    if app.session.active().is_none() {
        ui.add_space(6.0);
        ui.label(RichText::new(tl!("No document")).color(t.text_faint));
        return;
    }
    let ctx = ui.ctx().clone();
    let mut st = ctx.data_mut(|d| d.get_temp::<PanelState>(state_id())).unwrap_or_default();
    let mut click: Option<(&'static str, u32)> = None;
    let mut touch_up: Option<(&'static str, f32)> = None;

    ui.add_space(4.0);
    ui.label(RichText::new(tl!("Output")).color(t.text_faint));
    ui.horizontal_wrapped(|ui| {
        for o in Output::ALL {
            ui.selectable_value(&mut st.output, o, tl!(o.label()));
        }
    });
    if st.output == Output::Selection {
        ui.horizontal_wrapped(|ui| {
            for o in Operation::ALL {
                ui.selectable_value(&mut st.operation, o, tl!(o.label())).on_hover_text(tl!("Hold Shift to add, Alt to subtract, Shift and Alt to intersect"));
            }
        });
    }
    if st.output == Output::LayerMask {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(tl!("New layer")).color(t.text_faint));
            egui::ComboBox::from_id_salt("luminosity-adjustment")
                .selected_text(st.adjustment.and_then(|id| ADJUSTMENTS.iter().find(|(_, k)| *k == id)).map_or_else(|| tl!("None"), |(label, _)| tl!(*label)))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.adjustment, None, tl!("None"));
                    for (label, id) in ADJUSTMENTS {
                        ui.selectable_value(&mut st.adjustment, Some(id), tl!(label));
                    }
                });
        });
    }
    ui.label(RichText::new(tl!("Source")).color(t.text_faint));
    ui.horizontal_wrapped(|ui| {
        for source in Source::ALL {
            ui.selectable_value(&mut st.source, source, tl!(source.label()));
        }
    });
    let mut layer_only = !st.composite;
    ui.checkbox(&mut layer_only, tl!("Active layer only"));
    st.composite = !layer_only;
    ui.separator();

    let modifiers = ui.input(|i| i.modifiers);
    egui::Grid::new("luminosity-tones").spacing([4.0, 4.0]).show(ui, |ui| {
        for (label, kind) in TONES {
            ui.label(tl!(label));
            for degree in 1..=MAX_DEGREE {
                let tip = format!("{} {degree}", tl!(label));
                let response = ui.button(degree.to_string());
                if st.composite {
                    let source = st.source;
                    let app: &PhotocraftApp = app;
                    response.clone().on_hover_ui(|ui| {
                        ui.label(&tip);
                        preview::hover(ui, app, kind, degree, source);
                    });
                } else {
                    response.clone().on_hover_text(tip);
                }
                if response.clicked() {
                    click = Some((kind, degree));
                }
            }
            ui.end_row();
        }
    });
    ui.separator();

    ui.label(RichText::new(tl!("Touch up")).color(t.text_faint));
    ui.horizontal_wrapped(|ui| {
        if ui.button(tl!("Invert")).clicked() {
            touch_up = Some(("invert", 0.0));
        }
        if ui.button(tl!("Contrast")).on_hover_text(tl!("Push the mask toward black and white")).clicked() {
            touch_up = Some(("contrast", st.contrast));
        }
        if ui.button(tl!("Feather")).on_hover_text(tl!("Soften the edges of the mask")).clicked() {
            touch_up = Some(("feather", st.feather));
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(tl!("Contrast")).color(t.text_faint));
        ui.add(egui::Slider::new(&mut st.contrast, 0.0..=1.0));
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(tl!("Feather")).color(t.text_faint));
        ui.add(egui::Slider::new(&mut st.feather, 0.0..=100.0).suffix(" px"));
    });
    ui.separator();

    ui.label(RichText::new(tl!("Colors")).color(t.text_faint));
    ui.horizontal_wrapped(|ui| {
        for (label, kind, fill) in COLOURS {
            let button = egui::Button::new(RichText::new(tl!(label)).color(Color32::WHITE)).fill(fill);
            if ui.add(button).clicked() {
                click = Some((kind, 1));
            }
        }
    });
    ui.label(RichText::new(tl!("Narrow by")).color(t.text_faint));
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut st.colour_tone, None, tl!("None"));
        for (label, kind) in TONES {
            ui.selectable_value(&mut st.colour_tone, Some(kind), tl!(label));
        }
    });
    if st.colour_tone.is_some() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(tl!("Degree")).color(t.text_faint));
            ui.add(egui::Slider::new(&mut st.colour_degree, 1..=MAX_DEGREE));
        });
    }

    if let Some((kind, degree)) = click {
        let chosen = st.operation;
        st.operation = chosen.with_modifiers(modifiers);
        create(app, kind, degree, &mut st);
        st.operation = chosen;
    } else if let Some((operation, amount)) = touch_up {
        refine(app, operation, amount, &mut st);
    }
    if let Some(error) = &st.error {
        ui.add_space(4.0);
        ui.label(RichText::new(error).color(t.text_faint));
    }
    ctx.data_mut(|d| d.insert_temp(state_id(), st));
}

#[cfg(test)]
mod tests;
