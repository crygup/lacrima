use super::*;
use egui::{Align, Layout, RichText, Ui, vec2};

fn hero_name(id: Option<u32>) -> String {
    let Some(id) = id else {
        return "Unknown hero".into();
    };
    match id {
        1 => "Infernus",
        2 => "Seven",
        3 => "Vindicta",
        4 => "Lady Geist",
        6 => "Abrams",
        7 => "Wraith",
        8 => "McGinnis",
        10 => "Paradox",
        11 => "Dynamo",
        12 => "Kelvin",
        13 => "Haze",
        14 => "Holliday",
        15 => "Bebop",
        16 => "Calico",
        17 => "Grey Talon",
        18 => "Mo & Krill",
        19 => "Shiv",
        20 => "Ivy",
        25 => "Warden",
        27 => "Yamato",
        31 => "Lash",
        35 => "Viscous",
        48 => "Wrecker",
        50 => "Pocket",
        52 => "Mirage",
        53 => "Fathom",
        58 => "Vyper",
        60 => "Sinclair",
        61 => "Trapper",
        62 => "Raven",
        63 => "Mina",
        64 => "Drifter",
        65 => "Venator",
        66 => "Victor",
        67 => "Paige",
        69 => "The Doorman",
        72 => "Billy",
        76 => "Graves",
        77 => "Apollo",
        78 => "Deadman Danny",
        79 => "Rem",
        80 => "Silver",
        81 => "Celeste",
        84 => "Rat King",
        85 => "Solomon",
        86 => "Violet",
        87 => "Nurse Harrow",
        88 => "Baba",
        _ => return format!("Hero {id}"),
    }
    .into()
}

fn centered(ui: &mut Ui, width: f32, height: f32, draw: impl FnOnce(&mut Ui)) {
    let width = width.min(ui.available_width());
    ui.vertical_centered(|ui| {
        ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            draw(ui);
        });
    });
}

pub(super) fn search_controls(ui: &mut Ui, tab: &mut LookupTab, external: bool) -> (bool, bool) {
    let mut switch = false;
    let mut submit = false;
    centered(ui, 232., 0., |ui| {
        ui.horizontal(|ui| {
            for (source, name) in [(false, "Lacrima"), (true, "Deadlock API")] {
                if ui
                    .add_sized(
                        [112., 30.],
                        egui::Button::selectable(source == external, name),
                    )
                    .clicked()
                    && source != external
                {
                    switch = true;
                }
            }
        });
    });
    ui.add_space(6.);
    centered(ui, 630., 0., |ui| {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 96. - ui.spacing().item_spacing.x).max(40.);
            let field = crate::text_field(
                ui,
                [width, 36.],
                egui::TextEdit::singleline(&mut tab.query)
                    .font(egui::TextStyle::Body)
                    .vertical_align(Align::Center)
                    .margin(egui::Margin::symmetric(10, 4))
                    .hint_text(
                        RichText::new("Steam profile link or ID")
                            .color(crate::colors(ui).muted.gamma_multiply(0.80)),
                    )
                    .char_limit(256),
            );
            let ready = tab.search_job.is_none() && !tab.query.trim().is_empty();
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let label = if tab.search_job.is_some() && tab.requested_page.is_none() {
                "Loading"
            } else {
                "Look up"
            };
            let button = crate::primary(ui, label).min_size(vec2(96., 36.));
            submit = ui.add_enabled(ready, button).clicked() || (ready && enter);
        });
    });
    ui.add_space(12.);
    (switch, submit)
}

fn rate(wins: u64, decided: u64) -> String {
    if decided == 0 {
        return "–".into();
    }
    format!("{:.1}%", wins as f64 * 100. / decided as f64)
}

fn card(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(crate::colors(ui).panel)
        .corner_radius(6.)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            draw(ui);
        });
}

fn stats_for_mode(player: &Player, mode: &str) -> Stats {
    let mut total = Stats::default();
    for hero in player.heroes_by_mode.get(mode).into_iter().flatten() {
        let stats = &hero.stats;
        total.games += stats.games;
        total.wins += stats.wins;
        total.decided += stats.decided;
        for (sum, value) in [
            (&mut total.kills, stats.kills),
            (&mut total.deaths, stats.deaths),
            (&mut total.assists, stats.assists),
        ] {
            if let Some(value) = value {
                *sum.get_or_insert(0) += value;
            }
        }
    }
    total
}

fn metrics(ui: &mut Ui, player: &Player, overall: &Stats, views: &mut [usize; 6]) {
    let cols = if ui.available_width() >= 610. { 3 } else { 2 };
    let modes = [MODES[0], MODES[3], MODES[1], MODES[2]];
    let labels = ["Matches", "Wins", "Win rate", "Kills / deaths / assists"];
    for (row_index, row) in views.chunks_mut(cols).enumerate() {
        ui.columns(row.len(), |uis| {
            for (col, (ui, view)) in uis.iter_mut().zip(row).enumerate() {
                let index = row_index * cols + col;
                let (label, value, hint, cycle) = if index < labels.len() {
                    let (key, name) = modes[*view];
                    let by_mode;
                    let stats = if *view == 0 {
                        overall
                    } else {
                        by_mode = stats_for_mode(player, key);
                        &by_mode
                    };
                    let base = labels[index];
                    let label = if *view == 0 {
                        base.to_owned()
                    } else {
                        format!("{base} ({name})")
                    };
                    let value = match index {
                        0 => number(stats.games),
                        1 => number(stats.wins),
                        2 => rate(stats.wins, stats.decided),
                        _ => kda(stats.kills, stats.deaths, stats.assists),
                    };
                    (
                        label,
                        value,
                        format!("Show {}", modes[(*view + 1) % modes.len()].1),
                        modes.len(),
                    )
                } else {
                    let (key, name) = MODES[index - 3];
                    let (kind, values, hint) = if *view == 0 {
                        ("Average", &player.avg_souls, "Show total souls")
                    } else {
                        ("Total", &player.total_souls, "Show average souls")
                    };
                    let value = values
                        .get(key)
                        .copied()
                        .flatten()
                        .map(number)
                        .unwrap_or_else(|| "–".into());
                    (format!("{kind} souls · {name}"), value, hint.to_owned(), 2)
                };
                let palette = crate::colors(ui);
                let mut frame = egui::Frame::new()
                    .fill(palette.panel)
                    .corner_radius(6.)
                    .inner_margin(14)
                    .begin(ui);
                let body = &mut frame.content_ui;
                body.set_min_width(body.available_width());
                body.weak(&label);
                body.label(crate::title(&value, 23.).color(palette.accent));
                let response = frame.allocate_space(ui).interact(egui::Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("{label}: {value}"),
                    )
                });
                if response.hovered() || response.has_focus() {
                    frame.frame.fill = palette.hover;
                }
                frame.paint(ui);
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(hint)
                    .clicked()
                {
                    *view = (*view + 1) % cycle;
                }
            }
        });
    }
}

const MODES: [(&str, &str); 4] = [
    ("overall", "Overall"),
    ("standard", "Standard"),
    ("ranked", "Ranked"),
    ("street_brawl", "Street Brawl"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum HeroSort {
    #[default]
    MostGames,
    MostWins,
    HighestRate,
    LowestRate,
}

impl HeroSort {
    fn label(self) -> &'static str {
        match self {
            Self::MostGames => "Most games",
            Self::MostWins => "Most wins",
            Self::HighestRate => "Highest win rate",
            Self::LowestRate => "Lowest win rate",
        }
    }

    fn compare(self, a: &Hero, b: &Hero) -> std::cmp::Ordering {
        let (left, right) = (&a.stats, &b.stats);
        let order = match self {
            Self::MostGames => right.games.cmp(&left.games),
            Self::MostWins => right.wins.cmp(&left.wins),
            Self::HighestRate | Self::LowestRate => (left.decided == 0)
                .cmp(&(right.decided == 0))
                .then_with(|| {
                    let left_share = u128::from(left.wins) * u128::from(right.decided);
                    let right_share = u128::from(right.wins) * u128::from(left.decided);
                    if self == Self::HighestRate {
                        right_share.cmp(&left_share)
                    } else {
                        left_share.cmp(&right_share)
                    }
                }),
        };
        order
            .then_with(|| right.games.cmp(&left.games))
            .then_with(|| a.hero_id.cmp(&b.hero_id))
    }
}

const RECORDS_BODY_HEIGHT: f32 = 224.;

fn record_header(ui: &mut Ui, title: &str, controls: impl FnOnce(&mut Ui)) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 32.), egui::Sense::hover());
    let mut header = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(title)
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    header.spacing_mut().item_spacing.x = 6.;
    header.label(crate::title(title, 21.));
    let mut trailing = header.new_child(
        egui::UiBuilder::new()
            .max_rect(header.available_rect_before_wrap())
            .layout(Layout::right_to_left(Align::Center)),
    );
    trailing.spacing_mut().interact_size.y = rect.height();
    controls(&mut trailing);
    response
}

fn heroes(
    ui: &mut Ui,
    player: &Player,
    mode: &mut &'static str,
    sort: &mut HeroSort,
    external: bool,
) {
    card(ui, |ui| {
        record_header(ui, "Hero records", |ui| {
            let sort_width = (ui.available_width() * 0.55).min(140.);
            crate::dropdown::Dropdown::from_id_salt("hero record order")
                .width(sort_width)
                .truncate()
                .selected_text(sort.label())
                .show_ui(ui, |ui| {
                    for order in [
                        HeroSort::MostGames,
                        HeroSort::MostWins,
                        HeroSort::HighestRate,
                        HeroSort::LowestRate,
                    ] {
                        ui.selectable_value(sort, order, order.label());
                    }
                });
            let selected = MODES[1..]
                .iter()
                .find(|(id, _)| id == mode)
                .map_or("All games", |(_, label)| *label);
            crate::dropdown::Dropdown::from_id_salt("hero match mode")
                .width(ui.available_width().min(112.))
                .truncate()
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.selectable_value(mode, "all", "All games");
                    for (id, label) in &MODES[1..] {
                        ui.selectable_value(mode, *id, *label);
                    }
                });
        });
        let rows = if matches!(*mode, "" | "all") {
            player.heroes.as_slice()
        } else {
            player
                .heroes_by_mode
                .get(*mode)
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        let mut rows: Vec<_> = rows.iter().collect();
        rows.sort_unstable_by(|a, b| sort.compare(a, b));
        crate::scroll::show(egui::ScrollArea::vertical()
            .id_salt(("player heroes", player.account_id, external, *mode, *sort))
            .auto_shrink([false, false])
            .min_scrolled_height(RECORDS_BODY_HEIGHT)
            .max_height(RECORDS_BODY_HEIGHT), ui, |ui| {
                if rows.is_empty() {
                    ui.weak("No data found");
                }
                for h in rows {
                    let name = hero_name(h.hero_id);
                    ui.horizontal(|ui| {
                        ui.add(
                            crate::online_images::hero_portrait(ui.ctx(), &name)
                                .fit_to_exact_size(vec2(40., 40.)),
                        );
                        ui.vertical(|ui| {
                            ui.strong(&name);
                            let s = &h.stats;
                            ui.weak(format!(
                                "{} matches  ·  {} wins  ·  {}",
                                number(s.games),
                                number(s.wins),
                                rate(s.wins, s.decided)
                            ));
                        });
                    })
                    .response
                    .on_hover_text(format!(
                        "Kills / deaths / assists   {}",
                        kda(h.stats.kills, h.stats.deaths, h.stats.assists)
                    ));
                    ui.add_space(3.);
                }
            });
    });
}

fn partners(ui: &mut Ui, player: &Player, external: bool, friends: &mut bool) -> Option<Action> {
    let mut action = None;
    card(ui, |ui| {
        record_header(ui, "Duo partners", |ui| {
            if external {
                if ui.available_width() >= 250. {
                    ui.selectable_value(friends, true, "Likely parties");
                    ui.selectable_value(friends, false, "Frequent teammates");
                } else {
                    crate::dropdown::Dropdown::from_id_salt("duo group")
                        .width(ui.available_width().min(163.))
                        .selected_text(if *friends {
                            "Likely parties"
                        } else {
                            "Frequent teammates"
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(friends, false, "Frequent teammates");
                            ui.selectable_value(friends, true, "Likely parties");
                        });
                }
            }
        });
        let group = if external && *friends {
            &player.duos
        } else {
            &player.partners
        };
        let (_, body) = ui.allocate_space(vec2(ui.available_width(), RECORDS_BODY_HEIGHT));
        let row_height = body.height() / MODES.len() as f32;
        let palette = crate::colors(ui);
        for (index, (mode, label)) in MODES.iter().enumerate() {
            let top = body.top() + index as f32 * row_height;
            let row = egui::Rect::from_min_size(
                egui::pos2(body.left(), top),
                vec2(body.width(), row_height),
            );
            if index > 0 {
                ui.painter().hline(
                    row.x_range(),
                    top,
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
            }
            let font = egui::TextStyle::Body.resolve(ui.style());
            ui.painter().text(
                row.left_center(),
                egui::Align2::LEFT_CENTER,
                label,
                font.clone(),
                palette.accent,
            );
            let details = egui::Rect::from_min_max(row.min + vec2(88., 3.), row.max - vec2(0., 3.));
            let text_left = details.left() + 8.;
            let Some(p) = group.iter().find(|p| p.mode == *mode) else {
                ui.painter().text(
                    egui::pos2(text_left, row.center().y),
                    egui::Align2::LEFT_CENTER,
                    "No data found",
                    font,
                    palette.muted,
                );
                continue;
            };
            let name = p
                .name
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Steam {}", p.account_id));
            let tie = if p.tied > 0 {
                format!("  ·  tied with {}", number(p.tied))
            } else {
                String::new()
            };
            let score = format!(
                "{} shared  ·  {} wins  ·  {}{}",
                number(p.games),
                number(p.wins),
                rate(p.wins, p.decided),
                tie
            );
            let response = ui.interact(details, ui.id().with(("duo", mode)), egui::Sense::click());
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
            if response.hovered() || response.has_focus() {
                ui.painter().rect_filled(details, 4., palette.hover);
            }
            let width = (details.width() - 16.).max(1.);
            let line = |text: RichText| {
                egui::WidgetText::from(text).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    width,
                    egui::TextStyle::Body,
                )
            };
            let title = line(RichText::new(&name).strong());
            let stats = line(RichText::new(&score).color(palette.muted));
            let clipped = title.elided || stats.elided;
            let top = row.center().y - (title.size().y + stats.size().y + 2.) / 2.;
            let second = top + title.size().y + 2.;
            ui.painter()
                .galley(egui::pos2(text_left, top), title, palette.text);
            ui.painter()
                .galley(egui::pos2(text_left, second), stats, palette.muted);
            let hint = if clipped {
                format!("Look up {name}\n{score}")
            } else {
                format!("Look up {name}")
            };
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(hint)
                .clicked()
            {
                action = Some(Action::Partner(p.account_id));
            }
        }
    });
    action
}

fn short_souls(value: u64) -> String {
    if value < 1_000 {
        return number(value);
    }
    format!("{}k", number(value / 1_000))
}

fn team_total(
    roster: &[Participant],
    expected: usize,
    stat: impl Fn(&Participant) -> Option<u64>,
) -> Option<u64> {
    if roster.len() != expected {
        return None;
    }
    roster.iter().map(stat).sum()
}

fn team(
    ui: &mut Ui,
    label: &str,
    street_brawl: bool,
    roster: &[Participant],
    legacy: &[u32],
    target: Option<u32>,
    names: &mut avatar::PlayerNames,
    action: &mut Option<Action>,
) -> egui::Rect {
    let souls_total = if street_brawl {
        None
    } else {
        team_total(roster, 6, |p| p.net_worth)
    };
    let mut heading = label.to_owned();
    if let Some(kills) = team_total(roster, if street_brawl { 4 } else { 6 }, |p| p.kills) {
        let unit = if kills == 1 { "kill" } else { "kills" };
        heading.push_str(&format!(" · {} {unit}", number(kills)));
    }
    if let Some(souls) = souls_total {
        heading.push_str(&format!(" · {} souls", short_souls(souls)));
    }
    let has_icon = matches!(label, "Hidden King" | "Archmother");
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text = ui
        .painter()
        .layout_no_wrap(heading, font, crate::colors(ui).muted);
    let icon_width = if has_icon { 26. } else { 0. };
    let (header, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 24.), egui::Sense::hover());
    let left = header.center().x - (text.size().x + icon_width) * 0.5;
    if has_icon {
        let icon =
            egui::Rect::from_min_size(egui::pos2(left, header.center().y - 11.), vec2(22., 22.));
        crate::online_images::filter_icon(ui.ctx(), label).paint_at(ui, icon);
    }
    ui.painter().galley(
        egui::pos2(left + icon_width, header.center().y - text.size().y * 0.5),
        text,
        crate::colors(ui).muted,
    );
    if let Some(total) = souls_total {
        response.on_hover_text(format!("{} souls", number(total)));
    }
    let count = if roster.is_empty() {
        legacy.len()
    } else {
        roster.len()
    };
    if count == 0 {
        ui.vertical_centered(|ui| ui.weak("No lineup data"));
        return header;
    }
    let width = ui.available_width();
    let gaps = (count - 1) as f32 * 2.;
    let cell = ((width - gaps) / count as f32).clamp(1., 72.);
    let inset = ((width - gaps - cell * count as f32) * 0.5).max(0.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        ui.add_space(inset);
        for index in 0..count {
            let p = roster.get(index);
            let hero_id = if let Some(p) = p {
                p.hero_id
            } else {
                legacy.get(index).copied()
            };
            let hero = hero_name(hero_id);
            let account = p.and_then(|p| p.account_id).filter(|&id| id != 0);
            let own = account.is_some() && account == target;
            let score = p
                .filter(|p| p.kills.is_some() || p.deaths.is_some() || p.assists.is_some())
                .map(|p| kda(p.kills, p.deaths, p.assists).replace(' ', ""))
                .unwrap_or_else(|| "–".into());
            let sense = if account.is_some() {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            };
            let (rect, response) =
                ui.allocate_exact_size(vec2(cell, if street_brawl { 80. } else { 88. }), sense);
            let name = p
                .and_then(|p| p.name.as_deref())
                .filter(|n| !n.is_empty())
                .or_else(|| {
                    if response.hovered() || response.has_focus() {
                        names.resolve(ui.ctx(), account?)
                    } else {
                        None
                    }
                });
            let mut tooltip = match (name, account) {
                (Some(name), _) => format!("{name} · {hero}"),
                (None, Some(id)) => format!("Steam {id} · {hero}"),
                _ => format!("{hero} · Player unavailable"),
            };
            let souls = p.filter(|_| !street_brawl).and_then(|p| p.net_worth);
            if let Some(n) = souls {
                tooltip.push_str(&format!("\n{} souls", number(n)));
            }
            if account.is_some() {
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &tooltip)
                });
                if response.hovered() || response.has_focus() {
                    ui.painter().rect_filled(rect, 5., crate::colors(ui).hover);
                }
                if response.clicked()
                    && let Some(id) = account
                {
                    *action = Some(Action::Partner(id));
                }
            }
            let size = (cell - 2.).min(if own { 54. } else { 48. }).max(1.);
            let icon = egui::Rect::from_center_size(
                egui::pos2(rect.center().x, rect.top() + 27.),
                vec2(size, size),
            );
            crate::online_images::hero_portrait(ui.ctx(), &hero).paint_at(ui, icon);
            let palette = crate::colors(ui);
            let draw_line = |text: &str, y: f32, size: f32, color| {
                let font = egui::FontId::proportional(size);
                let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
                let scale = (cell / galley.size().x.max(1.)).min(1.);
                ui.painter().text(
                    egui::pos2(rect.center().x, y),
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(size * scale),
                    color,
                );
            };
            if let Some(souls) = souls {
                draw_line(&score, rect.top() + 63., 14., palette.text);
                draw_line(&short_souls(souls), rect.top() + 80., 12., palette.muted);
            } else {
                draw_line(&score, rect.top() + 71., 17., palette.text);
            }
            let response = if account.is_some() {
                response.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                response
            };
            response.on_hover_text(tooltip);
        }
    });
    header
}

fn match_card(
    ui: &mut Ui,
    m: &Match,
    player: &Player,
    sort: &str,
    names: &mut avatar::PlayerNames,
    action: &mut Option<Action>,
) {
    let target = player.account_id;
    let street_brawl = m.mode == "street_brawl";
    let mode = match (m.mode.as_str(), m.queue_mode) {
        ("street_brawl", _) => "Street Brawl",
        ("ranked", _) => "Ranked",
        (_, Some(7)) => "Hero Labs",
        (_, Some(8)) => "Placement",
        (_, Some(9)) => "Matchmaking",
        _ => "Standard",
    };
    let palette = crate::colors(ui);
    let (outcome, color) = match (m.outcome, m.result_status.as_deref(), m.won) {
        (Some(2), _, _) | (_, Some("draw"), _) => ("Draw", palette.text),
        (_, Some("cancelled"), _) => ("Cancelled", palette.muted),
        (Some(1), _, _) | (_, Some("server_error"), _) => ("Server error", palette.muted),
        (_, Some("not_scored"), _) => ("Not scored", palette.muted),
        (_, Some("penalized"), _) => ("Penalized", palette.muted),
        (_, Some("party_penalty"), _) => ("Party penalty", palette.muted),
        (_, _, Some(true)) => ("Win", palette.accent),
        (_, _, Some(false)) => ("Loss", palette.error),
        _ => ("Unknown", palette.muted),
    };
    let (home, away) = match m.player_team {
        Some(0) => ("Hidden King", "Archmother"),
        Some(1) => ("Archmother", "Hidden King"),
        _ => ("Player’s team", "Opposing team"),
    };
    card(ui, |ui| {
        let width = ui.available_width();
        let wide = width >= 720.;
        let body_height = if wide {
            24. + ui.spacing().item_spacing.y + if street_brawl { 80. } else { 88. }
        } else {
            62.
        };
        let score = |ui: &mut Ui| {
            let mut text = egui::text::LayoutJob::default();
            text.halign = Align::Center;
            let mut details = format!("\n{}", kda(m.kills, m.deaths, m.assists));
            if !street_brawl
                && sort == "most_souls"
                && let Some(souls) = m.net_worth
            {
                details.push_str(&format!("\n{} souls", short_souls(souls)));
            } else if sort == "best_streak"
                && let Some(streak) = m.win_streak
            {
                details.push_str(&format!("\nStreak {}", number(streak)));
            }
            for line in [
                crate::title(outcome, if outcome.len() > 5 { 18. } else { 29. })
                    .strong()
                    .color(color),
                RichText::new(details).size(16.).color(palette.muted),
            ] {
                line.append_to(
                    &mut text,
                    ui.style(),
                    egui::FontSelection::Default,
                    Align::Center,
                );
            }
            ui.add_sized(
                vec2(112., body_height),
                egui::Label::new(text).halign(Align::Center),
            )
            .on_hover_text(
                match m
                    .net_worth
                    .filter(|_| !street_brawl && sort == "most_souls")
                {
                    Some(n) => format!("Kills / deaths / assists\n{} souls", number(n)),
                    None => "Kills / deaths / assists".into(),
                },
            );
        };
        let timer = m.duration_s.filter(|s| *s > 0).map(|s| {
            RichText::new(format!("{}:{:02}", s / 60, s % 60))
                .size(15.)
                .color(palette.muted)
        });
        let mut teams = |ui: &mut Ui| {
            if ui.available_width() >= 585. {
                let (left, right) = ui.columns(2, |cols| {
                    let left = team(
                        &mut cols[0],
                        home,
                        street_brawl,
                        &m.teammates,
                        &m.allies,
                        target,
                        names,
                        action,
                    );
                    let right = team(
                        &mut cols[1],
                        away,
                        street_brawl,
                        &m.opponents,
                        &m.enemies,
                        None,
                        names,
                        action,
                    );
                    (left, right)
                });
                if let Some(text) = &timer {
                    let center = left.center().lerp(right.center(), 0.5);
                    let gap = egui::Rect::from_center_size(
                        center,
                        vec2(left.width() * 0.5, left.height()),
                    );
                    ui.place(gap, egui::Label::new(text.clone()).halign(Align::Center));
                }
            } else {
                team(
                    ui,
                    home,
                    street_brawl,
                    &m.teammates,
                    &m.allies,
                    target,
                    names,
                    action,
                );
                if let Some(text) = &timer {
                    ui.vertical_centered(|ui| ui.label(text.clone()));
                }
                team(
                    ui,
                    away,
                    street_brawl,
                    &m.opponents,
                    &m.enemies,
                    None,
                    names,
                    action,
                );
            }
        };
        ui.allocate_ui_with_layout(
            vec2(width, 0.),
            Layout::left_to_right(Align::Center),
            |ui| {
                let caption = |s| RichText::new(s).size(10.).color(palette.muted);
                ui.label(caption(mode.to_owned()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(caption(format!(
                        "{} · #{}",
                        date(m.start_time, "%b %d, %Y"),
                        m.match_id
                    )));
                });
            },
        );
        ui.allocate_ui_with_layout(vec2(width, 0.), Layout::left_to_right(Align::Min), |ui| {
            score(ui);
            if wide {
                let width = ui.available_width();
                ui.allocate_ui_with_layout(vec2(width, 0.), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(width);
                    teams(ui);
                });
            }
        });
        if !wide {
            teams(ui);
        }
    });
}

const MATCH_SORTS: [(&str, &str); 5] = [
    ("newest", "Most recent"),
    ("highest_kda", "Highest KDA"),
    ("lowest_kda", "Lowest KDA"),
    ("best_streak", "Best win streak"),
    ("most_souls", "Most souls"),
];

fn recent_controls(
    ui: &mut Ui,
    view: MatchView,
    ready: bool,
    action: &mut Option<Action>,
) -> egui::Response {
    let mut next = view;
    let compact = ui.available_width() < 680.;
    let header = record_header(ui, "Recent matches", |ui| {
        if !ready {
            ui.disable();
        }
        crate::dropdown::Dropdown::from_id_salt("recent matches sort")
            .width(130.)
            .selected_text(
                MATCH_SORTS
                    .iter()
                    .find(|(id, _)| *id == view.sort)
                    .map_or("Most recent", |(_, label)| *label),
            )
            .show_ui(ui, |ui| {
                for (id, label) in MATCH_SORTS {
                    ui.selectable_value(&mut next.sort, id, label);
                }
            });
        if compact {
            let label = MODES[1..]
                .iter()
                .find(|(id, _)| *id == view.mode)
                .map_or("All games", |(_, name)| *name);
            crate::dropdown::Dropdown::from_id_salt("recent matches mode")
                .width(108.)
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut next.mode, "all", "All games");
                    for &(id, label) in &MODES[1..] {
                        ui.selectable_value(&mut next.mode, id, label);
                    }
                });
        } else {
            for &(id, label) in MODES[1..].iter().rev() {
                ui.selectable_value(&mut next.mode, id, label);
            }
            ui.selectable_value(&mut next.mode, "all", "All games");
        }
        if !ready {
            ui.spinner();
        }
    });
    if next.mode != view.mode || next.sort != view.sort {
        *action = Some(Action::Matches(next));
    }
    header
}

fn recent_pager(ui: &mut Ui, page: usize, total: u64, ready: bool, action: &mut Option<Action>) {
    if total == 0 {
        return;
    }
    let pages = total.div_ceil(PAGE_SIZE as u64).max(1);
    let label = format!("Page {} of {}", number(page as u64 + 1), number(pages));
    let text = ui.painter().layout_no_wrap(
        label.clone(),
        egui::TextStyle::Body.resolve(ui.style()),
        crate::colors(ui).text,
    );
    let width = 64. + text.size().x + ui.spacing().item_spacing.x * 2.;
    centered(ui, width, 28., |ui| {
        ui.horizontal(|ui| {
            if crate::online_view::arrow(ui, false, ready && page > 0, "Previous page") {
                *action = Some(Action::Page(page - 1));
            }
            ui.label(label);
            if crate::online_view::arrow(ui, true, ready && (page as u64 + 1) < pages, "Next page")
            {
                *action = Some(Action::Page(page + 1));
            }
        });
    });
}

pub(super) fn profile(
    ui: &mut Ui,
    player: &Player,
    external: bool,
    hero_mode: &mut &'static str,
    hero_sort: &mut HeroSort,
    metric_views: &mut [usize; 6],
    time_mode: &mut usize,
    friends: &mut bool,
    match_view: MatchView,
    page: usize,
    ready: bool,
    avatar: Option<&egui::TextureHandle>,
    names: &mut avatar::PlayerNames,
) -> Option<Action> {
    let stats = player.stats.as_ref()?;
    let steam = STEAM_BASE + u64::from(player.account_id.unwrap_or_default());
    let name = player
        .name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("Steam player");
    let mut action = None;
    crate::scroll::show(egui::ScrollArea::vertical()
        .id_salt(("player profile", steam, external))
        .auto_shrink([false, false]), ui, |ui| {
            centered(ui, 1120., 0., |ui| {
                ui.horizontal(|ui| {
                    if let Some(texture) = avatar {
                        ui.add(egui::Image::new((texture.id(), vec2(60., 60.))).corner_radius(30.));
                    } else {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(60., 60.), egui::Sense::hover());
                        ui.painter()
                            .circle_filled(rect.center(), 30., crate::colors(ui).panel);
                        let initial = name.chars().next().unwrap_or('?');
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            initial,
                            egui::FontId::proportional(26.),
                            crate::colors(ui).muted,
                        );
                    }
                    ui.vertical(|ui| {
                        ui.label(crate::title(name, 30.));
                        ui.weak(format!("Steam ID {steam}"));
                    });
                });
                ui.add_space(8.);
                ui.horizontal_wrapped(|ui| {
                    let text_height = ui.text_style_height(&egui::TextStyle::Body);
                    ui.set_row_height((text_height + 2. * ui.spacing().button_padding.y).max(ui.spacing().interact_size.y));
                    if let Some(hours) = player.steam_hours {
                        ui.weak("Steam playtime");
                        ui.label(format!("{}h", number(hours.round() as u64)));
                        ui.separator();
                    }
                    let (mode_key, mode_name) = MODES[*time_mode];
                    let value = player.match_seconds.get(mode_key).copied().flatten()
                        .map(|s| format!("{}h", number(s / 3600)))
                        .unwrap_or_else(|| "No data".into());
                    let label = if *time_mode == 0 {
                        "In game playtime".to_owned()
                    } else {
                        format!("In game playtime ({mode_name})")
                    };
                    let mut text = egui::text::LayoutJob::default();
                    let font_id = egui::TextStyle::Body.resolve(ui.style());
                    for (part, gap, color) in [
                        (label.as_str(), 0., ui.visuals().weak_text_color()),
                        (value.as_str(), ui.spacing().item_spacing.x, ui.visuals().text_color()),
                    ] {
                        text.append(part, gap, egui::TextFormat::simple(font_id.clone(), color));
                    }
                    let response = ui.add(egui::Button::new(text).frame_when_inactive(false))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(&value);
                    if response.clicked() {
                        *time_mode = (*time_mode + 1) % MODES.len();
                    }
                });
                ui.add_space(5.);
                metrics(ui, player, stats, metric_views);
                ui.add_space(8.);
                if ui.available_width() >= 820. {
                    ui.columns(2, |cols| {
                        heroes(&mut cols[0], player, hero_mode, hero_sort, external);
                        action = partners(&mut cols[1], player, external, friends);
                    });
                } else {
                    heroes(ui, player, hero_mode, hero_sort, external);
                    action = partners(ui, player, external, friends);
                }
                ui.add_space(10.);
                let label = recent_controls(ui, match_view, ready, &mut action);
                let previous_page = ui.data_mut(|d| {
                    let id = label.id.with(("last page", steam, external));
                    let previous = d.get_temp::<usize>(id);
                    d.insert_temp(id, page);
                    previous
                });
                if previous_page.is_some_and(|previous| previous != page) {
                    label.scroll_to_me(Some(Align::Min));
                }
                ui.add_space(5.);
                if player.matches.is_empty() {
                    ui.weak("No data found");
                }
                for m in &player.matches {
                    match_card(ui, m, player, match_view.sort, names, &mut action);
                }
                ui.add_space(4.);
                recent_pager(
                    ui,
                    page,
                    player.match_total.unwrap_or(stats.games),
                    ready,
                    &mut action,
                );
            });
        });
    action
}
