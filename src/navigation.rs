use crate::{
    App, Page,
    online_view::Tab as Online,
    wardrobe::{Kind, Tab},
};
use eframe::egui::{self, Context, PointerButton, Popup};

pub(crate) fn back_link(ui: &mut egui::Ui, text: &str) -> bool {
    use egui::{FontId, Sense, vec2};
    let label = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (ui.available_width() - 44.).max(24.),
        FontId::proportional(14.),
    );
    let (rect, r) = ui.allocate_exact_size(vec2(label.size().x + 44., 32.), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let p = crate::colors(ui);
    let hot = r.hovered() || r.has_focus();
    let ink = if hot { p.text } else { p.muted };
    let pen = egui::Stroke::new(1.5_f32, ink);
    let tip = rect.left_center() + vec2(10., 0.);
    if hot {
        ui.painter().rect_filled(rect, 5, p.hover);
    }
    for v in [vec2(5., -5.), vec2(5., 5.), vec2(14., 0.)] {
        ui.painter().line_segment([tip, tip + v], pen);
    }
    let r = if label.elided {
        r.on_hover_text(text)
    } else {
        r
    };
    ui.painter()
        .galley(tip + vec2(24., -label.size().y * 0.5), label, ink);
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Page(Page),
    Wardrobe(Tab, Option<usize>),
    Online(Online, usize),
}

struct Visit {
    place: Place,
    category: Option<Kind>,
    text: String,
    revision: usize,
}

#[derive(Default)]
pub(super) struct History {
    visits: Vec<Visit>,
    cursor: usize,
}

impl App {
    fn place(&self) -> Place {
        match self.page {
            Page::Wardrobe => Place::Wardrobe(self.wardrobe.tab, self.wardrobe.selected),
            Page::OnlineMods => {
                let (tab, page, _) = self.online.position();
                Place::Online(tab, page)
            }
            page => Place::Page(page),
        }
    }

    pub(super) fn mouse_navigation(&mut self, ctx: &Context) {
        // Keep only navigation state. Never snapshot or restore profile data.
        let place = self.place();
        let h = &mut self.history;
        let previous = h.visits.get(h.cursor).map(|v| v.place);
        if previous != Some(place) {
            if matches!(previous, Some(Place::Wardrobe(_, Some(_))))
                && matches!(place, Place::Wardrobe(_, None))
                && h.cursor > 0
                && h.visits[h.cursor - 1].place == place
            {
                // The Wardrobe Back button also leaves a forward destination.
                h.cursor -= 1;
            } else {
                h.visits.truncate(h.cursor + 1);
                if h.visits.len() == 64 {
                    h.visits.remove(0);
                }
                h.cursor = h.visits.len();
                h.visits.push(Visit {
                    place,
                    category: None,
                    text: String::new(),
                    revision: 0,
                });
            }
        }
        let entry = &mut h.visits[h.cursor];
        match place {
            Place::Wardrobe(..) => {
                entry.category = self.wardrobe.category;
                if entry.text != self.wardrobe.query {
                    entry.text.clone_from(&self.wardrobe.query);
                }
            }
            Place::Online(..) => entry.revision = self.online.position().2,
            Place::Page(Page::ConfigEditor) => {
                if let Some((id, _)) = &self.config_editor {
                    if id != &entry.text {
                        entry.text.clone_from(id);
                    }
                } else {
                    entry.text.clear();
                }
            }
            _ => {}
        }
        let step = ctx.input(|i| {
            if i.pointer.button_pressed(PointerButton::Extra1) {
                -1
            } else if i.pointer.button_pressed(PointerButton::Extra2) {
                1
            } else {
                0
            }
        });
        if step == 0
            || self.reorder.is_some()
            || ctx.memory(|m| m.top_modal_layer().is_some())
            || Popup::is_any_open(ctx)
        {
            return;
        }
        if step == -1 && self.skin_preview.back() {
            ctx.request_repaint();
            return;
        }
        if self.page == Page::SoundEditor && self.sound.navigate(step) {
            ctx.request_repaint();
            return;
        }
        let mut next = h.cursor;
        loop {
            let Some(index) = next.checked_add_signed(step) else {
                return;
            };
            next = index;
            let Some(v) = h.visits.get(next) else { return };
            if self.library.hide_crygup_tab && matches!(v.place, Place::Online(Online::Crygup, _)) {
                continue;
            }
            if let Place::Online(tab, page) = v.place {
                self.online.revisit(tab, page, v.revision);
                // A different search can invalidate old page numbers.
                let (tab, page, _) = self.online.position();
                let actual = Place::Online(tab, page);
                if place == actual {
                    continue;
                }
                h.visits[next].place = actual;
            }
            break;
        }
        h.cursor = next;
        let visit = &h.visits[next];
        self.config_editor = None;
        match visit.place {
            Place::Page(Page::ConfigEditor) => {
                let id = visit.text.clone();
                self.open_mod_config(&id);
            }
            Place::Page(page) => self.page = page,
            Place::Online(..) => self.page = Page::OnlineMods,
            Place::Wardrobe(tab, selected) => {
                self.page = Page::Wardrobe;
                self.wardrobe.tab = tab;
                self.wardrobe.selected = selected;
                self.wardrobe.category = visit.category;
                self.wardrobe.query.clone_from(&visit.text);
            }
        }
        ctx.request_repaint();
    }
}
