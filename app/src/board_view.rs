//! Dibujo de la placa: circuito impreso, componentes y pines que se pueden pulsar.

use std::collections::BTreeMap;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Stroke};

use crate::board::{Board, Slot};
use crate::espnow::EspNow;
use crate::PinState;

const BOARD_W: f32 = 260.0;
const TAG_W: f32 = 165.0;
const GAP: f32 = 12.0;
/// Espacio de la placa por encima y por debajo de las filas de pines.
const TOP: f32 = 46.0;
const BOTTOM: f32 = 52.0;

const GOLD: Color32 = Color32::from_rgb(212, 175, 55);
const SILVER: Color32 = Color32::from_rgb(185, 190, 196);
const SILK: Color32 = Color32::from_rgb(235, 238, 240);
const CHIP: Color32 = Color32::from_rgb(22, 22, 24);

const HIGH: Color32 = Color32::from_rgb(30, 140, 70);
const LOW: Color32 = Color32::from_rgb(70, 70, 95);
const ANALOG: Color32 = Color32::from_rgb(40, 90, 160);
const PWM: Color32 = Color32::from_rgb(150, 90, 30);

fn text(painter: &Painter, at: Pos2, align: Align2, size: f32, color: Color32, text: impl ToString) {
    painter.text(at, align, text, FontId::proportional(size), color);
}

/// Color y texto del estado de un pin; None si esta apagado.
fn state_of(state: Option<&PinState>) -> Option<(Color32, String)> {
    let s = state?;
    Some(match s.mode.as_str() {
        "off" => return None,
        "adc" => (ANALOG, format!("ADC {:.2} V", s.mv as f32 / 1000.0)),
        "pwm" => (PWM, format!("PWM {:.1}%", s.duty)),
        mode => {
            let direction = if mode == "output" { "OUT" } else { "IN" };
            let (color, level) = if s.value == 1 { (HIGH, "HIGH") } else { (LOW, "LOW") };
            (color, format!("{direction} {level}"))
        }
    })
}

/// LED integrado: (pin, se enciende con LOW).
fn led(board: Board) -> Option<(u8, bool)> {
    match board {
        Board::Esp32 => Some((2, false)),
        Board::Esp8266 => Some((2, true)),
        Board::Nano => Some((13, false)),
        Board::Atmega328 => None,
    }
}

/// Brillo del LED integrado, de 0 a 1, segun lo que hace su pin.
fn led_brightness(state: Option<&PinState>, active_low: bool) -> f32 {
    let level = match state {
        Some(s) if s.mode == "output" => f32::from(u8::from(s.value == 1)),
        Some(s) if s.mode == "pwm" => s.duty / 100.0,
        _ => return 0.0,
    };
    if active_low {
        1.0 - level
    } else {
        level
    }
}

fn draw_led(painter: &Painter, at: Pos2, brightness: f32) {
    let blue = Color32::from_rgb(70, 160, 255);
    if brightness > 0.0 {
        painter.circle_filled(at, 11.0, blue.gamma_multiply(0.35 * brightness));
    }
    let body = Rect::from_center_size(at, vec2(12.0, 7.0));
    painter.rect_filled(body, 1.5, Color32::from_rgb(60, 70, 80));
    painter.rect_filled(body.shrink(1.0), 1.0, blue.gamma_multiply(brightness));
    text(painter, at + vec2(0.0, 11.0), Align2::CENTER_CENTER, 9.0, SILK, "LED");
}

/// Indicadores TX y RX de ESP-NOW, a los lados del LED.
fn radio(painter: &Painter, center: Pos2, activity: Option<&EspNow>) {
    let off = Color32::from_gray(70);
    let tx = match activity {
        Some(a) if a.failing() => Color32::from_rgb(240, 80, 70),
        Some(a) if a.sending() => Color32::from_rgb(255, 170, 40),
        _ => off,
    };
    let rx = match activity {
        Some(a) if a.receiving() => Color32::from_rgb(80, 230, 120),
        _ => off,
    };
    let counts = activity.map(|a| (a.tx, a.rx));
    for (dx, color, name, count) in [
        (-46.0, tx, "TX", counts.map(|c| c.0)),
        (46.0, rx, "RX", counts.map(|c| c.1)),
    ] {
        let at = center + vec2(dx, 0.0);
        if color != off {
            painter.circle_filled(at, 10.0, color.gamma_multiply(0.35));
        }
        painter.circle_filled(at, 5.0, color);
        let label = count.map_or(name.to_string(), |c| format!("{name} {c}"));
        text(painter, at + vec2(0.0, 12.0), Align2::CENTER_CENTER, 9.0, SILK, label);
    }
    text(painter, center + vec2(0.0, 25.0), Align2::CENTER_CENTER, 9.0, SILVER, "ESP-NOW");
}

fn usb(painter: &Painter, board_rect: Rect, at_top: bool) {
    let y = if at_top { board_rect.top() + 6.0 } else { board_rect.bottom() - 6.0 };
    let outer = Rect::from_center_size(pos2(board_rect.center().x, y), vec2(54.0, 30.0));
    painter.rect_filled(outer, 3.0, SILVER);
    painter.rect_stroke(outer, 3.0, Stroke::new(1.0_f32, Color32::from_gray(90)));
    painter.rect_filled(outer.shrink2(vec2(10.0, 8.0)), 2.0, Color32::from_gray(80));
    text(painter, outer.center(), Align2::CENTER_CENTER, 9.0, Color32::WHITE, "USB");
}

fn button(painter: &Painter, at: Pos2, label: &str) {
    let base = Rect::from_center_size(at, vec2(22.0, 18.0));
    painter.rect_filled(base, 2.0, SILVER);
    painter.circle_filled(at, 5.0, Color32::from_gray(40));
    text(painter, at + vec2(0.0, 15.0), Align2::CENTER_CENTER, 9.0, SILK, label);
}

/// Modulo ESP con su antena impresa y la tapa metalica.
fn module(painter: &Painter, rect: Rect, name: &str) {
    painter.rect_filled(rect, 3.0, Color32::from_rgb(25, 45, 40));
    // Antena en zigzag.
    let top = rect.top() + 5.0;
    let step = (rect.width() - 16.0) / 8.0;
    let points: Vec<Pos2> = (0..=8)
        .flat_map(|i| {
            let x = rect.left() + 8.0 + i as f32 * step;
            let (a, b) = if i % 2 == 0 { (top + 18.0, top) } else { (top, top + 18.0) };
            [pos2(x, a), pos2(x, b)]
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(2.0_f32, GOLD)));

    let can = Rect::from_min_max(pos2(rect.left() + 6.0, top + 28.0), rect.max - vec2(6.0, 6.0));
    painter.rect_filled(can, 4.0, SILVER);
    painter.rect_stroke(can, 4.0, Stroke::new(1.0_f32, Color32::from_gray(120)));
    text(painter, can.center() - vec2(0.0, 8.0), Align2::CENTER_CENTER, 13.0, CHIP, name);
    text(painter, can.center() + vec2(0.0, 9.0), Align2::CENTER_CENTER, 9.0, Color32::from_gray(60), "ESPRESSIF");
}

/// Chip cuadrado girado 45 grados, como el del Nano.
fn square_chip(painter: &Painter, center: Pos2, radius: f32, name: &str) {
    let corners = vec![
        center + vec2(0.0, -radius),
        center + vec2(radius, 0.0),
        center + vec2(0.0, radius),
        center + vec2(-radius, 0.0),
    ];
    painter.add(egui::Shape::convex_polygon(corners, CHIP, Stroke::new(2.0_f32, SILVER)));
    text(painter, center, Align2::CENTER_CENTER, 10.0, SILK, name);
}

fn components(
    painter: &Painter,
    board: Board,
    area: Rect,
    pins: &BTreeMap<u8, PinState>,
    espnow: Option<&EspNow>,
) {
    let center = area.center().x;
    let brightness = led(board)
        .map_or(0.0, |(pin, active_low)| led_brightness(pins.get(&pin), active_low));
    match board {
        Board::Esp32 | Board::Esp8266 => {
            let (name, buttons) = if board == Board::Esp32 {
                ("ESP32-WROOM", ["EN", "BOOT"])
            } else {
                ("ESP-12E", ["RST", "FLASH"])
            };
            let height = (area.height() * 0.45).min(180.0);
            let body = Rect::from_min_size(pos2(center - 65.0, area.top() + 10.0), vec2(130.0, height));
            module(painter, body, name);
            draw_led(painter, pos2(center, body.bottom() + 22.0), brightness);
            radio(painter, pos2(center, body.bottom() + 22.0), espnow);

            let serial = Rect::from_center_size(pos2(center, body.bottom() + 76.0), vec2(40.0, 40.0));
            if serial.bottom() < area.bottom() - 40.0 {
                painter.rect_filled(serial, 2.0, CHIP);
                let label = if board == Board::Esp32 { "CP2102" } else { "CH340" };
                text(painter, serial.center(), Align2::CENTER_CENTER, 9.0, SILK, label);
            }
            let y = area.bottom() - 34.0;
            button(painter, pos2(center - 48.0, y), buttons[0]);
            button(painter, pos2(center + 48.0, y), buttons[1]);
        }
        Board::Nano => {
            let middle = area.center().y;
            square_chip(painter, pos2(center, middle - 20.0), 48.0, "ATMEGA328P");
            draw_led(painter, pos2(center, middle + 54.0), brightness);
            button(painter, pos2(center, middle + 100.0), "RESET");
            text(painter, pos2(center, area.top() + 48.0), Align2::CENTER_CENTER, 16.0, SILK, "NANO");
        }
        Board::Atmega328 => {
            text(painter, area.center(), Align2::CENTER_CENTER, 14.0, SILVER, "ATMEGA328P");
        }
    }
}

/// Dibuja la placa y devuelve el pin que se haya pulsado.
pub fn show(
    ui: &mut egui::Ui,
    board: Board,
    pins: &BTreeMap<u8, PinState>,
    names: &BTreeMap<u8, String>,
    selected: Option<u8>,
    espnow: Option<&EspNow>,
) -> Option<u8> {
    let (left, right) = board.layout();
    let rows = left.len().max(right.len());
    let row = ((ui.available_height() - TOP - BOTTOM - 30.0) / rows as f32).clamp(23.0, 31.0);
    let height = TOP + rows as f32 * row + BOTTOM;
    let width = 2.0 * (TAG_W + GAP) + BOARD_W;

    let (area, _) = ui.allocate_exact_size(vec2(width.max(ui.available_width()), height + 24.0), Sense::hover());
    let origin = pos2(area.center().x - width / 2.0, area.top() + 12.0);
    let body = Rect::from_min_size(origin + vec2(TAG_W + GAP, 0.0), vec2(BOARD_W, height));
    let painter = ui.painter_at(area);

    let chip_only = board == Board::Atmega328;
    // Cuerpo: el chip suelto es mas estrecho y deja sitio para las patas.
    let shape = if chip_only { body.shrink2(vec2(22.0, 0.0)) } else { body };
    let fill = match board {
        Board::Esp32 => Color32::from_rgb(24, 38, 52),
        Board::Esp8266 => Color32::from_rgb(30, 30, 34),
        Board::Nano => Color32::from_rgb(20, 70, 140),
        Board::Atmega328 => CHIP,
    };
    painter.rect_filled(shape, 8.0, fill);
    painter.rect_stroke(shape, 8.0, Stroke::new(1.5_f32, Color32::from_gray(110)));

    if chip_only {
        // Muesca que marca la pata 1.
        painter.circle_filled(pos2(shape.center().x, shape.top()), 13.0, ui.visuals().panel_fill);
        painter.circle_filled(shape.left_top() + vec2(14.0, 18.0), 4.0, Color32::from_gray(90));
    } else {
        for corner in [
            shape.left_top() + vec2(13.0, 13.0),
            shape.right_top() + vec2(-13.0, 13.0),
            shape.left_bottom() + vec2(13.0, -13.0),
            shape.right_bottom() + vec2(-13.0, -13.0),
        ] {
            painter.circle_filled(corner, 7.0, GOLD);
            painter.circle_filled(corner, 4.0, ui.visuals().panel_fill);
        }
        usb(&painter, shape, board == Board::Nano);
    }

    let inner = Rect::from_min_max(
        pos2(body.left() + 55.0, body.top() + 14.0),
        pos2(body.right() - 55.0, body.bottom() - 18.0),
    );
    components(&painter, board, inner, pins, espnow);

    let mut clicked = None;
    for (slots, is_left) in [(left, true), (right, false)] {
        // Sentido hacia fuera de la placa.
        let out = if is_left { -1.0 } else { 1.0 };
        let edge = if is_left { body.left() } else { body.right() };
        for (i, slot) in slots.into_iter().enumerate() {
            let y = body.top() + TOP + (i as f32 + 0.5) * row;
            let pad = pos2(edge - out * 13.0, y);
            let silk_at = pos2(edge - out * if chip_only { 30.0 } else { 24.0 }, y);
            let silk_align = if is_left { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
            let tag = Rect::from_center_size(
                pos2(edge + out * (GAP + TAG_W / 2.0), y),
                vec2(TAG_W, row - 4.0),
            );

            let pin = match slot {
                Slot::Gpio(pin) => Some(pin),
                Slot::Fixed(_) => None,
            };
            let state = pin.and_then(|p| state_of(pins.get(&p)));

            if chip_only {
                let leg = Rect::from_x_y_ranges(
                    egui::Rangef::new((edge - out * 22.0).min(edge), (edge - out * 22.0).max(edge)),
                    egui::Rangef::new(y - 4.0, y + 4.0),
                );
                painter.rect_filled(leg, 1.0, state.as_ref().map_or(SILVER, |s| s.0));
            } else {
                painter.circle_filled(pad, 7.0, state.as_ref().map_or(GOLD, |s| s.0));
                painter.circle_filled(pad, 3.0, Color32::from_gray(25));
            }

            // Serigrafia: solo el nombre corto, sin lo que va entre parentesis.
            let silk = match slot {
                Slot::Gpio(p) => board.label(p).split(" (").next().unwrap_or_default().to_string(),
                // En el chip el numero de pata no forma parte del nombre.
                Slot::Fixed(name) => name.split("  ").last().unwrap_or_default().to_string(),
            };
            text(&painter, silk_at, silk_align, 10.0, SILK, silk.replace(" (memoria)", ""));

            let Some(pin) = pin else { continue };
            let reserved = board.is_reserved(pin);
            // La zona pulsable cubre la etiqueta y el pad.
            let hit = tag.union(Rect::from_center_size(pad, vec2(18.0, row - 4.0)));
            let sense = if reserved { Sense::hover() } else { Sense::click() };
            let mut response = ui.interact(hit, ui.id().with(("pin", pin)), sense);

            let fill = match &state {
                Some((color, _)) => *color,
                None if response.hovered() && !reserved => ui.visuals().widgets.hovered.bg_fill,
                None => ui.visuals().widgets.inactive.bg_fill,
            };
            painter.rect_filled(tag, 5.0, fill);
            if selected == Some(pin) {
                painter.rect_stroke(tag, 5.0, Stroke::new(2.0_f32, Color32::WHITE));
            } else if response.hovered() && !reserved {
                painter.rect_stroke(tag, 5.0, Stroke::new(1.0_f32, SILVER));
            }
            let title = match names.get(&pin) {
                Some(name) => name.chars().take(10).collect(),
                None => board.label(pin),
            };
            let status = if reserved {
                "USB".to_string()
            } else {
                state.map(|s| s.1).unwrap_or_default()
            };
            let color = if reserved { Color32::GRAY } else { Color32::WHITE };
            text(&painter, tag.left_center() + vec2(7.0, 0.0), Align2::LEFT_CENTER, 11.5, color, title);
            text(&painter, tag.right_center() - vec2(7.0, 0.0), Align2::RIGHT_CENTER, 11.5, color, status);

            if let Some(name) = names.get(&pin) {
                response = response.on_hover_text(format!("{}: {name}", board.label(pin)));
            }
            if response.clicked() {
                clicked = Some(pin);
            }
        }
    }
    clicked
}
