use eframe::egui::{ScrollArea, Ui, scroll_area::{ScrollAreaOutput, ScrollSource}};
use std::ops::Range;

fn with_wheel(area: ScrollArea) -> ScrollArea {
    area.scroll_source(ScrollSource { drag: false, ..ScrollSource::ALL })
}

fn contain<R>(ui: &Ui, output: ScrollAreaOutput<R>) -> ScrollAreaOutput<R> {
    // At a scroll boundary egui leaves unused wheel input for the parent.
    let mut rect = output.inner_rect;
    if output.content_size.y > rect.height() {
        rect.max.x += ui.spacing().scroll.allocated_width();
    }
    if ui.rect_contains_pointer(rect) {
        ui.input_mut(|input| input.smooth_scroll_delta = Default::default());
    }
    output
}

pub fn show<R>(area: ScrollArea, ui: &mut Ui, draw: impl FnOnce(&mut Ui) -> R) -> ScrollAreaOutput<R> {
    let output = with_wheel(area).show(ui, draw);
    contain(ui, output)
}

pub fn show_rows<R>(area: ScrollArea, ui: &mut Ui, height: f32, rows: usize,
    draw: impl FnOnce(&mut Ui, Range<usize>) -> R) -> ScrollAreaOutput<R> {
    let output = with_wheel(area).show_rows(ui, height, rows, draw);
    contain(ui, output)
}
