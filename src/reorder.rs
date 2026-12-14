use crate::{App, Library, colors, deadlock, online_view, primary};
use eframe::egui::{
    self, Align, Align2, Button, CursorIcon, Layout, Rect, Sense, Stroke, Ui, vec2,
};

const HEIGHT: f32 = 54.0;
const STEP: f32 = HEIGHT + 8.0;

pub(super) struct Draft {
    profile: usize,
    name: String,
    folders: Vec<String>,
    sort: RowOrder,
}

pub(crate) struct RowOrder {
    pub(crate) order: Vec<usize>,
    offsets: Vec<f32>,
    drag: Option<(usize, f32)>, // current slot and grab offset
}

impl Draft {
    fn new(library: &Library) -> Self {
        let profile = library.profile();
        let count = profile.mods.len();
        Self {
            profile: library.active,
            name: profile.name.clone(),
            folders: profile.mods.iter().map(|m| m.folder.clone()).collect(),
            sort: RowOrder::new(count),
        }
    }
}

impl RowOrder {
    pub(crate) fn new(count: usize) -> Self {
        Self {
            order: (0..count).collect(),
            offsets: (0..count).map(|i| i as f32 * STEP).collect(),
            drag: None,
        }
    }

    fn move_to(&mut self, from: usize, to: usize) {
        if from != to {
            let index = self.order.remove(from);
            self.order.insert(to, index);
        }
    }

    pub(crate) fn rows(
        &mut self,
        ui: &mut Ui,
        removable: bool,
        mut content: impl FnMut(&mut Ui, usize, Rect, Rect),
    ) -> Option<usize> {
        let last = self.order.len().checked_sub(1)?;
        let extra = if removable { 36. } else { 0. };
        let mut remove = None;
        let (_, list) = ui.allocate_space(vec2(ui.available_width(), last as f32 * STEP + HEIGHT));
        let row = |offset: f32| {
            Rect::from_min_size(list.min + vec2(0.0, offset), vec2(list.width(), HEIGHT))
        };
        let dt = ui.input(|i| i.stable_dt.min(0.05));
        if let Some((slot, grab)) = self.drag {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                let offset = (pos.y - list.top() - grab).clamp(0.0, last as f32 * STEP);
                let to = (offset / STEP).round() as usize;
                self.offsets[self.order[slot]] = offset;
                self.move_to(slot, to);
                self.drag = Some((to, grab));
                let clip = ui.clip_rect();
                let edge = |gap: f32| (1.0 - gap / 44.0).clamp(0.0, 1.0);
                let speed = edge(pos.y - clip.top()) - edge(clip.bottom() - pos.y);
                if (speed > 0.0 && list.top() < clip.top())
                    || (speed < 0.0 && list.bottom() > clip.bottom())
                {
                    ui.scroll_with_delta_animation(
                        vec2(0.0, dt * speed * 620.0),
                        egui::style::ScrollAnimation::none(),
                    );
                    ui.ctx().request_repaint();
                }
            }
            if !ui.input(|i| i.pointer.primary_down() && i.focused) {
                self.drag = None;
            }
        }

        let moving = self.drag.map(|(slot, _)| slot);
        let mut step_move = None;
        let p = colors(ui);
        // Paint the grabbed row last so it follows the cursor above its neighbors.
        let easing = 1.0 - (-25.0 * dt).exp();
        for slot in (0..=last).filter(|s| Some(*s) != moving).chain(moving) {
            let index = self.order[slot];
            let held = moving == Some(slot);
            let offset = &mut self.offsets[index];
            let target = slot as f32 * STEP;
            if !held && *offset != target {
                *offset += (target - *offset) * easing;
                if (target - *offset).abs() < 0.4 {
                    *offset = target;
                } else {
                    ui.ctx().request_repaint();
                }
            }
            let rect = row(*offset);
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let id = ui.id().with(index);
            let mut area = rect;
            area.set_right(rect.right() - 84.0 - extra);
            let drag = ui
                .interact(area, id, Sense::drag())
                .on_hover_cursor(CursorIcon::Grab);
            if drag.drag_started_by(egui::PointerButton::Primary)
                && let Some(pos) = ui.input(|i| i.pointer.press_origin())
            {
                self.drag = Some((slot, pos.y - area.top()));
            }
            let fill = if held {
                p.selected
            } else if drag.hovered() {
                p.control
            } else if removable {
                p.base
            } else {
                p.panel
            };
            ui.painter().rect_filled(rect, 5, fill);
            if held {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                ui.painter().rect_stroke(
                    rect,
                    5,
                    Stroke::new(1.0_f32, p.accent),
                    egui::StrokeKind::Inside,
                );
            }
            let left = rect.left_center();
            for x in [14.0, 19.0] {
                for y in [-5.0, 0.0, 5.0] {
                    ui.painter().circle_filled(left + vec2(x, y), 1.4, p.muted);
                }
            }
            ui.painter().text(
                left + vec2(43.0, 0.0),
                Align2::CENTER_CENTER,
                slot + 1,
                egui::FontId::proportional(15.0),
                p.accent,
            );
            let icon = Rect::from_center_size(left + vec2(84.0, 0.0), vec2(38.0, 38.0));
            area.set_left(icon.right() + 10.0);
            content(ui, index, icon, area);
            if removable {
                let mut child =
                    ui.new_child(egui::UiBuilder::new().id_salt((id, "remove")).max_rect(
                        Rect::from_center_size(rect.right_center() - vec2(24., 0.), vec2(30., 30.)),
                    ));
                if child
                    .add_sized([30., 30.], Button::new("×"))
                    .on_hover_text("Remove from modpack")
                    .clicked()
                {
                    remove = Some(index);
                }
            }
            for (up, x, label, to) in [
                (true, -60.0, "Move up", slot.saturating_sub(1)),
                (false, -24.0, "Move down", (slot + 1).min(last)),
            ] {
                let center = rect.right_center() + vec2(x - extra, 0.0);
                let mut button_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt((id, up))
                        .max_rect(Rect::from_center_size(center, vec2(30.0, 30.0))),
                );
                if to == slot || moving.is_some() {
                    button_ui.disable();
                }
                let r = button_ui
                    .add_sized([30.0, 30.0], Button::new(""))
                    .on_hover_text(label);
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), label)
                });
                let y = if up { -2.5 } else { 2.5 };
                for x in [-5.0, 5.0] {
                    button_ui.painter().line_segment(
                        [center + vec2(x, -y), center + vec2(0.0, y)],
                        Stroke::new(1.5_f32, p.text),
                    );
                }
                if r.clicked() {
                    step_move = Some((slot, to));
                }
            }
        }
        if let Some((from, to)) = step_move {
            self.move_to(from, to);
            ui.scroll_to_rect(row(to as f32 * STEP), None);
            ui.ctx().request_repaint();
        }
        if let Some(index) = remove {
            self.drag = None;
            self.order.retain(|&i| i != index);
            for i in &mut self.order {
                if *i > index {
                    *i -= 1;
                }
            }
            self.offsets.remove(index);
        }
        remove
    }
}

pub(crate) fn row_labels(
    ui: &mut Ui,
    mut area: Rect,
    name: impl Into<egui::WidgetText>,
    detail: &str,
) {
    let gap = 2.;
    let text_height = 2. * ui.text_style_height(&egui::TextStyle::Body) + gap;
    area.set_top(area.center().y - text_height / 2.);
    let mut labels = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(Layout::top_down(Align::Min)),
    );
    labels.spacing_mut().item_spacing.y = gap;
    labels.add(egui::Label::new(name).truncate().selectable(false));
    labels.colored_label(colors(ui).muted, detail);
}

impl App {
    pub(super) fn reorder_button(&mut self, ui: &mut Ui, busy: bool) {
        let size = egui::Vec2::splat(online_view::VIEW_WIDTH);
        let r = ui
            .add_enabled(
                !busy && self.library.profile().mods.len() >= 2,
                Button::new("").min_size(size),
            )
            .on_hover_text("Reorder mods");
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), "Reorder mods")
        });
        let center = r.rect.center();
        let stroke = Stroke::new(
            1.5_f32,
            if r.enabled() {
                colors(ui).text
            } else {
                colors(ui).muted
            },
        );
        for sign in [-1.0, 1.0] {
            let tip = center + vec2(sign * 4.0, sign * 7.0);
            ui.painter()
                .line_segment([tip, tip - vec2(0.0, sign * 14.0)], stroke);
            for x in [-3.5, 3.5] {
                ui.painter()
                    .line_segment([tip, tip + vec2(x, -sign * 3.5)], stroke);
            }
        }
        if r.clicked() {
            self.reorder = Some(Draft::new(&self.library));
        }
    }

    pub(super) fn reorder_view(&mut self, ui: &mut Ui) {
        let Some(mut draft) = self.reorder.take() else {
            return;
        };
        let profile = self.library.profile();
        if self.library.active != draft.profile
            || profile.name != draft.name
            || draft
                .folders
                .iter()
                .ne(profile.mods.iter().map(|m| &m.folder))
        {
            self.notice = Some(crate::Notice::new("The profile changed. Reorder the mods again.".into(), true));
            return;
        }
        let (save, cancel) = ui
            .horizontal(|ui| {
                ui.heading("Load order");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let save = ui.add_sized([84.0, 32.0], primary(ui, "Save")).clicked();
                    let cancel = ui.add_sized([84.0, 32.0], Button::new("Cancel")).clicked();
                    (save, cancel)
                })
                .inner
            })
            .inner;
        if cancel || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            return;
        }
        if save {
            let mut next = self.library.clone();
            *next.mods_mut() = draft
                .sort
                .order
                .iter()
                .map(|&i| profile.mods[i].clone())
                .collect();
            match deadlock::save(&self.root, &next) {
                Ok(()) => {
                    self.library = next;
                    self.config_mods = None;
                    self.notice = None;
                    return;
                }
                Err(e) => self.notice = Some(crate::Notice::new(e.to_string(), true)),
            }
        }
        ui.colored_label(colors(ui).muted, "Drag a mod or use the arrows. On the next modded launch, the first enabled mod takes priority for shared files.");
        self.installed_media.update(ui.ctx());
        crate::scroll::show(egui::ScrollArea::vertical()
            .id_salt(("load order", draft.profile))
            .auto_shrink([false, false])
            , ui, |ui| {
                let catalog = crate::online::crygup_catalog();
                draft.sort.rows(ui, false, |ui, index, icon, area| {
                    let item = &self.library.profile().mods[index];
                    let own = crate::installed_icon_id(
                        item,
                        catalog.rows.iter().find(|r| r.installed_as(item)),
                        self.installed_manifests
                            .get(&item.folder)
                            .and_then(Option::as_ref),
                    );
                    self.installed_media.paint_icon(ui, item, icon, own);
                    row_labels(
                        ui,
                        area,
                        &item.name,
                        if item.enabled { "Enabled" } else { "Disabled" },
                    );
                });
            });
        self.reorder = Some(draft);
    }
}
