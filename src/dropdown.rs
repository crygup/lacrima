use eframe::egui::{
    self, Align, Button, Id, InnerResponse, Layout, Popup, PopupCloseBehavior, RectAlign, Ui, Vec2,
    WidgetText,
};

pub(crate) fn menu(response: &egui::Response) -> Popup<'_> {
    Popup::menu(response)
        .align(RectAlign::BOTTOM_END)
        .align_alternatives(&[
            RectAlign::TOP_END,
            RectAlign::BOTTOM_START,
            RectAlign::TOP_START,
        ])
}

/// A picker with its menu anchored to the arrow on the right.
pub(crate) struct Dropdown {
    id: Id,
    text: WidgetText,
    width: Option<f32>,
    height: Option<f32>,
    truncate: bool,
    close: PopupCloseBehavior,
}

impl Dropdown {
    pub fn from_id_salt(id: impl std::hash::Hash) -> Self {
        Self {
            id: Id::new(id),
            text: "".into(),
            width: None,
            height: None,
            truncate: false,
            close: PopupCloseBehavior::CloseOnClick,
        }
    }

    pub fn selected_text(mut self, text: impl Into<WidgetText>) -> Self {
        self.text = text.into();
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    pub fn close_behavior(mut self, close: PopupCloseBehavior) -> Self {
        self.close = close;
        self
    }

    pub fn show_ui<R>(
        self,
        ui: &mut Ui,
        items: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>> {
        let width = self.width.unwrap_or(ui.spacing().combo_width);
        let height = self.height.unwrap_or(ui.spacing().combo_height);
        let popup_id = ui.make_persistent_id(self.id);
        let icon = popup_id.with("arrow");
        let size = Vec2::new(width, ui.spacing().interact_size.y);
        let label = self.text.text().to_owned();
        let mut button = Button::new(self.text)
            .min_size(size)
            .selected(Popup::is_id_open(ui.ctx(), popup_id))
            .right_text(egui::Atom::custom(
                icon,
                Vec2::splat(ui.spacing().icon_width),
            ));
        if self.truncate {
            button = button.truncate();
        }
        let response = ui
            .allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                let output = button.atom_ui(ui);
                if let Some(rect) = output.rect(icon) {
                    let center = rect.center();
                    let color = ui.style().interact(&output.response).fg_stroke.color;
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![
                            center + egui::vec2(-5., -2.5),
                            center + egui::vec2(5., -2.5),
                            center + egui::vec2(0., 3.),
                        ],
                        color,
                        egui::Stroke::NONE,
                    ));
                }
                output.response
            })
            .inner;
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, response.enabled(), &label)
        });
        let inner = menu(&response)
            .id(popup_id)
            .width(response.rect.width())
            .close_behavior(self.close)
            .show(|ui| {
                ui.set_min_width(ui.available_width());
                crate::scroll::show(egui::ScrollArea::vertical().max_height(height), ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    items(ui)
                })
                .inner
            })
            .map(|r| r.inner);
        InnerResponse { response, inner }
    }
}
