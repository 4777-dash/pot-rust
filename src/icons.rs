use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, Vec2};

/// Renders a crisp, flat Fluent-style icon button with zero boxed chrome when idle.
pub fn icon_btn(
    ui: &mut egui::Ui,
    size: Vec2,
    active: bool,
    accent: Color32,
    draw: impl FnOnce(&egui::Painter, Rect, Color32),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if resp.is_pointer_button_down_on() {
            painter.rect_filled(
                rect,
                CornerRadius::same(5),
                Color32::from_rgba_unmultiplied(255, 255, 255, 16),
            );
        } else if resp.hovered() {
            painter.rect_filled(
                rect,
                CornerRadius::same(5),
                Color32::from_rgba_unmultiplied(255, 255, 255, 22),
            );
        } else if active {
            painter.rect_filled(
                rect,
                CornerRadius::same(5),
                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
            );
        }
        let color = if active {
            accent
        } else if resp.hovered() {
            Color32::from_rgb(245, 247, 250)
        } else {
            Color32::from_rgb(198, 204, 214)
        };
        draw(painter, rect, color);
    }
    resp
}

/// Primary circular play/pause button used in the transport bar.
pub fn play_pause_circle(
    ui: &mut egui::Ui,
    diameter: f32,
    is_playing: bool,
    accent: Color32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let center = rect.center();
        let bg = if resp.is_pointer_button_down_on() {
            accent.gamma_multiply(0.82)
        } else if resp.hovered() {
            accent.gamma_multiply(1.0)
        } else {
            Color32::from_rgb(238, 240, 244)
        };
        painter.circle_filled(center, diameter * 0.5, bg);
        let fg = Color32::from_rgb(18, 20, 24);
        if is_playing {
            draw_pause(painter, rect.shrink(diameter * 0.28), fg);
        } else {
            draw_play(
                painter,
                rect.shrink(diameter * 0.28).translate(Vec2::new(1.0, 0.0)),
                fg,
            );
        }
    }
    resp
}

pub fn draw_play(p: &egui::Painter, r: Rect, c: Color32) {
    let pts = vec![
        Pos2::new(r.left() + r.width() * 0.2, r.top() + r.height() * 0.12),
        Pos2::new(r.right() - r.width() * 0.1, r.center().y),
        Pos2::new(r.left() + r.width() * 0.2, r.bottom() - r.height() * 0.12),
    ];
    p.add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
}

pub fn draw_pause(p: &egui::Painter, r: Rect, c: Color32) {
    let bw = (r.width() * 0.26).max(2.0);
    let h = r.height() * 0.78;
    let cy = r.center().y;
    let left = Rect::from_center_size(Pos2::new(r.center().x - r.width() * 0.22, cy), Vec2::new(bw, h));
    let right = Rect::from_center_size(Pos2::new(r.center().x + r.width() * 0.22, cy), Vec2::new(bw, h));
    p.rect_filled(left, CornerRadius::same(1), c);
    p.rect_filled(right, CornerRadius::same(1), c);
}

pub fn draw_stop(p: &egui::Painter, r: Rect, c: Color32) {
    let sq = Rect::from_center_size(r.center(), Vec2::splat(r.width().min(r.height()) * 0.42));
    p.rect_filled(sq, CornerRadius::same(1), c);
}

pub fn draw_prev(p: &egui::Painter, r: Rect, c: Color32) {
    let s = r.shrink2(Vec2::new(r.width() * 0.28, r.height() * 0.28));
    let bar = Rect::from_min_max(
        Pos2::new(s.left(), s.top() + 0.5),
        Pos2::new(s.left() + 1.8, s.bottom() - 0.5),
    );
    p.rect_filled(bar, CornerRadius::same(0), c);
    let tri = vec![
        Pos2::new(s.right(), s.top()),
        Pos2::new(s.left() + 2.5, s.center().y),
        Pos2::new(s.right(), s.bottom()),
    ];
    p.add(egui::Shape::convex_polygon(tri, c, Stroke::NONE));
}

pub fn draw_next(p: &egui::Painter, r: Rect, c: Color32) {
    let s = r.shrink2(Vec2::new(r.width() * 0.28, r.height() * 0.28));
    let bar = Rect::from_min_max(
        Pos2::new(s.right() - 1.8, s.top() + 0.5),
        Pos2::new(s.right(), s.bottom() - 0.5),
    );
    p.rect_filled(bar, CornerRadius::same(0), c);
    let tri = vec![
        Pos2::new(s.left(), s.top()),
        Pos2::new(s.right() - 2.5, s.center().y),
        Pos2::new(s.left(), s.bottom()),
    ];
    p.add(egui::Shape::convex_polygon(tri, c, Stroke::NONE));
}

pub fn draw_volume(p: &egui::Painter, r: Rect, c: Color32, muted: bool, level: f64) {
    let s = r.shrink2(Vec2::new(r.width() * 0.24, r.height() * 0.24));
    let cy = s.center().y;
    let body = Rect::from_min_max(
        Pos2::new(s.left(), cy - s.height() * 0.22),
        Pos2::new(s.left() + s.width() * 0.28, cy + s.height() * 0.22),
    );
    p.rect_filled(body, CornerRadius::same(0), c);
    let cone = vec![
        Pos2::new(body.right() - 0.5, body.top()),
        Pos2::new(s.left() + s.width() * 0.58, s.top() + s.height() * 0.08),
        Pos2::new(s.left() + s.width() * 0.58, s.bottom() - s.height() * 0.08),
        Pos2::new(body.right() - 0.5, body.bottom()),
    ];
    p.add(egui::Shape::convex_polygon(cone, c, Stroke::NONE));

    let st = Stroke::new(1.3_f32, c);
    if muted || level <= 0.1 {
        let x0 = s.left() + s.width() * 0.72;
        let x1 = s.right();
        let y0 = cy - s.height() * 0.2;
        let y1 = cy + s.height() * 0.2;
        p.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], st);
        p.line_segment([Pos2::new(x0, y1), Pos2::new(x1, y0)], st);
    } else {
        let wx = s.left() + s.width() * 0.74;
        p.line_segment(
            [Pos2::new(wx, cy - s.height() * 0.2), Pos2::new(wx + 1.4, cy)],
            st,
        );
        p.line_segment(
            [Pos2::new(wx + 1.4, cy), Pos2::new(wx, cy + s.height() * 0.2)],
            st,
        );
        if level >= 45.0 {
            let wx2 = s.left() + s.width() * 0.90;
            p.line_segment(
                [Pos2::new(wx2, cy - s.height() * 0.34), Pos2::new(wx2 + 1.6, cy)],
                st,
            );
            p.line_segment(
                [Pos2::new(wx2 + 1.6, cy), Pos2::new(wx2, cy + s.height() * 0.34)],
                st,
            );
        }
    }
}

pub fn draw_fullscreen(p: &egui::Painter, r: Rect, c: Color32, exit: bool) {
    let s = r.shrink2(Vec2::new(r.width() * 0.26, r.height() * 0.26));
    let st = Stroke::new(1.4_f32, c);
    let len = s.width().min(s.height()) * 0.32;
    if !exit {
        // Outward corners
        p.line_segment([s.left_top(), Pos2::new(s.left() + len, s.top())], st);
        p.line_segment([s.left_top(), Pos2::new(s.left(), s.top() + len)], st);
        p.line_segment([s.right_top(), Pos2::new(s.right() - len, s.top())], st);
        p.line_segment([s.right_top(), Pos2::new(s.right(), s.top() + len)], st);
        p.line_segment([s.left_bottom(), Pos2::new(s.left() + len, s.bottom())], st);
        p.line_segment([s.left_bottom(), Pos2::new(s.left(), s.bottom() - len)], st);
        p.line_segment([s.right_bottom(), Pos2::new(s.right() - len, s.bottom())], st);
        p.line_segment([s.right_bottom(), Pos2::new(s.right(), s.bottom() - len)], st);
    } else {
        // Inward corners
        let m = s.center();
        let off = s.width() * 0.18;
        p.line_segment([Pos2::new(m.x - off, m.y - off), Pos2::new(s.left(), m.y - off)], st);
        p.line_segment([Pos2::new(m.x - off, m.y - off), Pos2::new(m.x - off, s.top())], st);
        p.line_segment([Pos2::new(m.x + off, m.y - off), Pos2::new(s.right(), m.y - off)], st);
        p.line_segment([Pos2::new(m.x + off, m.y - off), Pos2::new(m.x + off, s.top())], st);
        p.line_segment([Pos2::new(m.x - off, m.y + off), Pos2::new(s.left(), m.y + off)], st);
        p.line_segment([Pos2::new(m.x - off, m.y + off), Pos2::new(m.x - off, s.bottom())], st);
        p.line_segment([Pos2::new(m.x + off, m.y + off), Pos2::new(s.right(), m.y + off)], st);
        p.line_segment([Pos2::new(m.x + off, m.y + off), Pos2::new(m.x + off, s.bottom())], st);
    }
}

pub fn draw_camera(p: &egui::Painter, r: Rect, c: Color32) {
    let s = r.shrink2(Vec2::new(r.width() * 0.22, r.height() * 0.28));
    let st = Stroke::new(1.3_f32, c);
    p.rect_stroke(s, CornerRadius::same(2), st, egui::StrokeKind::Inside);
    let bump = Rect::from_center_size(
        Pos2::new(s.center().x, s.top() - 1.2),
        Vec2::new(s.width() * 0.36, 2.6),
    );
    p.rect_filled(bump, CornerRadius::same(1), c);
    p.circle_stroke(s.center(), s.height() * 0.26, st);
}

pub fn draw_folder(p: &egui::Painter, r: Rect, c: Color32) {
    let s = r.shrink2(Vec2::new(r.width() * 0.22, r.height() * 0.26));
    let st = Stroke::new(1.3_f32, c);
    let body = Rect::from_min_max(Pos2::new(s.left(), s.top() + 2.5), s.right_bottom());
    p.rect_stroke(body, CornerRadius::same(1), st, egui::StrokeKind::Inside);
    let tab = Rect::from_min_max(
        s.left_top(),
        Pos2::new(s.left() + s.width() * 0.42, s.top() + 3.0),
    );
    p.rect_filled(tab, CornerRadius::same(1), c);
}

pub fn draw_pin(p: &egui::Painter, r: Rect, c: Color32) {
    let cx = r.center().x;
    let s = r.shrink2(Vec2::new(r.width() * 0.28, r.height() * 0.24));
    let st = Stroke::new(1.3_f32, c);
    p.line_segment([Pos2::new(cx - 3.5, s.top()), Pos2::new(cx + 3.5, s.top())], st);
    p.line_segment([Pos2::new(cx - 2.5, s.top()), Pos2::new(cx - 2.5, s.center().y)], st);
    p.line_segment([Pos2::new(cx + 2.5, s.top()), Pos2::new(cx + 2.5, s.center().y)], st);
    p.line_segment([Pos2::new(cx - 4.5, s.center().y), Pos2::new(cx + 4.5, s.center().y)], st);
    p.line_segment([Pos2::new(cx, s.center().y), Pos2::new(cx, s.bottom())], st);
}

pub fn draw_playlist(p: &egui::Painter, r: Rect, c: Color32) {
    let s = r.shrink2(Vec2::new(r.width() * 0.24, r.height() * 0.28));
    let st = Stroke::new(1.4_f32, c);
    let y0 = s.top() + 1.0;
    let y1 = s.center().y;
    let y2 = s.bottom() - 1.0;
    p.line_segment([Pos2::new(s.left(), y0), Pos2::new(s.right(), y0)], st);
    p.line_segment([Pos2::new(s.left(), y1), Pos2::new(s.right(), y1)], st);
    p.line_segment([Pos2::new(s.left(), y2), Pos2::new(s.right() - s.width() * 0.28, y2)], st);
}

pub fn draw_tracks(p: &egui::Painter, r: Rect, c: Color32) {
    let s = r.shrink2(Vec2::new(r.width() * 0.24, r.height() * 0.26));
    let st = Stroke::new(1.3_f32, c);
    p.rect_stroke(s, CornerRadius::same(2), st, egui::StrokeKind::Inside);
    let y1 = s.bottom() - s.height() * 0.34;
    let y2 = s.bottom() - s.height() * 0.18;
    p.line_segment([Pos2::new(s.left() + 2.5, y1), Pos2::new(s.right() - 2.5, y1)], st);
    p.line_segment([Pos2::new(s.left() + 2.5, y2), Pos2::new(s.right() - 4.5, y2)], st);
}

pub fn draw_sliders(p: &egui::Painter, r: Rect, c: Color32) {
    let s = r.shrink2(Vec2::new(r.width() * 0.24, r.height() * 0.26));
    let st = Stroke::new(1.3_f32, c);
    let y0 = s.top() + 1.5;
    let y1 = s.center().y;
    let y2 = s.bottom() - 1.5;
    p.line_segment([Pos2::new(s.left(), y0), Pos2::new(s.right(), y0)], st);
    p.line_segment([Pos2::new(s.left(), y1), Pos2::new(s.right(), y1)], st);
    p.line_segment([Pos2::new(s.left(), y2), Pos2::new(s.right(), y2)], st);
    p.circle_filled(Pos2::new(s.left() + s.width() * 0.3, y0), 1.9, c);
    p.circle_filled(Pos2::new(s.left() + s.width() * 0.72, y1), 1.9, c);
    p.circle_filled(Pos2::new(s.left() + s.width() * 0.44, y2), 1.9, c);
}

pub fn draw_repeat(p: &egui::Painter, r: Rect, c: Color32, is_one: bool) {
    let s = r.shrink2(Vec2::new(r.width() * 0.24, r.height() * 0.28));
    let st = Stroke::new(1.3_f32, c);
    p.rect_stroke(s, CornerRadius::same(2), st, egui::StrokeKind::Inside);
    if is_one {
        p.text(
            s.center(),
            egui::Align2::CENTER_CENTER,
            "1",
            egui::FontId::proportional(7.5),
            c,
        );
    }
}
