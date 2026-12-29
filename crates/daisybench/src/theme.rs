//! Colours, and what looks the same in every panel.

use eframe::egui::{self, Color32, Stroke};

pub const BACKGROUND: Color32 = Color32::from_rgb(0x12, 0x15, 0x1a);
pub const PANEL: Color32 = Color32::from_rgb(0x1a, 0x1e, 0x25);
pub const GRID: Color32 = Color32::from_rgb(0x2a, 0x30, 0x39);
/// A circuit board under the parts.
pub const CIRCUIT_BOARD: Color32 = Color32::from_rgb(0x14, 0x20, 0x24);
pub const CIRCUIT_BOARD_EDGE: Color32 = Color32::from_rgb(0x3a, 0x7d, 0x78);
pub const BODY: Color32 = Color32::from_rgb(0x25, 0x2b, 0x35);
pub const OUTLINE: Color32 = Color32::from_rgb(0x46, 0x50, 0x5f);
pub const TEXT: Color32 = Color32::from_rgb(0xd5, 0xdc, 0xe4);
pub const DIM: Color32 = Color32::from_rgb(0x93, 0x9d, 0xab);
pub const ACCENT: Color32 = Color32::from_rgb(0x4c, 0xc2, 0xff);
pub const GOOD: Color32 = Color32::from_rgb(0x4a, 0xc9, 0x6b);
pub const WARNING: Color32 = Color32::from_rgb(0xe3, 0xb3, 0x41);
pub const ERROR: Color32 = Color32::from_rgb(0xff, 0x6b, 0x61);
pub const PIN: Color32 = Color32::from_rgb(0xd4, 0xa9, 0x4a);
pub const SUPPLY: Color32 = Color32::from_rgb(0xff, 0x9d, 0x6b);
pub const DISPLAY: Color32 = Color32::from_rgb(0xbf, 0xe8, 0xff);

/// For the lines in plots.
pub const TRACES: [Color32; 4] = [
    ACCENT,
    Color32::from_rgb(0xff, 0x8f, 0xc7),
    GOOD,
    Color32::from_rgb(0xff, 0xb8, 0x4d),
];

const WIRES: [Color32; 8] = [
    Color32::from_rgb(0x5b, 0xa8, 0xf5),
    Color32::from_rgb(0x4f, 0xc9, 0xb0),
    Color32::from_rgb(0x8f, 0xd1, 0x5a),
    Color32::from_rgb(0xe8, 0xc5, 0x4a),
    Color32::from_rgb(0xf0, 0x94, 0x54),
    Color32::from_rgb(0xec, 0x7f, 0xb4),
    Color32::from_rgb(0xb4, 0x8c, 0xf2),
    Color32::from_rgb(0x9a, 0xb4, 0xd0),
];

/// The same for a net every time.
pub fn wire(net: &str) -> Color32 {
    let hash = net.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    WIRES[(hash >> 8) as usize % WIRES.len()]
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        visuals.panel_fill = PANEL;
        visuals.window_fill = PANEL;
        visuals.extreme_bg_color = BACKGROUND;
        visuals.faint_bg_color = Color32::from_rgb(0x20, 0x25, 0x2d);
        visuals.selection.bg_fill = Color32::from_rgb(0x1f, 0x5a, 0x80);
        visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        visuals.hyperlink_color = ACCENT;
        visuals.warn_fg_color = WARNING;
        visuals.error_fg_color = ERROR;
        visuals.widgets.noninteractive.fg_stroke.color = TEXT;
        visuals.widgets.noninteractive.bg_stroke.color = Color32::from_rgb(0x30, 0x37, 0x42);
        visuals.widgets.inactive.fg_stroke.color = TEXT;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
    });
}

/// Space above and below the tabs at the top of a panel.
const HEADER_SPACE: i8 = 6;

/// The frame of a panel that has nothing but such tabs, with a line below.
pub fn header_frame() -> egui::Frame {
    let margin = egui::Margin::symmetric(8, HEADER_SPACE);
    egui::Frame::new().inner_margin(margin).fill(PANEL)
}

/// Tabs at the top of a panel, with a line below that goes from edge to edge.
pub fn header(ui: &mut egui::Ui, add_tabs: impl FnOnce(&mut egui::Ui)) {
    let space = f32::from(HEADER_SPACE);
    let margin = f32::from(egui::Frame::side_top_panel(ui.style()).inner_margin.top);
    ui.add_space(space - margin);
    let row = ui.horizontal(add_tabs).response.rect;
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    let y = row.bottom() + space;
    ui.painter().hline(ui.clip_rect().x_range(), y, line);
    ui.add_space(y + space - ui.cursor().top());
}

/// Parses colours like `#ff3b30` and a few names.
pub fn parse_color(text: &str) -> Option<Color32> {
    let named = match text.to_ascii_lowercase().as_str() {
        "red" => "#ff3b30",
        "green" => "#34c759",
        "blue" => "#0a84ff",
        "yellow" => "#ffd60a",
        "orange" => "#ff9f0a",
        "white" => "#ffffff",
        _ => text,
    };
    Color32::from_hex(named).ok()
}

/// What a sensor measures, with as many digits as its range deserves.
pub fn reading(value: f64, span: f64, unit: &str) -> String {
    let digits = match span {
        ..20.0 => 2,
        ..200.0 => 1,
        _ => 0,
    };
    format!("{value:.digits$} {unit}").trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_can_be_written_in_several_ways() {
        assert_eq!(parse_color("#ff0000"), Some(Color32::from_rgb(255, 0, 0)));
        assert_eq!(parse_color("Green"), parse_color("#34c759"));
        assert_eq!(parse_color("nonsense"), None);
    }

    #[test]
    fn nets_get_different_colours() {
        let names = ["CUTOFF", "KNOB_2", "MIX", "PEDAL", "ENC_A", "ENC_B"];
        let colors: std::collections::HashSet<_> = names.iter().map(|n| wire(n)).collect();
        assert!(colors.len() >= 4, "{colors:?}");
        assert_eq!(wire("TIME"), wire("TIME"));
    }
}
