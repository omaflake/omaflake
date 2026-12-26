// SPDX-License-Identifier: AGPL-3.0-or-later
//! The pages drawn from their models (api.md §10.5): the home tabs' lists (VMs, images, recipes, activity) and the
//! pages one level deeper (New VM, Build Image, Doctor, macOS base, Settings). Nothing here decides what a page
//! shows – only how.

use std::fmt;

use iced::widget::{Column, button, column, container, pick_list, progress_bar, row, space, text, text_input, toggler};
use iced::{Alignment, Color, Length};
use omaflake_client::diagnostics::CheckStatus;
use omaflake_client::models::PrerequisiteStatus;
use omaflake_client::views::activity::ActivityPage;
use omaflake_client::views::build::{BuildPage, LogRef, Outcome};
use omaflake_client::views::common::{Action, Blockers, Field, FieldKind, Filter, FilterKind, Hint, ListHead, Tone};
use omaflake_client::views::credentials::{ActionMenu, CredentialPage, CredentialRow, CredentialsPage, DetailItem};
use omaflake_client::views::diagnostics::{DiagnosisState, DiagnosticsCheck, DiagnosticsPage};
use omaflake_client::views::doctor::{DoctorItem, DoctorPage, Download, MacBasePage};
use omaflake_client::views::images::{BuildJobRow, ImageRowView, ImagesPage};
use omaflake_client::views::keymap_studio::KeymapStudioPage;
use omaflake_client::views::keys::KeysPage;
use omaflake_client::views::look_studio::LookStudioPage;
use omaflake_client::views::networks::NetworkGraph;
use omaflake_client::views::new_vm::NewVmPage;
use omaflake_client::views::recipe_studio::{RecipeStudioPage, StudioModule};
use omaflake_client::views::recipes::{OfferedRow, RecipeRowView, RecipesPage};
use omaflake_client::views::settings::{SettingsPage, SettingsSection, SourcesPage};
use omaflake_client::views::vms::{VmRowView, VmsPage};
use omaflake_client::views::{PageRef, Text};
use serde_json::{Value, json};

use crate::app::{App, Message, Model};
use crate::icons::icon;
use crate::style::{self, spacing, text_size};
use crate::text::{I18nArg, date_time, duration, s, tr, trf};
use crate::widgets::{
    self, El, action_button, action_icon, badge, caption, chip, detail_box, divider, expandable, hint, info_line, kind,
    lamp, primary_button, secondary, section_title, wrap,
};

/// While a page's model has not come yet
pub fn waiting<'a>(status: Option<&str>) -> El<'a> {
    container(
        row![
            widgets::lamp_dot(omaflake_client::views::common::LampState::Working, false),
            secondary(status.map(str::to_string).unwrap_or_else(|| tr("Loading …"))).size(text_size::CALLOUT),
        ]
        .spacing(spacing::L)
        .align_y(Alignment::Center),
    )
    .padding(spacing::CARD_PADDING)
    .width(Length::Fill)
    .style(style::card)
    .into()
}

fn error<'a>(message: &str) -> El<'a> {
    container(
        row![
            icon("warning", text_size::CALLOUT, style::WARNING),
            secondary(message.to_string()).size(text_size::CALLOUT)
        ]
        .spacing(spacing::L),
    )
    .padding(spacing::CARD_PADDING)
    .width(Length::Fill)
    .style(style::card)
    .into()
}

// MARK: Lists

/// The open tab's list
pub fn list<'a>(app: &'a App, tab: &str, m: &'a Model) -> El<'a> {
    match m {
        Model::Vms(p) => vms(app, p),
        Model::Images(p) => images(app, p),
        Model::Recipes(p) => recipes(app, tab, p),
        Model::Looks(p) => looks(app, tab, p),
        Model::Activity(p) => activity(app, p),
        // Credentials, locales, profiles: tabs of the workshop (plan B147)
        Model::Credentials(c) => credentials(app, tab, c),
        Model::Networks(n) => {
            column![network_graph(&n.graph), credentials(app, tab, &n.list)].spacing(spacing::XL).into()
        }
        Model::Studio(st) => studio(app, tab, st),
        Model::KeymapStudio(k) => keymap_studio(app, tab, k),
        Model::LookStudio(l) => look_studio(app, tab, l),
        Model::Sources(sp) => sources(app, tab, sp),
        Model::Error(e) => error(e),
        _ => error(&format!("{tab}: not a list")),
    }
}

/// Title, count ("3/6" while filtered), the filter and the list's tools, then the rows in a rounded box
/// (`ListSection`)
fn section<'a>(app: &'a App, page: &str, head: &'a ListHead, rows: Vec<El<'a>>) -> El<'a> {
    let mut top =
        row![text(s(&head.title)).size(text_size::SUBHEADLINE).font(style::semibold()).color(style::SECONDARY)]
            .spacing(spacing::M)
            .align_y(Alignment::Center);
    match head.of {
        Some(of) if of != head.count => top = top.push(caption(format!("{}/{of}", head.count)).color(style::CYAN)),
        _ if head.count > 0 => top = top.push(caption(head.count.to_string()).color(style::tertiary())),
        _ => {}
    }
    if let Some(f) = &head.filter {
        let open = app.filter_menu.as_deref() == Some(page);
        let color = if f.active || open { style::CYAN } else { style::TEXT };
        top = top.push(widgets::icon_button(
            "filter",
            tr("Filter"),
            Some(Message::FilterMenu(Some(page.to_string()))),
            color,
            false,
        ));
    }
    top = top.push(space::horizontal());
    for a in &head.actions {
        top = top.push(action_icon(a, app.pulse));
    }
    let mut c = column![container(top).height(24).align_y(Alignment::Center)].spacing(spacing::M);
    if let (Some(f), true) = (&head.filter, app.filter_menu.as_deref() == Some(page)) {
        c = c.push(filter_menu(page, f));
    }
    // A catalog tab's search and chips (plan B148)
    if let Some(b) = &head.browse {
        let mut search = row![
            icon("search", text_size::CALLOUT, style::SECONDARY),
            text_input(&s(&b.placeholder), &b.search)
                .on_input({
                    let page = page.to_string();
                    move |v| Message::SetFilter { page: page.clone(), group: "search".into(), value: json!(v) }
                })
                .size(text_size::CALLOUT),
        ]
        .spacing(spacing::M)
        .align_y(Alignment::Center);
        if let Some(r) = &b.reset {
            search = search.push(action_button(r, None, app.pulse));
        }
        c = c.push(search);
        if !b.tags.is_empty() {
            let chips: Vec<El<'a>> = b
                .tags
                .iter()
                .map(|t| {
                    let fg = if t.on { style::CYAN } else { style::SECONDARY };
                    button(
                        row![
                            text(s(&t.label)).size(text_size::CAPTION).color(fg),
                            text(t.count.to_string()).size(text_size::CAPTION).color(style::tertiary()),
                        ]
                        .spacing(spacing::XS),
                    )
                    .padding([2.0, spacing::L])
                    .style(style::tab(t.on))
                    .on_press_maybe(widgets::message_of(&t.action, None))
                    .into()
                })
                .collect();
            c = c.push(iced::widget::Row::with_children(chips).spacing(spacing::S).wrap().vertical_spacing(spacing::S));
        }
    }
    let mut body = Column::new();
    if let Some(e) = &head.empty {
        body = body.push(hint(e, app.pulse));
    }
    for r in rows {
        body = body.push(r);
    }
    if let Some(p) = head.browse.as_ref().map(|b| &b.pages).filter(|p| p.count > 1) {
        let pager = |name: &str, a: &'a Option<Action>| -> El<'a> {
            widgets::icon_button(
                name,
                a.as_ref().map(|a| s(&a.label)).unwrap_or_default(),
                a.as_ref().and_then(|a| widgets::message_of(a, None)),
                style::TEXT,
                false,
            )
        };
        body = body.push(
            container(
                row![
                    caption(s(&p.text)).color(style::SECONDARY).width(Length::Fill),
                    pager("chevron-left", &p.previous),
                    caption(format!("{} / {}", p.index + 1, p.count)),
                    pager("chevron-right", &p.next),
                ]
                .spacing(spacing::M)
                .align_y(Alignment::Center),
            )
            .padding([spacing::S, spacing::XL]),
        );
    }
    c.push(container(body.padding([spacing::XS, 0.0])).width(Length::Fill).style(style::card)).into()
}

/// The filter's choices (the macOS app's menu): one line per group, the chosen option highlighted
fn filter_menu<'a>(page: &str, f: &'a Filter) -> El<'a> {
    let mut c = column![].spacing(spacing::M);
    for g in &f.groups {
        let mut options: Vec<El<'a>> = Vec::new();
        match g.kind {
            FilterKind::Choice => {
                for o in &g.options {
                    let selected = o.value == g.value;
                    let mut label = row![].spacing(spacing::S).align_y(Alignment::Center);
                    if let Some(i) = &o.icon {
                        label = label.push(icon(i, text_size::CAPTION, style::SECONDARY));
                    }
                    label = label.push(caption(s(&o.label)));
                    options.push(
                        button(label)
                            .padding([spacing::XS, spacing::L])
                            .style(style::chip(selected))
                            .on_press(Message::SetFilter {
                                page: page.to_string(),
                                group: g.id.clone(),
                                value: o.value.clone(),
                            })
                            .into(),
                    );
                }
            }
            FilterKind::Toggle => {
                let on = g.value.as_bool().unwrap_or(false);
                options.push(
                    toggler(on)
                        .size(14)
                        .style(style::switch)
                        .on_toggle({
                            let (page, id) = (page.to_string(), g.id.clone());
                            move |v| Message::SetFilter { page: page.clone(), group: id.clone(), value: json!(v) }
                        })
                        .into(),
                );
            }
        }
        c = c.push(
            row![container(secondary(s(&g.label))).width(70), container(wrap(options)).width(Length::Fill)]
                .spacing(spacing::L)
                .align_y(Alignment::Center),
        );
    }
    if f.active {
        c = c.push(
            row![
                space::horizontal(),
                button(caption(tr("Reset Filter")))
                    .padding([spacing::XS, spacing::L])
                    .style(style::action_button(style::TEXT, false))
                    .on_press(Message::Run(
                        Box::new(omaflake_client::views::common::Action::call(
                            "resetFilter",
                            Text::new("Reset Filter"),
                            None,
                            "ui.filter",
                            json!({"page": page, "filter": null}),
                        )),
                        None
                    ))
            ]
            .align_y(Alignment::Center),
        );
    }
    container(c).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card).into()
}

/// Name and badges, then the subtitle and the tags (`TagList`) of a row
fn name_line<'a>(name: String, badges: Vec<El<'a>>, subtitle: Option<String>, tags: Vec<El<'a>>) -> El<'a> {
    let mut first =
        row![text(name).size(text_size::BODY).font(style::medium())].spacing(spacing::M).align_y(Alignment::Center);
    for b in badges {
        first = first.push(b);
    }
    let mut c = column![first.wrap().vertical_spacing(spacing::XS)].spacing(spacing::XXS);
    let mut second = row![].spacing(spacing::S).align_y(Alignment::Center);
    let mut any = false;
    if let Some(sub) = subtitle.filter(|t| !t.is_empty()) {
        second = second.push(secondary(sub));
        any = true;
    }
    any |= !tags.is_empty();
    for t in tags {
        second = second.push(t);
    }
    if any {
        // Many tags wrap instead of running under the row's buttons
        c = c.push(second.wrap().vertical_spacing(spacing::XS));
    }
    c.into()
}

/// A row's or page's primary action (api.md §10.3): what a click on a build row does, drawn prominent on a page
pub fn primary_of(actions: &[Action]) -> Option<&Action> {
    actions.iter().find(|a| a.primary)
}

fn row_actions<'a>(app: &'a App, actions: &'a [Action]) -> El<'a> {
    let mut r = row![].spacing(spacing::XXS).align_y(Alignment::Center);
    for a in actions {
        r = r.push(action_icon(a, app.pulse));
    }
    r.into()
}

fn vms<'a>(app: &'a App, p: &'a VmsPage) -> El<'a> {
    let mut rows: Vec<El<'a>> = p.rows.iter().map(|r| vm_row(app, r)).collect();
    rows.extend(p.unreadable.iter().map(|h| hint(h, app.pulse)));
    section(app, "vms", &p.head, rows)
}

/// One VM (`InstanceRow`): lamp, kind, name with its feature icons, subtitle, the row's actions; its details
pub fn vm_row<'a>(app: &'a App, r: &'a VmRowView) -> El<'a> {
    let key = format!("vm:{}", r.name);
    let header = row![
        lamp(&r.lamp, app.pulse),
        kind(&r.kind),
        container(name_line(r.name.clone(), r.badges.iter().map(badge).collect(), Some(s(&r.subtitle)), vec![]))
            .width(Length::Fill),
        row_actions(app, &r.actions),
    ]
    .spacing(spacing::XL)
    .align_y(Alignment::Center);
    expandable(key.clone(), app.expanded.contains(&key), header.into(), || {
        let d = &r.detail;
        let mut c = Column::new();
        if !d.switches.is_empty() {
            c = c.push(wrap(d.switches.iter().map(chip).collect()));
        }
        if let Some(n) = &d.switches_note {
            c = c.push(secondary(s(n)));
        }
        // Cores and memory (plan B164): stored at once (`set`)
        for f in &d.fields {
            c = c.push(field_view(app, "vms", f, true));
        }
        c = c.push(Column::with_children(d.info.iter().map(info_line)).spacing(spacing::S));
        if !d.actions.is_empty() {
            c = c.push(wrap(d.actions.iter().map(|a| action_button(a, None, app.pulse)).collect()));
        }
        detail_box(c)
    })
}

fn images<'a>(app: &'a App, p: &'a ImagesPage) -> El<'a> {
    let mut rows: Vec<El<'a>> = p.jobs.iter().map(|j| job_row(app, j)).collect();
    rows.extend(p.rows.iter().map(|r| image_row(app, r)));
    rows.extend(p.unreadable.iter().map(|h| hint(h, app.pulse)));
    // The macOS bases (on a Mac only – the Linux app shows them when its core runs there, plan B137)
    if let Some(b) = &p.bases {
        rows.push(section_title(&b.title));
        // The base being created: its progress; a click opens its page
        if let Some(j) = &b.job {
            rows.push(job_row(app, j));
        }
        rows.extend(b.rows.iter().map(|r| {
            let mut line = row![
                lamp(&r.lamp, app.pulse),
                container(name_line(
                    r.name.clone(),
                    r.badges.iter().map(badge).collect(),
                    Some(s(&r.subtitle)),
                    vec![]
                ))
                .width(Length::Fill),
            ]
            .spacing(spacing::XL)
            .align_y(Alignment::Center);
            for a in &r.actions {
                line = line.push(widgets::action_button(a, None, app.pulse));
            }
            container(line).padding([7.0, spacing::XL]).into()
        }));
        match &b.empty {
            Some(h) => rows.push(hint(h, app.pulse)),
            None => rows.push(row![space::horizontal(), button_of(&b.create, None, app.pulse)].into()),
        }
        rows.push(widgets::help_note(s(&b.footer)));
    }
    section(app, "images", &p.head, rows)
}

/// A build that waits, runs, failed or was cancelled (`BuildJobRow`); a click runs its primary action (`open`: the
/// build page)
fn job_row<'a>(app: &'a App, j: &'a BuildJobRow) -> El<'a> {
    use omaflake_client::types::JobState;
    let (state, color): (_, Color) = match j.state {
        JobState::Failed => ("failed", style::RED),
        JobState::Cancelled => ("cancelled", style::SECONDARY),
        JobState::Finished => ("finished", style::SUCCESS),
        _ => ("", style::ACCENT),
    };
    let status: El<'a> = if state.is_empty() {
        widgets::lamp_dot(omaflake_client::views::common::LampState::Working, app.pulse)
    } else {
        icon(state, text_size::CALLOUT, color).into()
    };
    let mut info = column![
        row![text(j.name.clone()).size(text_size::BODY).font(style::medium()), secondary(s(&j.title))]
            .spacing(spacing::M)
            .align_y(Alignment::Center)
    ]
    .spacing(spacing::XS);
    if let Some(f) = j.fraction {
        let mut line = row![progress_bar(0.0..=1.0, f as f32).girth(4).style(style::progress(style::ACCENT))]
            .spacing(spacing::L)
            .align_y(Alignment::Center);
        if let Some(c) = &j.count {
            line = line.push(secondary(s(c)));
        }
        info = info.push(line);
    } else if let Some(c) = &j.count {
        info = info.push(secondary(s(c)));
    }
    let open = button(
        row![
            container(status).width(16).align_x(Alignment::Center),
            kind(&j.kind),
            container(info).width(Length::Fill)
        ]
        .spacing(spacing::XL)
        .align_y(Alignment::Center),
    )
    .padding(0)
    .style(|_, _| button::Style { text_color: style::TEXT, ..Default::default() })
    .on_press_maybe(
        primary_of(std::slice::from_ref(&j.open))
            .or_else(|| primary_of(&j.actions))
            .filter(|a| a.enabled)
            .map(|a| Message::Run(Box::new(a.clone()), None)),
    );
    container(row![open, row_actions(app, &j.actions)].spacing(spacing::XL).align_y(Alignment::Center))
        .padding([7.0, spacing::XL])
        .into()
}

pub fn image_row<'a>(app: &'a App, r: &'a ImageRowView) -> El<'a> {
    let key = format!("image:{}", r.name);
    let header = row![
        lamp(&r.lamp, app.pulse),
        kind(&r.kind),
        container(name_line(r.name.clone(), r.badges.iter().map(badge).collect(), Some(s(&r.subtitle)), vec![]))
            .width(Length::Fill),
        row_actions(app, &r.actions),
    ]
    .spacing(spacing::XL)
    .align_y(Alignment::Center);
    expandable(key.clone(), app.expanded.contains(&key), header.into(), || {
        let mut c = column![Column::with_children(r.detail.info.iter().map(info_line)).spacing(spacing::S)];
        if !r.detail.actions.is_empty() {
            c = c.push(wrap(r.detail.actions.iter().map(|a| action_button(a, None, app.pulse)).collect()));
        }
        detail_box(c)
    })
}

/// A recipe's tags as filled capsules: five, then "+N" (`TagList`)
fn tags<'a>(tags: &'a [String]) -> Vec<El<'a>> {
    const SHOWN: usize = 5;
    let mut out: Vec<El<'a>> = tags
        .iter()
        .take(SHOWN)
        .map(|t| {
            container(text(t.clone()).size(text_size::CAPTION2).color(style::SECONDARY))
                .padding([1.0, spacing::M])
                .style(style::tag)
                .into()
        })
        .collect();
    if tags.len() > SHOWN {
        out.push(caption(format!("+{}", tags.len() - SHOWN)).color(style::tertiary()).into());
    }
    out
}

/// `page`: the tab it is (`recipes`, `recipeCatalog`) – its filter and search go there
fn recipes<'a>(app: &'a App, page: &str, p: &'a RecipesPage) -> El<'a> {
    let mut rows: Vec<El<'a>> = Vec::new();
    if let (true, Some(t)) = (p.loading, &p.loading_text) {
        rows.push(
            container(
                row![widgets::lamp_dot(omaflake_client::views::common::LampState::Working, app.pulse), secondary(s(t))]
                    .spacing(spacing::L)
                    .align_y(Alignment::Center),
            )
            .padding(spacing::CARD_PADDING)
            .into(),
        );
    }
    if let Some(u) = &p.updates {
        let mut title = row![
            icon("upgradable", text_size::CALLOUT, style::WARNING),
            text(s(&u.title)).size(text_size::CALLOUT).font(style::semibold()).width(Length::Fill),
        ]
        .spacing(spacing::L)
        .align_y(Alignment::Center);
        if let Some(a) = &u.all {
            title = title.push(action_button(a, None, app.pulse));
        }
        let mut c = column![title].spacing(spacing::M);
        for r in &u.rows {
            c = c.push(
                row![
                    kind(&r.kind),
                    text(r.name.clone()).size(text_size::CALLOUT).width(Length::Fill),
                    secondary(r.source.clone()),
                    action_button(&r.action, None, app.pulse),
                ]
                .spacing(spacing::L)
                .align_y(Alignment::Center),
            );
        }
        c = c.push(secondary(s(&u.note)));
        rows.push(container(c).padding(spacing::CARD_PADDING).into());
        rows.push(divider());
    }
    if let Some(h) = &p.suggestion {
        rows.push(hint(h, app.pulse));
    }
    rows.extend(p.rows.iter().map(|r| recipe_row(app, r)));
    if let (false, Some(t)) = (p.offered.is_empty(), &p.offered_title) {
        rows.push(container(section_title(t)).padding([spacing::M, spacing::XL]).into());
    }
    rows.extend(p.offered.iter().map(|r| offered_row(app, r)));
    rows.extend(p.unreadable.iter().map(|h| hint(h, app.pulse)));
    rows.extend(p.errors.iter().map(|h| hint(h, app.pulse)));
    if let (true, Some(h)) = (p.lab_hidden, &p.lab_hint) {
        rows.push(hint(h, app.pulse));
    }
    section(app, page, &p.head, rows)
}

/// The Looks tab (plan B141): the looks here with a strip of their colours, what the sources offer besides
/// `page`: the tab it is (`looks`, `modules`, `keymaps`) – its filter and search go there
fn looks<'a>(app: &'a App, page: &str, p: &'a omaflake_client::views::looks::LooksPage) -> El<'a> {
    let mut rows: Vec<El<'a>> = Vec::new();
    if let (true, Some(t)) = (p.loading, &p.loading_text) {
        rows.push(
            container(
                row![widgets::lamp_dot(omaflake_client::views::common::LampState::Working, app.pulse), secondary(s(t))]
                    .spacing(spacing::L)
                    .align_y(Alignment::Center),
            )
            .padding(spacing::CARD_PADDING)
            .into(),
        );
    }
    rows.extend(p.rows.iter().map(|r| look_row(app, r)));
    if let (false, Some(t)) = (p.offered.is_empty(), &p.offered_title) {
        rows.push(container(section_title(t)).padding([spacing::M, spacing::XL]).into());
    }
    rows.extend(p.offered.iter().map(|r| look_row(app, r)));
    rows.extend(p.unreadable.iter().map(|h| hint(h, app.pulse)));
    // The explanation above the list, in a box of its own (plan B148)
    column![widgets::help_note(s(&p.footer)), section(app, page, &p.head, rows)].spacing(spacing::XL).into()
}

/// A look's colours as a small strip; a plain look shows an empty frame
fn swatches<'a>(colors: &[String]) -> El<'a> {
    let mut strip = row![].spacing(1);
    for c in colors.iter().take(11) {
        let v = u32::from_str_radix(c.trim_start_matches('#'), 16).unwrap_or(0x808080);
        let color = Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        strip = strip.push(
            container(space::horizontal().width(4))
                .height(14)
                .style(move |_| container::Style { background: Some(color.into()), ..Default::default() }),
        );
    }
    container(strip)
        .style(|_| container::Style {
            border: iced::Border { color: style::SECONDARY, width: 0.5, radius: 3.0.into() },
            ..Default::default()
        })
        .width(Length::Fixed(if colors.is_empty() { 44.0 } else { (colors.len().min(11) * 5) as f32 }))
        .height(14)
        .into()
}

fn look_row<'a>(app: &'a App, r: &'a omaflake_client::views::looks::LookRow) -> El<'a> {
    let key = format!("look:{}", r.id);
    let mut header = row![lamp(&r.lamp, app.pulse)].spacing(spacing::XL).align_y(Alignment::Center);
    // A look's colours; a module's row has none
    if let Some(colors) = &r.swatches {
        header = header.push(swatches(colors));
    }
    let header = header
        .push(
            container(name_line(r.name.clone(), r.badges.iter().map(badge).collect(), Some(s(&r.subtitle)), vec![]))
                .width(Length::Fill),
        )
        .push(row_actions(app, &r.actions));
    expandable(key.clone(), app.expanded.contains(&key), header.into(), || {
        let mut c = column![Column::with_children(r.detail.info.iter().map(info_line)).spacing(spacing::S)];
        c = c.push(wrap(r.detail.actions.iter().map(|a| action_button(a, None, app.pulse)).collect()));
        detail_box(c)
    })
}

/// What belongs to a row, a line each – lamp, symbol, name, what is known, its actions – and below them a list to add
/// one (a network's VMs and "Add VM", plan B185; as the macOS app's `DetailItems`)
fn detail_items<'a>(app: &'a App, items: &'a [DetailItem], add: Option<&'a ActionMenu>) -> El<'a> {
    let mut c = Column::new().spacing(spacing::S);
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            c = c.push(divider());
        }
        c = c.push(
            row![
                lamp(&item.lamp, app.pulse),
                icon(&item.icon, text_size::CALLOUT, style::SECONDARY),
                container(name_line(
                    item.name.clone(),
                    item.badges.iter().map(badge).collect(),
                    Some(s(&item.subtitle)),
                    vec![]
                ))
                .width(Length::Fill),
                row_actions(app, &item.actions),
            ]
            .spacing(spacing::L)
            .align_y(Alignment::Center),
        );
    }
    if let Some(menu) = add {
        if !items.is_empty() {
            c = c.push(divider());
        }
        // A pick list that does the chosen entry's action at once
        let entries: Vec<MenuEntry> =
            menu.actions.iter().map(|a| MenuEntry { label: s(&a.label), action: a.clone() }).collect();
        let empty = entries.is_empty();
        let mut list = pick_list(entries, None::<MenuEntry>, |e: MenuEntry| Message::Run(Box::new(e.action), None))
            .placeholder(format!("+ {}", s(&menu.label)))
            .text_size(text_size::CALLOUT)
            .padding([spacing::S, spacing::L])
            .style(style::picker);
        if empty {
            list = list.placeholder(menu.empty.as_ref().map(s).unwrap_or_default());
        }
        c = c.push(list);
    }
    container(c).padding(spacing::L).width(Length::Fill).style(style::card).into()
}

/// An entry of an `ActionMenu` in a pick list: its label, and the action a choice does
#[derive(Debug, Clone)]
struct MenuEntry {
    label: String,
    action: Action,
}

impl PartialEq for MenuEntry {
    fn eq(&self, other: &Self) -> bool {
        self.action.id == other.action.id
    }
}

impl fmt::Display for MenuEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

pub fn recipe_row<'a>(app: &'a App, r: &'a RecipeRowView) -> El<'a> {
    let key = format!("recipe:{}", r.line);
    let badges: Vec<El<'a>> = r.badges.iter().map(badge).collect();
    let header = row![
        lamp(&r.lamp, app.pulse),
        kind(&r.kind),
        container(name_line(r.name.clone(), badges, Some(r.secondary.join(" · ")), tags(&r.tags))).width(Length::Fill),
        row_actions(app, &r.actions),
    ]
    .spacing(spacing::XL)
    .align_y(Alignment::Center);
    expandable(key.clone(), app.expanded.contains(&key), header.into(), || {
        let d = &r.detail;
        let mut c = Column::new();
        if let Some(desc) = &d.description {
            c = c.push(text(desc.clone()).size(text_size::CAPTION));
        }
        c = c.push(Column::with_children(d.info.iter().map(info_line)).spacing(spacing::S));
        // What is missing or wrong (plan B142); its keys are a page of their own (plan B147)
        if !d.notes.is_empty() {
            c = c.push(notes(app, &d.notes));
        }
        if !d.versions.is_empty() {
            let mut v = column![].spacing(spacing::XS);
            for ver in &d.versions {
                v = v.push(
                    row![
                        text(ver.words.clone()).size(text_size::CAPTION).font(iced::Font::MONOSPACE),
                        secondary(s(&ver.state)).width(Length::Fill),
                        row_actions(app, &ver.actions),
                    ]
                    .spacing(spacing::L)
                    .align_y(Alignment::Center),
                );
            }
            c = c.push(v);
        }
        if !d.actions.is_empty() {
            c = c.push(wrap(d.actions.iter().map(|a| action_button(a, None, app.pulse)).collect()));
        }
        detail_box(c)
    })
}

/// Hints in a column: a warning on its tone's notice, others plain
fn notes<'a>(app: &'a App, hints: &'a [Hint]) -> El<'a> {
    Column::with_children(hints.iter().map(|h| {
        let c = container(hint(h, app.pulse));
        match h.tone {
            Tone::Warning | Tone::Danger => c.style(style::notice(style::tone(h.tone))).into(),
            _ => c.into(),
        }
    }))
    .spacing(spacing::S)
    .into()
}

fn offered_row<'a>(app: &'a App, r: &'a OfferedRow) -> El<'a> {
    let key = format!("offered:{}", r.id);
    let badges: Vec<El<'a>> = r.badges.iter().map(badge).collect();
    let header = row![
        lamp(&r.lamp, app.pulse),
        kind(&r.kind),
        container(name_line(r.name.clone(), badges, Some(r.author.clone()), tags(&r.tags))).width(Length::Fill),
        row_actions(app, &r.actions),
    ]
    .spacing(spacing::XL)
    .align_y(Alignment::Center);
    expandable(key.clone(), app.expanded.contains(&key), header.into(), || {
        let d = &r.detail;
        let mut c = column![text(d.description.clone()).size(text_size::CAPTION)];
        c = c.push(Column::with_children(d.info.iter().map(info_line)).spacing(spacing::S));
        if let Some(w) = &d.warning {
            c = c.push(
                row![icon("warning", text_size::CAPTION, style::WARNING), caption(s(w)).color(style::WARNING)]
                    .spacing(spacing::M),
            );
        }
        detail_box(c)
    })
}

fn activity<'a>(app: &'a App, p: &'a ActivityPage) -> El<'a> {
    use omaflake_client::types::Level;
    let rows = p
        .entries
        .iter()
        .map(|e| {
            let color = match e.level {
                Level::Info => style::TEXT,
                Level::Warning => style::WARNING,
                Level::Error => style::RED,
            };
            container(
                row![
                    caption(crate::text::time(e.time)).font(iced::Font::MONOSPACE).color(style::tertiary()),
                    caption(s(&e.text)).color(color).width(Length::Fill),
                ]
                .spacing(spacing::L),
            )
            .padding([spacing::M, spacing::XL])
            .into()
        })
        .collect();
    section(app, "activity", &p.head, rows)
}

// MARK: Pages

/// A page one level deeper
pub fn page<'a>(app: &'a App, p: &PageRef, m: &'a Model) -> El<'a> {
    match m {
        Model::NewVm(n) => new_vm(app, &p.page, n),
        Model::Build(b) => build(app, &p.page, b),
        Model::Credentials(c) => credentials(app, &p.page, c),
        Model::Credential(c) => credential(app, &p.page, c),
        Model::Doctor(d) => doctor(app, d),
        Model::Diagnostics(d) => diagnostics(app, &p.page, d),
        Model::MacBase(m) => mac_base(app, &p.page, m),
        Model::Settings(st) => settings(app, &p.page, st),
        Model::Vm(v) => detail_page(vm_row(app, &v.row)),
        Model::Image(i) => detail_page(image_row(app, &i.row)),
        Model::Keys(k) => keys(app, k),
        Model::Studio(st) => studio(app, &p.page, st),
        Model::KeymapStudio(k) => keymap_studio(app, &p.page, k),
        Model::LookStudio(l) => look_studio(app, &p.page, l),
        Model::Error(e) => error(e),
        other => list(app, &p.page, other),
    }
}

/// A recipe's keys (plan B147): by module, by mode with the way there, where each key leads and what it does
fn keys<'a>(app: &'a App, p: &'a KeysPage) -> El<'a> {
    let mut c = column![
        text(s(&p.title)).size(text_size::HEADLINE).font(style::bold()),
        secondary(s(&p.subtitle)),
        widgets::help_note(s(&p.intro)),
    ]
    .spacing(spacing::L);
    if !p.notes.is_empty() {
        c = c.push(notes(app, &p.notes));
    }
    for m in &p.modules {
        let mut card =
            column![text(m.title.clone()).size(text_size::CALLOUT).font(style::semibold())].spacing(spacing::L);
        for g in &m.groups {
            let mut head = row![text(s(&g.title)).size(text_size::CAPTION).font(style::semibold()).color(style::CYAN)]
                .spacing(spacing::M)
                .align_y(Alignment::Center);
            if g.start {
                head = head.push(caption(tr("start")).color(style::SECONDARY));
            }
            head = head.push(space::horizontal());
            for (i, step) in g.way.iter().enumerate() {
                if i > 0 {
                    head = head.push(caption("›").color(style::tertiary()));
                }
                head = head.push(widgets::key_caps(&step.caps));
            }
            let mut rows = column![head].spacing(spacing::S);
            for r in &g.rows {
                let keys = widgets::key_alternatives(&r.caps);
                let title = text(s(&r.title)).size(text_size::CAPTION);
                let title = if r.switches { title.color(style::SECONDARY) } else { title };
                let mut line = row![container(keys).width(Length::Fixed(150.0)), title.width(Length::Fill)]
                    .spacing(spacing::L)
                    .align_y(Alignment::Center);
                if let Some(after) = &r.after {
                    let arrow = if r.back_to_start { "↩ " } else { "→ " };
                    let color = if r.back_to_start { style::SECONDARY } else { style::CYAN };
                    line = line.push(caption(format!("{arrow}{}", s(after))).color(color));
                }
                let mut entry = column![line].spacing(spacing::XXS);
                if let Some(does) = &r.does {
                    entry = entry.push(
                        container(caption(does.clone()).font(iced::Font::MONOSPACE).color(style::tertiary()))
                            .padding(iced::Padding::ZERO.left(158.0)),
                    );
                }
                rows = rows.push(entry);
            }
            card = card.push(rows);
        }
        c = c.push(container(card).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    }
    c.into()
}

/// A VM's or image's page: its row (opened with a click) in a card
fn detail_page(row: El<'_>) -> El<'_> {
    container(row).padding([spacing::XS, 0.0]).width(Length::Fill).style(style::card).into()
}

/// The Doctor's report against an action (`DoctorBanner`)
fn blockers<'a>(app: &'a App, b: &'a Blockers) -> El<'a> {
    let mut c = column![text(s(&b.title)).size(text_size::CALLOUT).font(style::semibold())].spacing(spacing::S);
    for i in &b.items {
        c = c.push(caption(format!("• {}: {}", s(&i.title), s(&i.hint))).color(style::SECONDARY));
    }
    c = c.push(action_button(&b.action, None, app.pulse));
    container(c).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::notice(style::WARNING)).into()
}

fn page_head<'a>(kind_badge: El<'a>, name: String, badges: Vec<El<'a>>, sub: Option<String>) -> El<'a> {
    let mut first = row![kind_badge, text(name).size(text_size::HEADLINE).font(style::bold())]
        .spacing(spacing::M)
        .align_y(Alignment::Center);
    for b in badges {
        first = first.push(b);
    }
    let mut c = column![first].spacing(spacing::XS);
    if let Some(sub) = sub.filter(|s| !s.is_empty()) {
        c = c.push(secondary(sub));
    }
    c.into()
}

fn new_vm<'a>(app: &'a App, page: &str, n: &'a NewVmPage) -> El<'a> {
    let mut c = column![page_head(kind(&n.kind), s(&n.subtitle), vec![], None)].spacing(spacing::XXL);
    if let Some(d) = &n.description {
        c = c.push(text(d.clone()).size(text_size::CALLOUT).color(style::SECONDARY));
    }
    if let Some(b) = &n.blockers {
        c = c.push(blockers(app, b));
    }
    for sec in &n.sections {
        let mut f = Column::new().spacing(spacing::L);
        for field in &sec.fields {
            f = f.push(field_view(app, page, field, false));
        }
        let mut block = column![].spacing(spacing::M);
        if let Some(t) = &sec.title {
            block = block.push(section_title(t));
        }
        c = c.push(block.push(container(f).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card)));
    }
    for w in &n.warnings {
        c = c.push(
            row![icon("warning", text_size::CAPTION, style::WARNING), caption(s(w)).color(style::WARNING)]
                .spacing(spacing::M),
        );
    }
    c.push(page_actions(app, page, &n.actions)).into()
}

/// A page's actions at its end: the primary one prominent
fn page_actions<'a>(app: &'a App, page: &str, actions: &'a [Action]) -> El<'a> {
    let mut r = row![space::horizontal()].spacing(spacing::L).align_y(Alignment::Center);
    for a in actions {
        r = r.push(button_of(a, Some(page), app.pulse));
    }
    r.into()
}

/// An action as a button: the primary one filled, the others framed
fn button_of<'a>(a: &Action, form: Option<&str>, pulse: bool) -> El<'a> {
    if a.primary { primary_button(a, form, pulse) } else { action_button(a, form, pulse) }
}

/// The Credentials page (plan B137): what they are, a card with one line per credential and its actions, "New
/// Credential …", where passwords are kept
fn credentials<'a>(app: &'a App, page: &str, c: &'a CredentialsPage) -> El<'a> {
    let mut rows = Column::new();
    for r in &c.rows {
        rows = rows.push(credential_row(app, r));
    }
    let add = row![space::horizontal(), button_of(&c.add, Some(page), app.pulse)];
    column![
        widgets::help_note(s(&c.intro)),
        container(column![rows, divider(), container(add).padding(spacing::CARD_PADDING)])
            .width(Length::Fill)
            .style(style::card),
        widgets::help_note(s(&c.footer)),
    ]
    .spacing(spacing::XL)
    .into()
}

/// The networks' graph (plan B170, B185): the picture with its lines to draw (graph.rs, as the macOS app's), and below
/// what went between which VMs
fn network_graph<'a>(g: &'a NetworkGraph) -> El<'a> {
    let mut c = Column::new().spacing(spacing::S);
    if !g.vms.is_empty() {
        c = c.push(
            caption(tr(if g.networks.is_empty() {
                "Create a network below, then draw a line from a VM to it."
            } else {
                "Draw a line from a VM's dot to a network to add it; × on a line takes it out."
            }))
            .color(style::SECONDARY),
        );
    }
    c = c.push(crate::graph::view(g));
    for f in &g.flows {
        c = c.push(
            caption(format!("{}: {} → {}  {}", f.network, f.from, f.to, crate::text::bytes_text(f.bytes as i64)))
                .color(style::tertiary()),
        );
    }
    container(c).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card).into()
}

/// A credential as the other lists' rows (plan B137): lamp (in use), name, badges, subtitle, the quick action (Copy
/// Password); opened, its values and the images using it with Edit, Password, Make Default, Remove
fn credential_row<'a>(app: &'a App, r: &'a CredentialRow) -> El<'a> {
    let key = format!("credential:{}", r.id);
    let header = row![
        lamp(&r.lamp, app.pulse),
        container(name_line(r.name.clone(), r.badges.iter().map(badge).collect(), Some(s(&r.subtitle)), vec![]))
            .width(Length::Fill),
        row_actions(app, &r.actions),
    ]
    .spacing(spacing::XL)
    .align_y(Alignment::Center);
    expandable(key.clone(), app.expanded.contains(&key), header.into(), || {
        let mut c = column![Column::with_children(r.detail.info.iter().map(info_line)).spacing(spacing::S)];
        if !r.detail.items.is_empty() || r.detail.add.is_some() {
            c = c.push(detail_items(app, &r.detail.items, r.detail.add.as_ref()));
        }
        c = c.push(wrap(r.detail.actions.iter().map(|a| action_button(a, None, app.pulse)).collect()));
        detail_box(c)
    })
}

/// One credential's form (plan B137): what it is for, why only the name can change, the fields, Cancel and Save
fn credential<'a>(app: &'a App, page: &str, c: &'a CredentialPage) -> El<'a> {
    let mut col = column![widgets::help_note(s(&c.intro))].spacing(spacing::XL);
    if let Some(l) = &c.locked {
        col = col.push(text(s(l)).size(text_size::CALLOUT).color(style::WARNING));
    }
    let mut f = Column::new().spacing(spacing::L);
    for field in &c.fields {
        f = f.push(field_view(app, page, field, false));
    }
    col = col.push(container(f).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    col.push(page_actions(app, page, &c.actions)).into()
}

/// The recipe studio (plan B147): name and platform, the recipe's modules with what is wrong, the catalog with its
/// search and filters, look and keys, the VM – top to bottom, like a kit
fn studio<'a>(app: &'a App, page: &str, st: &'a RecipeStudioPage) -> El<'a> {
    let fields = |list: &'a [Field]| {
        let mut f = Column::new().spacing(spacing::L);
        for field in list {
            f = f.push(field_view(app, page, field, false));
        }
        container(f).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card)
    };
    let title_of = |m: &'a StudioModule| {
        let mut head = row![text(m.title.clone()).size(text_size::CALLOUT).font(style::semibold())]
            .spacing(spacing::M)
            .align_y(Alignment::Center);
        for b in &m.badges {
            head = head.push(badge(b));
        }
        head
    };
    let mut c = column![widgets::help_note(s(&st.intro)), section_title(&st.titles.about), fields(&st.about)]
        .spacing(spacing::L);
    // The recipe: its modules, each with a button to take it out; what is missing or does not fit
    let mut head = row![text(s(&st.recipe.title)).size(text_size::CALLOUT).font(style::semibold()).width(Length::Fill)]
        .align_y(Alignment::Center);
    if let Some(k) = &st.recipe.keys {
        head = head.push(action_button(k, None, app.pulse));
    }
    let mut recipe = column![head].spacing(spacing::L);
    if let Some(e) = &st.recipe.empty {
        recipe = recipe.push(secondary(s(e)));
    }
    for m in &st.recipe.rows {
        recipe = recipe.push(
            row![
                column![title_of(m), caption(s(&m.subtitle)).color(style::SECONDARY)]
                    .spacing(spacing::XXS)
                    .width(Length::Fill),
                widgets::icon_button(
                    "minus",
                    s(&m.action.label),
                    widgets::message_of(&m.action, None),
                    style::SECONDARY,
                    false
                ),
            ]
            .spacing(spacing::L)
            .align_y(Alignment::Center),
        );
    }
    if !st.recipe.hints.is_empty() {
        recipe = recipe.push(notes(app, &st.recipe.hints));
    }
    c = c.push(container(recipe).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    // Finding modules (plan B148): the search with its suggestions, the chips, a page of five, each opening its details
    let cat = &st.catalog;
    let mut top = row![text(s(&cat.title)).size(text_size::CALLOUT).font(style::semibold()).width(Length::Fill)]
        .spacing(spacing::L)
        .align_y(Alignment::Center);
    if let Some(r) = &cat.reset {
        top = top.push(action_button(r, None, app.pulse));
    }
    let mut catalog =
        column![top.push(caption(s(&cat.count)).color(style::SECONDARY)), field_view(app, page, &cat.search, false)]
            .spacing(spacing::L);
    if !cat.suggest.is_empty() {
        let mut list = Column::new().spacing(spacing::XXS);
        for sug in &cat.suggest {
            let label = row![
                text(sug.title.clone()).size(text_size::CALLOUT).font(style::semibold()),
                caption(s(&sug.subtitle)).color(style::SECONDARY).width(Length::Fill),
                icon(if sug.inside { "check" } else { "add" }, text_size::CALLOUT, style::CYAN),
            ]
            .spacing(spacing::M)
            .align_y(Alignment::Center);
            let mut b = button(label).width(Length::Fill).padding([spacing::XS, spacing::L]).style(style::row_button);
            if let Some(a) = &sug.action {
                b = b.on_press_maybe(widgets::message_of(a, None));
            }
            list = list.push(b);
        }
        catalog = catalog.push(container(list).padding(spacing::XS).width(Length::Fill).style(style::detail_box));
    }
    if !cat.tags.is_empty() {
        let chips: Vec<El<'a>> = cat
            .tags
            .iter()
            .map(|t| {
                let fg = if t.on { style::CYAN } else { style::SECONDARY };
                button(
                    row![
                        text(s(&t.label)).size(text_size::CAPTION).color(fg),
                        text(t.count.to_string()).size(text_size::CAPTION).color(style::tertiary()),
                    ]
                    .spacing(spacing::XS),
                )
                .padding([2.0, spacing::L])
                .style(style::tab(t.on))
                .on_press_maybe(widgets::message_of(&t.action, None))
                .into()
            })
            .collect();
        catalog = catalog
            .push(iced::widget::Row::with_children(chips).spacing(spacing::S).wrap().vertical_spacing(spacing::S));
    }
    if let Some(e) = &cat.empty {
        catalog = catalog.push(secondary(s(e)));
    }
    for m in &cat.rows {
        let key = format!("studio:{}", m.reference);
        let mark: El<'a> = if m.inside {
            widgets::icon_button(
                "check",
                s(&m.action.label),
                widgets::message_of(&m.action, None),
                style::SUCCESS,
                false,
            )
        } else {
            action_button(&m.action, None, app.pulse)
        };
        let header = row![
            column![title_of(m), caption(m.description.clone()).color(style::SECONDARY)]
                .spacing(spacing::XXS)
                .width(Length::Fill),
            mark,
        ]
        .spacing(spacing::L)
        .align_y(Alignment::Center);
        catalog = catalog.push(expandable(key.clone(), app.expanded.contains(&key), header.into(), || {
            let mut d = Column::new().spacing(spacing::S);
            for l in &m.details {
                d = d.push(widgets::info_line(l));
            }
            let mut acts = row![].spacing(spacing::L);
            for a in &m.detail_actions {
                acts = acts.push(action_button(a, None, app.pulse));
            }
            d.push(acts).into()
        }));
    }
    if cat.pages.count > 1 {
        let pager = |name: &str, a: &'a Option<omaflake_client::views::common::Action>| -> El<'a> {
            widgets::icon_button(
                name,
                a.as_ref().map(|a| s(&a.label)).unwrap_or_default(),
                a.as_ref().and_then(|a| widgets::message_of(a, None)),
                style::TEXT,
                false,
            )
        };
        catalog = catalog.push(
            row![
                caption(s(&cat.pages.text)).color(style::SECONDARY).width(Length::Fill),
                pager("chevron-left", &cat.pages.previous),
                caption(format!("{} / {}", cat.pages.index + 1, cat.pages.count)),
                pager("chevron-right", &cat.pages.next),
            ]
            .spacing(spacing::M)
            .align_y(Alignment::Center),
        );
    }
    c = c.push(container(catalog).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    c = c.push(section_title(&st.titles.dress)).push(fields(&st.dress));
    // The key binding sets, as many as wanted, in order (plan B153)
    let km = &st.keymaps;
    let mut keymaps =
        column![text(s(&km.title)).size(text_size::CALLOUT).font(style::semibold()), widgets::help_note(s(&km.help))]
            .spacing(spacing::L);
    if let Some(e) = &km.empty {
        keymaps = keymaps.push(secondary(s(e)));
    }
    for r in &km.rows {
        let mut line = row![
            column![
                text(r.title.clone()).size(text_size::CALLOUT).font(style::semibold()),
                caption(s(&r.subtitle)).color(style::SECONDARY)
            ]
            .spacing(spacing::XXS)
            .width(Length::Fill),
        ]
        .spacing(spacing::S)
        .align_y(Alignment::Center);
        for (icon_name, a) in [("up", &r.up), ("chevron-down", &r.down)] {
            line = line.push(widgets::icon_button(
                icon_name,
                a.as_ref().map(|a| s(&a.label)).unwrap_or_default(),
                a.as_ref().and_then(|a| widgets::message_of(a, None)),
                style::TEXT,
                false,
            ));
        }
        line = line.push(widgets::icon_button(
            "minus",
            s(&r.remove.label),
            widgets::message_of(&r.remove, None),
            style::SECONDARY,
            false,
        ));
        keymaps = keymaps.push(line);
    }
    if !km.add.is_empty() {
        let adds: Vec<El<'a>> = km.add.iter().map(|a| action_button(a, None, app.pulse)).collect();
        keymaps = keymaps
            .push(iced::widget::Row::with_children(adds).spacing(spacing::S).wrap().vertical_spacing(spacing::S));
    }
    c = c.push(container(keymaps).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    c = c.push(section_title(&st.titles.vm)).push(fields(&st.vm));
    c.push(page_actions(app, page, &st.actions)).into()
}

/// The key binding studio (plan B147): name and the set it starts from, the module and search, what overlaps, then the
/// module's keys by mode – each with its keys and the mode afterwards
/// "#rrggbb" → a colour (grey for anything else)
fn hex_color(hex: &str) -> Color {
    let v = hex
        .strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or(0x808080);
    Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// The look studio (plan B150): its fields, a preview of its colours, what is hard to read, a section each
fn look_studio<'a>(app: &'a App, page: &str, l: &'a LookStudioPage) -> El<'a> {
    let card =
        |c: Column<'a, Message>| container(c).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card);
    let mut about = Column::new().spacing(spacing::L);
    for f in &l.about {
        about = about.push(field_view(app, page, f, false));
    }
    let mut c = column![widgets::help_note(s(&l.intro)), card(about)].spacing(spacing::L);
    if let Some(p) = &l.preview {
        let fill = |hex: &str| {
            let color = hex_color(hex);
            move |_: &iced::Theme| container::Style { background: Some(color.into()), ..Default::default() }
        };
        let line =
            |t: &'a str, hex: &str| text(t).size(text_size::CAPTION).font(iced::Font::MONOSPACE).color(hex_color(hex));
        let mut swatches = Column::new().spacing(2);
        for row_colors in [&p.normal, &p.bright] {
            let mut r = row![].spacing(2);
            for hex in row_colors.iter() {
                r = r.push(container(space()).width(14).height(14).style(fill(hex)));
            }
            swatches = swatches.push(r);
        }
        let window = container(
            column![
                line("notes.md", &p.text),
                line("# A look of my own", &p.accent),
                container(line("Selected text", &p.text)).style(fill(&p.selection)),
                line("Secondary text", &p.subtext),
                line("-- a comment", &p.muted),
                line("error: it failed", &p.urgent),
            ]
            .spacing(2),
        )
        .padding(spacing::M)
        .width(Length::Fill)
        .style({
            let (bg, border) = (hex_color(&p.background), hex_color(&p.border[0]));
            move |_| container::Style {
                background: Some(bg.into()),
                border: iced::border::rounded(6).color(border).width(2),
                ..Default::default()
            }
        });
        let terminal = container(column![line("~/work ❯ ls", &p.normal[4]), swatches].spacing(spacing::S))
            .padding(spacing::M)
            .style({
                let (bg, border) = (hex_color(&p.background), hex_color(&p.inactive_border));
                move |_| container::Style {
                    background: Some(bg.into()),
                    border: iced::border::rounded(6).color(border).width(2),
                    ..Default::default()
                }
            });
        let bar = container(row![line("1 2 3 4", &p.muted), space::horizontal(), line("12:34", &p.clock)])
            .padding([2.0, spacing::M])
            .width(Length::Fill)
            .style(fill(&p.surface));
        let mut preview =
            column![section_title(&Text::new("Preview")), bar, row![window, terminal].spacing(spacing::M)]
                .spacing(spacing::M);
        if !l.hints.is_empty() {
            preview = preview.push(notes(app, &l.hints));
        }
        c = c.push(card(preview));
    }
    for sec in &l.sections {
        let mut f = column![
            text(s(&sec.title)).size(text_size::CALLOUT).font(style::semibold()),
            widgets::help_note(s(&sec.help))
        ]
        .spacing(spacing::L);
        for field in &sec.fields {
            f = f.push(field_view(app, page, field, false));
        }
        c = c.push(card(f));
    }
    c.push(page_actions(app, page, &l.actions)).into()
}

fn keymap_studio<'a>(app: &'a App, page: &str, k: &'a KeymapStudioPage) -> El<'a> {
    let card =
        |c: Column<'a, Message>| container(c).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card);
    // The key editor (plan B148) takes the page while it is open
    if let Some(e) = &k.editor {
        return key_editor(app, page, e);
    }
    let mut about = Column::new().spacing(spacing::L);
    for f in &k.about {
        about = about.push(field_view(app, page, f, false));
    }
    let mut c = column![widgets::help_note(s(&k.intro)), card(about)].spacing(spacing::L);
    // The modules the set covers as chips (a click takes one out), then those to add
    let chips: Vec<El<'a>> = k
        .modules
        .iter()
        .map(|m| {
            let label = if m.on { format!("{} ✕", m.title) } else { format!("+ {}", m.title) };
            button(text(label).size(text_size::CAPTION).color(if m.on { style::CYAN } else { style::SECONDARY }))
                .padding([2.0, spacing::L])
                .style(style::tab(m.on))
                .on_press_maybe(widgets::message_of(&m.action, None))
                .into()
        })
        .collect();
    let mut pick = column![
        row![
            text(tr("Modules")).size(text_size::CALLOUT).font(style::semibold()).width(Length::Fill),
            caption(s(&k.changed)).color(style::SECONDARY)
        ],
        iced::widget::Row::with_children(chips).spacing(spacing::S).wrap().vertical_spacing(spacing::S),
        field_view(app, page, &k.search, false),
    ]
    .spacing(spacing::L);
    if !k.hints.is_empty() {
        pick = pick.push(notes(app, &k.hints));
    }
    c = c.push(card(pick));
    // A card per module: it opens to its modes, each opening to its keys – read only, Change … at each
    for m in &k.cards {
        let key = format!("kcard:{}", m.reference);
        let open = m.open != app.expanded.contains(&key);
        let mut head = row![
            text(m.title.clone()).size(text_size::HEADLINE).font(style::semibold()),
            caption(s(&m.count)).color(style::SECONDARY)
        ]
        .spacing(spacing::L)
        .align_y(Alignment::Center)
        .push(space::horizontal());
        if m.changed > 0 {
            head = head.push(caption(trf("%lld changed", &[I18nArg::Int(m.changed.to_string())])).color(style::CYAN));
        }
        if m.conflicts > 0 {
            head =
                head.push(caption(trf("%lld overlap", &[I18nArg::Int(m.conflicts.to_string())])).color(style::WARNING));
        }
        let mut body = column![expandable(key.clone(), open, head.into(), || column![].into())].spacing(spacing::S);
        if open {
            for (gi, g) in m.groups.iter().enumerate() {
                let gkey = format!("kgroup:{}:{gi}", m.reference);
                let gopen = g.open != app.expanded.contains(&gkey);
                let mut ghead =
                    row![text(s(&g.title)).size(text_size::CALLOUT).font(style::semibold()).color(style::CYAN)]
                        .spacing(spacing::M)
                        .align_y(Alignment::Center);
                if g.start {
                    ghead = ghead.push(caption(tr("start")).color(style::SECONDARY));
                }
                ghead =
                    ghead.push(caption(g.rows.len().to_string()).color(style::tertiary())).push(space::horizontal());
                for (i, step) in g.way.iter().enumerate() {
                    if i > 0 {
                        ghead = ghead.push(caption("›").color(style::tertiary()));
                    }
                    ghead = ghead.push(widgets::key_caps(step));
                }
                body = body.push(expandable(gkey, gopen, ghead.into(), || {
                    let mut rows = Column::new().spacing(spacing::M);
                    for r in &g.rows {
                        let mut line = row![
                            container(widgets::key_alternatives(&r.caps)).width(150),
                            text(s(&r.title)).size(text_size::CALLOUT).color(if r.own {
                                style::SECONDARY
                            } else {
                                style::TEXT
                            }),
                        ]
                        .spacing(spacing::L)
                        .align_y(Alignment::Center);
                        if r.changed {
                            line = line.push(caption("●").color(style::CYAN));
                        }
                        line = line.push(space::horizontal());
                        if let Some(a) = &r.after {
                            line = line.push(
                                caption(format!("{} {}", if r.back_to_start { "↩" } else { "→" }, s(a)))
                                    .color(style::CYAN),
                            );
                        }
                        if let Some(reset) = &r.reset {
                            line = line.push(action_button(reset, None, app.pulse));
                        }
                        if let Some(edit) = &r.edit {
                            line = line.push(action_button(edit, None, app.pulse));
                        }
                        let mut entry = column![line].spacing(spacing::XS);
                        if let Some(conflict) = &r.conflict {
                            entry = entry.push(caption(s(conflict)).color(style::WARNING));
                        }
                        rows = rows.push(entry);
                    }
                    rows.into()
                }));
            }
        }
        c = c.push(card(body));
    }
    c.push(page_actions(app, page, &k.actions)).into()
}

/// The key editor (plan B148): the keys now (each to take out), a key put together from modifiers and a key – never
/// typed as "Ctrl" – or typed, the mode afterwards, what it overlaps, the module's own, Cancel and Apply
fn key_editor<'a>(app: &'a App, page: &str, e: &'a omaflake_client::views::keymap_studio::KeyEditor) -> El<'a> {
    let card =
        |c: Column<'a, Message>| container(c).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card);
    let mut head = row![caption(s(&e.context)).color(style::SECONDARY)].spacing(spacing::M).align_y(Alignment::Center);
    for step in &e.way {
        head = head.push(caption("›").color(style::tertiary())).push(widgets::key_caps(step));
    }
    let mut c = column![text(s(&e.title)).size(text_size::HEADLINE).font(style::bold()), head].spacing(spacing::L);
    // The keys now
    let mut now = row![].spacing(spacing::L).align_y(Alignment::Center);
    for (i, k) in e.caps.iter().enumerate() {
        if i > 0 {
            now = now.push(caption(tr("or")).color(style::tertiary()));
        }
        now = now.push(widgets::key_caps(k));
        if e.caps.len() > 1
            && let Some(r) = e.remove.get(i)
        {
            now = now.push(widgets::icon_button(
                "minus",
                s(&r.label),
                widgets::message_of(r, None),
                style::SECONDARY,
                false,
            ));
        }
    }
    let own = row![caption(tr("The module's own:")).color(style::SECONDARY), widgets::key_alternatives(&e.own_caps)]
        .spacing(spacing::M)
        .align_y(Alignment::Center);
    c = c.push(card(column![now, own].spacing(spacing::L)));
    // Put together: the modifiers switch (kept as the page's `draftMods`), a key click makes the key
    let mods: Vec<String> = app
        .forms
        .get(page)
        .and_then(|f| f.get("draftMods"))
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let mut mod_row = row![].spacing(spacing::S);
    for m in &e.modifiers {
        let on = mods.contains(&m.value);
        let next: Vec<String> = if on {
            mods.iter().filter(|x| **x != m.value).cloned().collect()
        } else {
            [mods.clone(), vec![m.value.clone()]].concat()
        };
        mod_row = mod_row.push(
            button(text(m.label.clone()).size(text_size::CALLOUT))
                .padding([2.0, spacing::L])
                .style(style::tab(on))
                .on_press(Message::FormSet { page: page.to_string(), key: "draftMods".into(), value: json!(next) }),
        );
    }
    let order = ["Super", "Ctrl", "Alt", "Shift"];
    let mut compose = column![caption(tr("Put Together")).color(style::SECONDARY), mod_row].spacing(spacing::M);
    for g in &e.key_groups {
        let keys: Vec<El<'a>> = g
            .keys
            .iter()
            .map(|k| {
                let combo: Vec<String> = order
                    .iter()
                    .filter(|o| mods.iter().any(|m| m == *o))
                    .map(|o| o.to_string())
                    .chain([k.value.clone()])
                    .collect();
                button(text(k.label.clone()).size(text_size::CAPTION).font(style::semibold()))
                    .padding([1.0, spacing::S])
                    .style(style::tab(false))
                    // Put together – used as the key or added as another below (the app's own value)
                    .on_press(Message::FormSet {
                        page: page.to_string(),
                        key: "draftPending".into(),
                        value: json!(combo.join("+")),
                    })
                    .into()
            })
            .collect();
        compose = compose
            .push(caption(s(&g.title)).color(style::tertiary()))
            .push(iced::widget::Row::with_children(keys).spacing(spacing::XS).wrap().vertical_spacing(spacing::XS));
    }
    // The key put together: as the key, or as one more (plan B148)
    let pending = app.forms.get(page).and_then(|f| f.get("draftPending")).and_then(Value::as_str).map(str::to_string);
    if let Some(p) = pending {
        let label = |v: &str| {
            e.modifiers
                .iter()
                .chain(e.key_groups.iter().flat_map(|g| g.keys.iter()))
                .find(|k| k.value == v)
                .map(|k| k.label.clone())
                .unwrap_or_else(|| v.to_string())
        };
        let caps: Vec<Vec<String>> = p.split(' ').map(|chord| chord.split('+').map(label).collect()).collect();
        let set = |keys: Vec<String>| Message::FormSetMany {
            page: page.to_string(),
            values: vec![
                ("draft".into(), json!(keys)),
                ("draftText".into(), Value::Null),
                ("draftPending".into(), Value::Null),
            ],
        };
        let mut more = e.keys.clone();
        more.push(p.clone());
        compose = compose.push(
            row![
                caption(tr("New:")).color(style::SECONDARY),
                widgets::key_caps(&caps),
                space::horizontal(),
                button(text(tr("Use as the Key")).size(text_size::CALLOUT))
                    .style(style::tab(true))
                    .on_press(set(vec![p.clone()])),
                button(text(tr("Add as Another")).size(text_size::CALLOUT))
                    .style(style::tab(false))
                    .on_press(set(more)),
            ]
            .spacing(spacing::M)
            .align_y(Alignment::Center),
        );
    }
    c = c.push(card(compose));
    // Typed, for several keys at once ("h / Left")
    let mut more = column![field_view(app, page, &e.text, false)].spacing(spacing::L);
    if let Some(after) = &e.after {
        more = more.push(field_view(app, page, after, false));
    }
    c = c.push(card(more));
    if !e.conflicts.is_empty() {
        c = c.push(notes(app, &e.conflicts));
    }
    if let Some(does) = &e.does {
        c = c.push(widgets::help_note(trf("What it does: %@", &[I18nArg::Text(does.clone())])));
    }
    c.push(
        row![
            action_button(&e.default, None, app.pulse),
            space::horizontal(),
            action_button(&e.cancel, None, app.pulse),
            widgets::primary_button(&e.apply, None, app.pulse),
        ]
        .spacing(spacing::L)
        .align_y(Alignment::Center),
    )
    .into()
}

fn build<'a>(app: &'a App, page: &str, b: &'a BuildPage) -> El<'a> {
    let mut c = column![page_head(kind(&b.kind), b.name.clone(), b.badges.iter().map(badge).collect(), None)]
        .spacing(spacing::XXL);
    if let Some(d) = &b.description {
        c = c.push(text(d.clone()).size(text_size::CALLOUT).color(style::SECONDARY));
    }
    if let Some(bl) = &b.blockers {
        c = c.push(blockers(app, bl));
    }
    if let Some(h) = &b.mac_base {
        c = c.push(container(hint(h, app.pulse)).style(style::notice(style::WARNING)));
    }
    // What the recipe is made of and what is wrong (plan B142)
    if !b.notes.is_empty() {
        c = c.push(notes(app, &b.notes));
    }
    // The credential and look of the image (plan B137): their values go into the build action
    if !b.fields.is_empty() {
        let mut f = Column::new().spacing(spacing::L);
        for field in &b.fields {
            f = f.push(field_view(app, page, field, false));
        }
        c = c.push(container(f).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    }
    let mut status = row![].spacing(spacing::L).align_y(Alignment::Center);
    if let Some(st) = &b.status {
        status = status.push(text(s(st)).size(text_size::CALLOUT).color(style::SECONDARY).width(Length::Fill));
    } else {
        status = status.push(space::horizontal());
    }
    for a in &b.actions {
        status = status.push(button_of(a, None, app.pulse));
    }
    c = c.push(status);
    if let Some(p) = &b.progress {
        let now = omaflake_client::time::Date::now();
        let running = p.started.map(|t| omaflake_client::time::seconds_between(now, t)).unwrap_or(0);
        let quiet = p.last_output.map(|t| omaflake_client::time::seconds_between(now, t)).unwrap_or(0);
        let mut times =
            row![secondary(format!("{} · {}", s(&p.step), s(&p.title))).width(Length::Fill)].spacing(spacing::L);
        if let Some(count) = &p.count {
            times = times.push(secondary(s(count)));
        }
        times = times.push(secondary(duration(running)));
        let mut pc =
            column![times, progress_bar(0.0..=1.0, p.fraction as f32).girth(6).style(style::progress(style::ACCENT))]
                .spacing(spacing::M);
        if quiet >= p.quiet_warning as i64 {
            pc = pc.push(widgets::tip(
                caption(trf("No output for %@", &[duration(quiet).into()])).color(style::WARNING),
                s(&p.quiet_help),
            ));
        }
        c = c.push(container(pc).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    }
    if let Some(o) = &b.outcome {
        c = c.push(outcome(app, o));
    }
    if let Some(n) = &b.newest {
        c = c.push(secondary(s(n)));
    }
    if let Some(l) = &b.log {
        c = c.push(log_section(app, l));
    }
    c.into()
}

/// A job's log (build, macOS base): its note, the whole file, the newest lines
fn log_section<'a>(app: &'a App, l: &'a LogRef) -> El<'a> {
    let mut head = row![section_title(&Text::new("Log")), space::horizontal()].align_y(Alignment::Center);
    if let Some(full) = &l.full {
        head = head.push(action_button(full, None, app.pulse));
    }
    let mut lc = column![head].spacing(spacing::M);
    if let Some(n) = &l.note {
        lc = lc.push(secondary(s(n)));
    }
    lc.push(log_console(app, &l.job)).into()
}

fn outcome<'a>(app: &'a App, o: &'a Outcome) -> El<'a> {
    let color = style::tone(o.tone);
    let mut c = column![
        row![
            icon(&o.icon, text_size::HEADLINE, color),
            text(s(&o.title)).size(text_size::HEADLINE).font(style::bold())
        ]
        .spacing(spacing::L)
        .align_y(Alignment::Center)
    ]
    .spacing(spacing::M);
    if let Some(d) = &o.detail {
        c = c.push(caption(s(d)).color(style::SECONDARY));
    }
    if let Some(a) = &o.action {
        c = c.push(button_of(a, None, app.pulse));
    }
    container(c).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::notice(color)).into()
}

/// The newest lines of a job's log in the console
fn log_console<'a>(app: &'a App, job: &str) -> El<'a> {
    let lines = app.log(job);
    let shown = &lines[lines.len().saturating_sub(400)..];
    let body = if shown.is_empty() { "…".to_string() } else { shown.join("\n") };
    container(
        iced::widget::scrollable(
            container(
                text(body).size(text_size::CAPTION).font(iced::Font::MONOSPACE).wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding(spacing::L)
            .width(Length::Fill),
        )
        .anchor_bottom()
        .height(260)
        .style(style::scroller),
    )
    .width(Length::Fill)
    .style(style::console)
    .into()
}

fn doctor<'a>(app: &'a App, d: &'a DoctorPage) -> El<'a> {
    // One block: "omaflake" with the app's and the core's version (the core says both), then the update
    let mut versions = column![].spacing(spacing::S);
    for v in &d.versions {
        versions = versions.push(info_line(v));
    }
    let u = &d.update;
    let mut update = row![
        container(secondary(s(&u.label)).align_x(Alignment::End)).width(80).align_x(Alignment::End),
        caption(s(&u.text))
            .color(if u.tone == Tone::Normal { style::TEXT } else { style::tone(u.tone) })
            .width(Length::Fill),
    ]
    .spacing(spacing::XL)
    .align_y(Alignment::Center);
    if u.busy {
        update = update.push(widgets::working(app.pulse));
    }
    for a in &u.actions {
        update = update.push(action_button(a, None, app.pulse));
    }
    let mut head = row![container(widgets::help_note(s(&d.intro))).width(Length::Fill)]
        .spacing(spacing::L)
        .align_y(Alignment::Center);
    if d.checking {
        head = head.push(widgets::working(app.pulse));
    }
    for a in &d.actions {
        head = head.push(action_button(a, None, app.pulse));
    }
    let mut c = column![
        container(column![versions, update].spacing(spacing::S))
            .padding(spacing::CARD_PADDING)
            .width(Length::Fill)
            .style(style::card),
        head,
    ]
    .spacing(spacing::XXL);
    if let Some(t) = d.checked {
        c = c.push(secondary(trf("Checked %@", &[date_time(t).into()])));
    }
    for sec in &d.sections {
        let items = Column::with_children(sec.items.iter().map(|i| doctor_item(app, &sec.id, i)));
        c = c.push(
            column![
                section_title(&sec.title),
                container(items.padding([spacing::XS, 0.0])).width(Length::Fill).style(style::card)
            ]
            .spacing(spacing::M),
        );
    }
    c.into()
}

/// A check (`RequirementRow`): its status, title, and when opened what was found, the hint and the actions
fn doctor_item<'a>(app: &'a App, section: &str, i: &'a DoctorItem) -> El<'a> {
    let (glyph, color) = match i.status {
        PrerequisiteStatus::Ok => ("ok", style::SUCCESS),
        PrerequisiteStatus::Limited => ("warning", style::WARNING),
        PrerequisiteStatus::Missing => ("failed", style::RED),
    };
    let item_id = serde_json::to_value(i.item).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let key = format!("doctor:{section}:{item_id}");
    // The model gives the first state; a click turns it over
    let open = i.expanded != app.toggled.contains(&key);
    let mut head =
        row![icon(glyph, text_size::BODY, color), text(s(&i.title)).size(text_size::BODY).width(Length::Fill),]
            .spacing(spacing::L)
            .align_y(Alignment::Center);
    if i.busy {
        head = head.push(widgets::working(app.pulse));
    }
    let detail = || {
        let mut c = Column::new();
        if let Some(d) = &i.detail {
            c = c.push(caption(s(d)).color(style::SECONDARY).wrapping(text::Wrapping::WordOrGlyph));
        }
        if let Some(h) = &i.hint {
            c = c.push(caption(s(h)).color(color));
        }
        if let Some(t) = &i.task {
            c = c.push(caption(s(t)).color(style::ACCENT));
        }
        if let Some(dl) = &i.download {
            c = c.push(download(dl));
        }
        if !i.actions.is_empty() {
            c = c.push(wrap(i.actions.iter().map(|a| action_button(a, None, app.pulse)).collect()));
        }
        detail_box(c)
    };
    if !i.expandable {
        return container(head).padding([7.0, spacing::XL]).into();
    }
    expandable(key, open, head.into(), detail)
}

/// A VM's diagnosis (plan B162): the Doctor's style – one row per check with its mark, what was found, the hint and the
/// actions while it failed or waits for the user; the run's log below
fn diagnostics<'a>(app: &'a App, page: &str, d: &'a DiagnosticsPage) -> El<'a> {
    let mut head = row![
        column![secondary(s(&d.subtitle)), widgets::help_note(s(&d.intro))].spacing(spacing::S).width(Length::Fill)
    ]
    .spacing(spacing::L)
    .align_y(Alignment::Center);
    if d.state == DiagnosisState::Running {
        head = head.push(widgets::working(app.pulse));
    }
    for a in &d.actions {
        head = head.push(action_button(a, Some(page), app.pulse));
    }
    let mut c = column![head].spacing(spacing::XXL);
    if let Some(t) = d.checked {
        c = c.push(secondary(trf("Checked %@", &[date_time(t).into()])));
    }
    let rows = Column::with_children(d.checks.iter().map(|x| diagnostics_check(app, page, x)));
    c = c.push(container(rows.padding([spacing::XS, 0.0])).width(Length::Fill).style(style::card));
    if let Some(l) = &d.log {
        c = c.push(log_section(app, l));
    }
    c.into()
}

fn diagnostics_check<'a>(app: &'a App, page: &str, x: &'a DiagnosticsCheck) -> El<'a> {
    let (glyph, color) = match x.status {
        CheckStatus::Pass => ("ok", style::SUCCESS),
        CheckStatus::Fail => ("failed", style::RED),
        CheckStatus::Confirm => ("help", style::WARNING),
        CheckStatus::Skipped => ("minus", style::SECONDARY),
        CheckStatus::Pending | CheckStatus::Running => (x.icon.as_str(), style::SECONDARY),
    };
    let mut head =
        row![icon(glyph, text_size::BODY, color), text(s(&x.title)).size(text_size::BODY).width(Length::Fill)]
            .spacing(spacing::L)
            .align_y(Alignment::Center);
    if x.status == CheckStatus::Running {
        head = head.push(widgets::working(app.pulse));
    }
    let mut c = column![head].spacing(spacing::XS);
    if let Some(d) = &x.detail {
        c = c.push(caption(s(d)).color(style::SECONDARY).wrapping(text::Wrapping::WordOrGlyph));
    }
    if let Some(h) = &x.hint {
        c = c.push(caption(s(h)).color(color));
    }
    if !x.actions.is_empty() {
        c = c.push(wrap(x.actions.iter().map(|a| action_button(a, Some(page), app.pulse)).collect()));
    }
    container(c).padding([7.0, spacing::XL]).into()
}

fn download<'a>(d: &'a Download) -> El<'a> {
    let f = if d.of > 0 { d.done as f32 / d.of as f32 } else { 0.0 };
    column![progress_bar(0.0..=1.0, f).girth(4).style(style::progress(style::ACCENT)), secondary(s(&d.text))]
        .spacing(spacing::XS)
        .into()
}

fn mac_base<'a>(app: &'a App, page: &str, m: &'a MacBasePage) -> El<'a> {
    let mut c = column![widgets::help_note(s(&m.intro))].spacing(spacing::XXL);
    if let Some(h) = &m.base {
        c = c.push(container(hint(h, app.pulse)).width(Length::Fill).style(style::card));
    }
    let mut ipsw = column![
        row![container(secondary(s(&m.ipsw.label))).width(Length::Fill), caption(s(&m.ipsw.text)),].spacing(spacing::L)
    ]
    .spacing(spacing::M);
    if let Some(d) = &m.ipsw.download {
        ipsw = ipsw.push(download(d));
    }
    if !m.ipsw.actions.is_empty() {
        ipsw = ipsw.push(wrap(m.ipsw.actions.iter().map(|a| action_button(a, Some(page), app.pulse)).collect()));
    }
    c = c.push(container(ipsw).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    let mut f = Column::new().spacing(spacing::L);
    for field in &m.fields {
        f = f.push(field_view(app, page, field, false));
    }
    c = c.push(container(f).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    if m.installing {
        c = c.push(row![widgets::working(app.pulse), secondary(tr("Creating the base …"))].align_y(Alignment::Center));
    }
    c = c.push(page_actions(app, page, &m.actions));
    // Every base with Create Again and Remove (plan B166)
    if !m.bases.is_empty() {
        let mut rows = Column::new().spacing(spacing::L);
        for b in &m.bases {
            let mut about = Vec::new();
            if let Some(build) = &b.build {
                about.push(match &b.version {
                    Some(v) => format!("macOS {v} ({build})"),
                    None => format!("macOS {build}"),
                });
            }
            if let Some(c) = &b.credential {
                about.push(match &b.user {
                    Some(u) => format!("{c} ({u})"),
                    None => c.clone(),
                });
            }
            let mut line =
                row![container(name_line(b.name.clone(), vec![], Some(about.join(" · ")), vec![])).width(Length::Fill)]
                    .spacing(spacing::XL)
                    .align_y(Alignment::Center);
            for a in &b.actions {
                line = line.push(action_button(a, Some(page), app.pulse));
            }
            rows = rows.push(line);
            if let Some(h) = &b.hint {
                rows = rows.push(hint(h, app.pulse));
            }
        }
        c = c.push(container(rows).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
    }
    if let Some(l) = &m.log {
        c = c.push(log_section(app, l));
    }
    c.into()
}

/// The recipe sources (plan B147: a tab of the catalog): in their order, and a new one
fn sources<'a>(app: &'a App, page: &str, sp: &'a SourcesPage) -> El<'a> {
    let src = &sp.sources;
    let mut rows = Column::new();
    for r in &src.rows {
        let mut line = row![
            icon(&r.icon, text_size::BODY, style::SECONDARY),
            container(name_line(r.name.clone(), r.badges.iter().map(badge).collect(), Some(s(&r.subtitle)), vec![]))
                .width(Length::Fill),
        ]
        .spacing(spacing::XL)
        .align_y(Alignment::Center);
        for a in &r.actions {
            line = line.push(match a.on {
                Some(on) => widgets::tip(
                    toggler(on).size(16).style(style::switch).on_toggle_maybe(a.enabled.then(|| {
                        let a = a.clone();
                        move |_| Message::Run(Box::new(a.clone()), None)
                    })),
                    widgets::help_of(a),
                ),
                None => action_icon(a, app.pulse),
            });
        }
        rows = rows.push(container(line).padding([7.0, spacing::XL]));
    }
    let mut add = Column::new().spacing(spacing::L);
    for field in &src.add.fields {
        add = add.push(field_view(app, page, field, false));
    }
    add = add.push(row![space::horizontal(), button_of(&src.add_action, Some(page), app.pulse)]);
    let mut c = column![
        container(column![rows, divider(), container(add).padding(spacing::CARD_PADDING)])
            .width(Length::Fill)
            .style(style::card),
        widgets::help_note(s(&src.footer)),
    ]
    .spacing(spacing::M);
    // A catalog of one's own (plan B216)
    if let (Some(new), Some(action)) = (&src.new_catalog, &src.new_catalog_action) {
        let mut form = Column::new().spacing(spacing::L);
        for field in &new.fields {
            form = form.push(field_view(app, page, field, false));
        }
        form = form.push(row![space::horizontal(), button_of(action, Some(page), app.pulse)]);
        c = c.push(space::vertical().height(spacing::L));
        c = c.push(section_title(&new.title));
        c = c.push(container(form).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card));
        if let Some(f) = &new.footer {
            c = c.push(widgets::help_note(s(f)));
        }
    }
    c.into()
}

fn settings<'a>(app: &'a App, page: &str, st: &'a SettingsPage) -> El<'a> {
    let mut c = column![].spacing(spacing::XXL);
    c = c.push(settings_section(app, page, &st.general));
    c = c.push(settings_section(app, page, &st.guest));
    let df = &st.data_folder;
    let mut actions = row![text(df.location.clone()).size(text_size::CAPTION).width(Length::Fill)]
        .spacing(spacing::M)
        .align_y(Alignment::Center);
    if df.moving {
        actions = actions.push(widgets::working(app.pulse));
    }
    for a in &df.actions {
        actions = actions.push(action_button(a, None, app.pulse));
    }
    c = c.push(
        column![
            section_title(&df.title),
            container(actions).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card),
            secondary(s(&df.note)),
        ]
        .spacing(spacing::M),
    );
    // Settings → GitHub (plan B212)
    if let Some(gh) = &st.github {
        let mut lines = column![].spacing(spacing::XS);
        for l in &gh.lines {
            lines = lines.push(text(s(l)).size(text_size::BODY));
        }
        if let Some(code) = &gh.code {
            lines = lines.push(text(code.clone()).size(text_size::HEADLINE).font(iced::Font::MONOSPACE));
        }
        let mut buttons = row![].spacing(spacing::M).align_y(Alignment::Center);
        for a in &gh.actions {
            buttons = buttons.push(action_button(a, None, app.pulse));
        }
        c = c.push(
            column![
                section_title(&gh.title),
                container(column![lines, buttons].spacing(spacing::M))
                    .padding(spacing::CARD_PADDING)
                    .width(Length::Fill)
                    .style(style::card),
                secondary(s(&gh.note)),
            ]
            .spacing(spacing::M),
        );
    }
    // The app's own settings (not the core's)
    if cfg!(target_os = "linux") {
        c = c.push(
            column![
                section_title(&Text::new("This app")),
                container(
                    row![
                        column![
                            text(tr("Tray icon")).size(text_size::BODY),
                            secondary(tr("VMs, builds and Quit in the panel; closing the window keeps omaflake there")),
                        ]
                        .spacing(spacing::XXS)
                        .width(Length::Fill),
                        toggler(app.prefs.tray).size(16).style(style::switch).on_toggle(Message::SetTray),
                    ]
                    .align_y(Alignment::Center)
                )
                .padding(spacing::CARD_PADDING)
                .width(Length::Fill)
                .style(style::card),
            ]
            .spacing(spacing::M),
        );
    }
    c.into()
}

fn settings_section<'a>(app: &'a App, page: &str, sec: &'a SettingsSection) -> El<'a> {
    let mut f = Column::new().spacing(spacing::L);
    for field in &sec.fields {
        f = f.push(field_view(app, page, field, true));
    }
    let mut c = column![
        section_title(&sec.title),
        container(f).padding(spacing::CARD_PADDING).width(Length::Fill).style(style::card)
    ]
    .spacing(spacing::M);
    if let Some(foot) = &sec.footer {
        c = c.push(widgets::help_note(s(foot)));
    }
    c.into()
}

// MARK: Fields

/// A choice as `pick_list` shows it
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceItem {
    pub value: Value,
    pub label: String,
}

impl fmt::Display for ChoiceItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

/// A field's value now: what was typed into the form (`values.<valueParam>`), else the model's
pub fn field_value(app: &App, page: &str, field: &Field) -> Value {
    field.value_param.as_ref().and_then(|k| app.forms.get(page)?.get(k)).cloned().unwrap_or_else(|| field.value.clone())
}

/// One form field (api.md §10.3 Field). `store`: Settings – a change is stored at once (`set`); else the value goes
/// into the page's params.
pub fn field_view<'a>(app: &'a App, page: &str, field: &'a Field, store: bool) -> El<'a> {
    let value = field_value(app, page, field);
    let page_s = page.to_string();
    // A form keeps only fields with a `valueParam` (the others are shown, not kept)
    let kept = store || field.value_param.is_some();
    let enabled = field.enabled && kept;
    let set = {
        let (page, key) = (page_s.clone(), field.value_param.clone().unwrap_or_default());
        move |v: Value| -> Message {
            if store {
                Message::Store(Box::new(field.clone()), v)
            } else {
                Message::FormSet { page: page.clone(), key: key.clone(), value: v }
            }
        }
    };
    let label = text(s(&field.label)).size(text_size::CALLOUT).color(if field.enabled {
        style::TEXT
    } else {
        style::SECONDARY
    });
    let control: El<'a> = match field.kind {
        FieldKind::Toggle => {
            let on = value.as_bool().unwrap_or(false);
            let t = toggler(on)
                .size(16)
                .style(style::switch)
                .on_toggle_maybe(enabled.then_some(move |v: bool| set(json!(v))));
            row![container(label).width(Length::Fill), t].align_y(Alignment::Center).into()
        }
        FieldKind::Text => {
            let current = if store {
                app.edits.get(&field.id).cloned().unwrap_or_else(|| value.as_str().unwrap_or_default().to_string())
            } else {
                value.as_str().unwrap_or_default().to_string()
            };
            let placeholder = field.placeholder.as_ref().map(s).unwrap_or_default();
            let mut input = text_input(&placeholder, &current)
                .padding(spacing::M)
                .size(text_size::CALLOUT)
                .style(if field.error.is_some() { style::input_error } else { style::input });
            if enabled {
                if store {
                    let id = field.id.clone();
                    let submitted = current.clone();
                    input = input.on_input(move |t| Message::Edit { field: id.clone(), text: t }).on_submit(
                        Message::Store(
                            Box::new(field.clone()),
                            if submitted.trim().is_empty() { Value::Null } else { json!(submitted) },
                        ),
                    );
                } else {
                    input = input.on_input(move |t| set(json!(t)));
                }
            }
            let mut r = row![container(label).width(150), input].spacing(spacing::L).align_y(Alignment::Center);
            if field.ask.is_some() && enabled {
                r = r.push(choose_button(page, field));
            }
            r.into()
        }
        FieldKind::Number => {
            let n = value.as_i64().unwrap_or(0);
            let step = field.step.unwrap_or(1);
            let (min, max) = (field.min.unwrap_or(i64::MIN), field.max.unwrap_or(i64::MAX));
            let minus = (enabled && n - step >= min).then(|| set(json!(n - step)));
            let plus = (enabled && n + step <= max).then(|| set(json!(n + step)));
            row![
                container(label).width(Length::Fill),
                stepper_button("−", minus),
                container(text(n.to_string()).size(text_size::CALLOUT).font(style::medium()))
                    .width(36)
                    .align_x(Alignment::Center),
                stepper_button("+", plus),
            ]
            .spacing(spacing::S)
            .align_y(Alignment::Center)
            .into()
        }
        FieldKind::Choice => {
            let items: Vec<ChoiceItem> =
                field.choices.iter().map(|c| ChoiceItem { value: c.value.clone(), label: s(&c.label) }).collect();
            let selected = items.iter().find(|c| c.value == value).cloned();
            let list = pick_list(items, selected, move |c: ChoiceItem| set(c.value))
                .text_size(text_size::CALLOUT)
                .padding([spacing::S, spacing::L])
                .style(style::picker);
            row![container(label).width(Length::Fill), list].spacing(spacing::L).align_y(Alignment::Center).into()
        }
        FieldKind::Path => {
            let shown =
                value.as_str().map(str::to_string).or_else(|| field.placeholder.as_ref().map(s)).unwrap_or_default();
            let color = if value.is_null() { style::tertiary() } else { style::TEXT };
            let mut r = row![
                container(label).width(150),
                text(shown)
                    .size(text_size::CAPTION)
                    .color(color)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(spacing::L)
            .align_y(Alignment::Center);
            if !value.is_null() && enabled {
                let reset = field.help.as_ref().map(s).unwrap_or_else(|| tr("Default"));
                r = r.push(
                    button(caption(reset))
                        .padding([spacing::XS, spacing::L])
                        .style(style::action_button(style::TEXT, false))
                        .on_press(set(Value::Null)),
                );
            }
            if field.ask.is_some() && enabled {
                r = r.push(choose_button(page, field));
            }
            r.into()
        }
        FieldKind::Color => {
            // "#rrggbb" typed, with a swatch of it (plan B150; iced has no colour picker)
            let hex = value.as_str().unwrap_or_default().to_string();
            let swatch = container(space()).width(22).height(22).style(move |_| container::Style {
                background: Some(hex_color(&hex).into()),
                border: iced::border::rounded(4).color(style::SECONDARY).width(1),
                ..Default::default()
            });
            let mut input = text_input("#rrggbb", value.as_str().unwrap_or_default())
                .padding(spacing::M)
                .size(text_size::CALLOUT)
                .width(110)
                .style(if field.error.is_some() { style::input_error } else { style::input });
            if enabled {
                input = input.on_input(move |t| set(json!(t)));
            }
            row![container(label).width(Length::Fill), swatch, input]
                .spacing(spacing::L)
                .align_y(Alignment::Center)
                .into()
        }
        // A secret (plan B206): typed hidden, kept in the form only; the placeholder says whether one is kept
        FieldKind::Secret => {
            let current = value.as_str().unwrap_or_default().to_string();
            let placeholder = field.placeholder.as_ref().map(s).unwrap_or_default();
            let mut input = text_input(&placeholder, &current)
                .secure(true)
                .padding(spacing::M)
                .size(text_size::CALLOUT)
                .style(if field.error.is_some() { style::input_error } else { style::input });
            if enabled {
                input = input.on_input(move |t| set(json!(t)));
            }
            row![container(label).width(150), input].spacing(spacing::L).align_y(Alignment::Center).into()
        }
        FieldKind::Info => {
            let t: Option<Text> = serde_json::from_value(value.clone()).ok();
            let shown = t.as_ref().map(s).unwrap_or_else(|| value.as_str().unwrap_or_default().to_string());
            row![container(label).width(Length::Fill), caption(shown).color(style::SECONDARY)]
                .align_y(Alignment::Center)
                .into()
        }
    };
    let mut c = column![control].spacing(spacing::XXS);
    if let Some(e) = &field.error {
        c = c.push(caption(s(e)).color(style::DANGER));
    } else if !field.enabled {
        if let Some(r) = &field.reason {
            c = c.push(secondary(s(r)));
        }
    } else if let (Some(h), false) = (&field.help, field.kind == FieldKind::Path) {
        c = c.push(widgets::help_note(s(h)));
    }
    c.into()
}

fn choose_button<'a>(page: &str, field: &'a Field) -> El<'a> {
    let label = field.ask.as_ref().map(|a| s(&a.label)).unwrap_or_else(|| tr("Choose …"));
    button(
        row![icon("folder", text_size::CAPTION, style::TEXT), caption(label)]
            .spacing(spacing::S)
            .align_y(Alignment::Center),
    )
    .padding([spacing::XS, spacing::L])
    .style(style::action_button(style::TEXT, false))
    .on_press(Message::FormChoose { page: page.to_string(), field: Box::new(field.clone()) })
    .into()
}

fn stepper_button<'a>(label: &'a str, on: Option<Message>) -> El<'a> {
    button(container(text(label).size(text_size::BODY)).width(22).height(20).center_x(22).center_y(20))
        .padding(0)
        .style(style::action_button(style::TEXT, false))
        .on_press_maybe(on)
        .into()
}

#[cfg(test)]
pub mod tests {
    //! Model → view: every golden page model of the core (testdata/api/views) decodes into its page and is drawn
    //! without a panic; the parts the drawing relies on are checked.

    use std::path::PathBuf;

    use serde::de::DeserializeOwned;
    use serde_json::Value;

    use omaflake_client::views::home::HomePage;

    use super::*;
    use crate::app::{Modal, decode, page_ref};

    fn dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../omaflake-service/testdata/api/views")
    }

    pub fn golden_files() -> Vec<(String, Value)> {
        let mut out: Vec<(String, Value)> = std::fs::read_dir(dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .map(|p| {
                let v = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
                (p.file_name().unwrap().to_string_lossy().into_owned(), v)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn golden<T: DeserializeOwned>(name: &str) -> T {
        let v: Value = serde_json::from_slice(&std::fs::read(dir().join(format!("{name}.json"))).unwrap()).unwrap();
        serde_json::from_value(v).unwrap()
    }

    /// The page a golden file is a model of
    fn page_of(file: &str) -> Option<&'static str> {
        Some(match file.split('.').next()? {
            "home" => "home",
            "vms" => "vms",
            "images" => "images",
            "recipes" => "recipes",
            "looks" => "looks",
            "modules" => "modules",
            "profiles" => "profiles",
            "profile" => "profile",
            "networks" => "networks",
            "network" => "network",
            "networkMember" => "networkMember",
            "tunnel" => "tunnel",
            "volumes" => "volumes",
            "volume" => "volume",
            "volumeMount" => "volumeMount",
            "vmSettings" => "vmSettings",
            "welcome" => "welcome",
            "recipeStudio" => "recipeStudio",
            "keymapStudio" => "keymapStudio",
            "sources" => "sources",
            "recipeCatalog" => "recipeCatalog",
            "keymaps" => "keymaps",
            "keys" => "keys",
            "newVm" => "newVm",
            "build" => "build",
            "doctor" => "doctor",
            "diagnostics" => "diagnostics",
            "macBase" => "macBase",
            "settings" => "settings",
            "activity" => "activity",
            "vm" => "vm",
            "image" => "image",
            _ => return None,
        })
    }

    fn app_with(page: &str, params: Value, model: Model, stack: bool) -> App {
        let (mut app, _) = App::boot();
        let r = page_ref(page, params);
        app.models.insert(r.key(), model);
        if stack {
            app.stack.push(r);
        } else {
            app.tab = page.to_string();
        }
        app
    }

    #[test]
    fn every_golden_page_decodes_and_draws() {
        let mut drawn = 0;
        for (file, v) in golden_files() {
            let Some(page) = page_of(&file) else { continue };
            let model = decode(page, v);
            assert!(!matches!(model, Model::Error(_)), "{file}: {model:?}");
            let list = matches!(page, "vms" | "images" | "recipes" | "activity");
            let mut app = app_with(page, serde_json::json!({}), model, !list && page != "home");
            // Open every row, so the details are drawn too
            for k in ["vm:research", "vm:mac", "image:omaflake.nixos.dev@cedar-mango-lift"] {
                app.expanded.insert(k.into());
            }
            let _ = app.view(iced::window::Id::unique());
            drawn += 1;
        }
        // home.linux, settings.linux and recipes.loading among them
        assert!(drawn >= 18, "{drawn}");
    }

    #[test]
    fn titles_come_from_the_models() {
        for (file, v) in golden_files() {
            let Some(page) = page_of(&file) else { continue };
            let model = decode(page, v);
            assert!(model.title().is_some_and(|t| !s(t).is_empty()), "{file}");
        }
        let home = decode("home", golden("home"));
        assert_eq!(home.title().map(s).as_deref(), Some("omaflake"));
        let vm: omaflake_client::views::vms::VmPage = golden("vm");
        assert_eq!(s(&vm.title), vm.row.name);
        let (app, _) = App::boot();
        let mut app = app;
        app.models.insert(page_ref("home", serde_json::json!({})).key(), home);
        assert_eq!(app.title(iced::window::Id::unique()), "omaflake");
        // A VM's page is drawn with its row
        let mut app = app_with("vm", serde_json::json!({"name": vm.row.name}), Model::Vm(Box::new(vm)), true);
        app.expanded.insert("vm:research".into());
        let _ = app.view(iced::window::Id::unique());
    }

    #[test]
    fn the_primary_action_is_the_models() {
        let vms: VmsPage = golden("vms");
        // A row without one (a VM that is starting) has no default action
        let primaries: Vec<&str> =
            vms.rows.iter().filter_map(|r| primary_of(&r.actions)).map(|a| a.id.as_str()).collect();
        assert!(!primaries.is_empty());
        assert!(primaries.iter().all(|id| matches!(*id, "terminal" | "startWindow" | "doctor")), "{primaries:?}");
        // A build row's click is its `open`
        let images: ImagesPage = golden("images");
        let j = images.jobs.first().unwrap();
        assert!(j.open.primary && primary_of(&j.actions).is_none());
        // Build is the build page's primary; Cancel (while it runs) is not
        let b: BuildPage = golden("build.failed");
        assert_eq!(primary_of(&b.actions).map(|a| a.id.as_str()), Some("build"));
        let b: BuildPage = golden("build");
        assert!(primary_of(&b.actions).is_none());
        let n: NewVmPage = golden("newVm");
        assert_eq!(primary_of(&n.actions).map(|a| a.id.as_str()), Some("create"));
        let sp: SourcesPage = golden("sources");
        assert!(sp.sources.add_action.primary);
        // The home header's short labels
        let home: omaflake_client::views::home::HomePage = golden("home");
        let short: Vec<String> = home.actions.iter().filter_map(|a| a.short_label.as_ref().map(s)).collect();
        assert_eq!(short, ["Doctor", "Data Folder", "Quit"]);
    }

    #[test]
    fn recipes_say_what_they_load_and_hide() {
        let r: RecipesPage = golden("recipes.loading");
        assert!(r.loading && r.loading_text.is_some());
        assert!(r.lab_hidden && r.lab_hint.as_ref().and_then(|h| h.action.as_ref()).is_some());
        let r: RecipesPage = golden("recipes");
        assert_eq!(r.offered_title.is_some(), !r.offered.is_empty());
    }

    #[test]
    fn mac_base_shows_the_ipsw_once_and_its_log() {
        let m: MacBasePage = golden("macBase");
        assert!(m.fields.iter().all(|f| f.id != "ipsw" && f.value_param.is_some()));
        let model = Model::MacBase(Box::new(m.clone()));
        let log = model.log().unwrap();
        assert_eq!(log.job, m.log.as_ref().unwrap().job);
        assert!(log.from <= log.lines);
    }

    #[test]
    fn ui_field_sets_the_value_of_its_page() {
        let m: MacBasePage = golden("macBase");
        let mut app = app_with("macBase", serde_json::json!({}), Model::MacBase(Box::new(m.clone())), true);
        let mut choose = omaflake_client::views::common::Action::field(
            "chooseIpsw",
            Text::new("Choose IPSW …"),
            None,
            "macBase",
            serde_json::json!({}),
            "ipsw",
            "ipsw",
        );
        choose.params["value"] = serde_json::json!("/tmp/x.ipsw");
        let _ = app.update(Message::Run(Box::new(choose), None));
        assert_eq!(app.forms["macBase"]["ipsw"], serde_json::json!("/tmp/x.ipsw"));
        assert_eq!(app.current().unwrap().params["values"]["ipsw"], serde_json::json!("/tmp/x.ipsw"));
        // "Use Apple's": value null – back to the default
        let apple = m.ipsw.actions.iter().find(|a| a.id == "useApple").cloned().unwrap_or_else(|| {
            let mut a = omaflake_client::views::common::Action::field(
                "useApple",
                Text::new("Use Apple's"),
                None,
                "macBase",
                serde_json::json!({}),
                "ipsw",
                "ipsw",
            );
            a.params["value"] = Value::Null;
            a
        });
        assert_eq!(apple.params["page"], "macBase");
        let _ = app.update(Message::Run(Box::new(apple), None));
        assert!(!app.forms["macBase"].contains_key("ipsw"));
        // Chosen values are kept by valueParam: the credential of the base (plan B139)
        let credential = m.fields.iter().find(|f| f.id == "credential").unwrap();
        let _ = app.update(Message::FormSet {
            page: "macBase".into(),
            key: credential.value_param.clone().unwrap(),
            value: serde_json::json!("c-2"),
        });
        assert_eq!(field_value(&app, "macBase", credential), serde_json::json!("c-2"));
    }

    #[test]
    fn guides_open_their_file_or_url() {
        let d: DoctorPage = golden("doctor");
        let guide = d
            .sections
            .iter()
            .flat_map(|s| &s.items)
            .flat_map(|i| &i.actions)
            .find(|a| a.id == "guide")
            .expect("a guide in the doctor");
        let params = &guide.params["params"];
        assert!(params["title"]["text"].is_string());
        assert_eq!(crate::app::guide_target(params), "https://omaflake.dev/linux-builder/");
        let bundled = serde_json::json!({"url": "https://omaflake.dev/linux-builder/", "path": "/x/linux-builder.md"});
        assert_eq!(crate::app::guide_target(&bundled), "/x/linux-builder.md");
    }

    #[test]
    fn a_refusal_reads_its_reason_as_text() {
        let v: Value =
            serde_json::from_slice(&std::fs::read(dir().join("../packages.inspect.invalid.json")).unwrap()).unwrap();
        let answer = v.get("result").cloned().unwrap_or(v);
        let why = crate::app::refusal("/x", &answer);
        assert!(why.starts_with("/x: ") && !why.ends_with("not usable"), "{why}");
        let import: omaflake_client::views::import::ImportPage = golden("import");
        assert!(!s(&import.title).is_empty());
    }

    #[test]
    fn activity_marks_are_forgotten_with_a_new_server() {
        let a: Value = golden("activity");
        let newest = a["entries"][0]["id"].as_u64().unwrap();
        let (mut app, _) = App::boot();
        let arrives = |app: &mut App, model: Value| {
            let _ = app.update(Message::Core(crate::backend::Event::Notification(
                "view.changed".into(),
                serde_json::json!({"page": "activity", "params": {}, "model": model}),
            )));
        };
        // The old server's list, with higher ids: what happened before this app opened is seen
        let mut old = a.clone();
        old["entries"][0]["id"] = serde_json::json!(newest + 100);
        arrives(&mut app, old);
        assert_eq!(app.seen_activity, newest + 100);
        assert!(!app.unseen_activity());
        // The new server's ids start again: the mark is forgotten, its entries are unseen – and no toast for them
        arrives(&mut app, a);
        assert_eq!(app.seen_activity, 0);
        assert!(app.unseen_activity());
        assert!(app.toast.is_none());
    }

    fn core_says(app: &mut App, method: &str, params: Value) {
        let _ = app.update(Message::Core(crate::backend::Event::Notification(method.into(), params)));
    }

    /// A form asks for a new page with every value typed: only the models the session keeps stay
    #[test]
    fn models_of_pages_no_longer_shown_go() {
        let model: Value = golden("newVm");
        let (mut app, _) = App::boot();
        app.stack.push(page_ref("newVm", serde_json::json!({"image": "i"})));
        for n in 0..40 {
            let value = serde_json::json!(format!("vm{n}"));
            let _ = app.update(Message::FormSet { page: "newVm".into(), key: "name".into(), value });
            let shown = app.current().unwrap();
            // Until its model comes, the one before is drawn
            assert_eq!(app.model(&shown).is_some(), n > 0);
            core_says(
                &mut app,
                "view.changed",
                serde_json::json!({"page": "newVm", "params": shown.params, "model": model}),
            );
            assert!(app.models.contains_key(&shown.key()));
        }
        assert_eq!(app.models.len(), 1, "a model per value typed is kept");
        assert!(app.animated.len() <= 1);
    }

    /// Jobs are the service's: when it ends, they leave the tray (a new one counts from j1 again)
    #[test]
    fn jobs_of_a_service_that_ended_leave_the_tray() {
        let (mut app, _) = App::boot();
        let job = serde_json::json!({"job": {"id": "j1", "kind": "build", "title": "Build dev", "state": "running",
            "cancellable": true, "logLines": 0, "hiddenLines": 0}});
        core_says(&mut app, "jobs.changed", job.clone());
        assert!(format!("{:?}", app.tray_model()).contains("Build dev"));
        let _ = app.update(Message::Core(crate::backend::Event::Disconnected("the service ended".into())));
        assert!(!format!("{:?}", app.tray_model()).contains("Build dev"));
        // An ended job leaves it too
        core_says(&mut app, "jobs.changed", job);
        let mut ended = serde_json::json!({"job": {"id": "j1", "kind": "build", "title": "Build dev",
            "state": "finished", "cancellable": false, "logLines": 0, "hiddenLines": 0}});
        core_says(&mut app, "jobs.changed", ended.take());
        assert!(!format!("{:?}", app.tray_model()).contains("Build dev"));
    }

    /// The session's question is the app's sheet; cancelled, its action is not sent
    #[test]
    fn a_question_is_a_sheet_and_cancel_ends_its_action() {
        let home: HomePage = golden("home");
        let quit = home.actions.iter().find(|a| a.method == "ui.quit").unwrap().clone();
        assert!(quit.confirm.is_some());
        let (mut app, _) = App::boot();
        let _ = app.update(Message::Run(Box::new(quit.clone()), None));
        assert!(matches!(app.modal, Some(Modal::Confirm { .. })) && app.session.question().is_some());
        let _ = app.update(Message::ModalCancel);
        assert!(app.modal.is_none() && app.session.question().is_none());
        // Esc does the same
        let _ = app.update(Message::Run(Box::new(quit), None));
        let _ = app.update(Message::Back);
        assert!(app.modal.is_none() && app.session.question().is_none());
        // A value asked in a sheet: what is typed stays until it is answered
        let ask = omaflake_client::views::common::Ask::new(
            "value",
            omaflake_client::views::common::AskKind::Text,
            omaflake_client::views::Text::new("Name"),
        );
        let rename = Action::field(
            "name",
            omaflake_client::views::Text::new("Name"),
            None,
            "newVm",
            serde_json::json!({}),
            "name",
            "name",
        )
        .ask(ask);
        let _ = app.update(Message::Run(Box::new(rename), None));
        let _ = app.update(Message::ModalInput("dev".into()));
        assert!(matches!(&app.modal, Some(Modal::Ask { value, .. }) if value == "dev"));
        let _ = app.update(Message::ModalOk);
        assert!(app.modal.is_none() && app.session.question().is_none());
        assert_eq!(app.forms["newVm"]["name"], serde_json::json!("dev"));
    }

    #[test]
    fn the_view_changed_event_carries_a_page() {
        let v: Value = golden("event.view.changed");
        let page = v["page"].as_str().unwrap();
        assert!(!matches!(decode(page, v["model"].clone()), Model::Error(_)));
        assert!(
            matches!(decode("vms", serde_json::json!({"error": {"message": "gone"}})), Model::Error(m) if m == "gone")
        );
        assert!(matches!(decode("vms", serde_json::json!({"rows": 3})), Model::Error(_)));
    }

    #[test]
    fn rows_map_their_model() {
        let vms: VmsPage = golden("vms");
        let running = vms.rows.iter().find(|r| r.lamp.state == omaflake_client::views::common::LampState::On).unwrap();
        // A running VM's row offers terminal and stop; its details hold switches and greyed-out removals
        let ids: Vec<&str> = running.actions.iter().map(|a| a.id.as_str()).collect();
        assert!(ids.contains(&"terminal") && ids.contains(&"stop"), "{ids:?}");
        assert!(running.detail.switches.iter().all(|a| a.on.is_some()));
        assert!(running.detail.actions.iter().any(|a| !a.enabled && a.reason.is_some()));
        assert!(crate::icons::glyph(running.kind.icon.as_str()).is_some());
        let filtered: VmsPage = golden("vms.filtered");
        assert!(filtered.head.filter.as_ref().unwrap().active);
    }

    #[test]
    fn form_values_go_into_the_page_action() {
        let n: NewVmPage = golden("newVm");
        let mut app = app_with("newVm", serde_json::json!({"image": n.image}), Model::NewVm(Box::new(n.clone())), true);
        let cpus = n.sections.iter().flat_map(|s| &s.fields).find(|f| f.id == "cpus").unwrap().clone();
        assert_eq!(field_value(&app, "newVm", &cpus), serde_json::json!(2), "the default profile's");
        app.forms.entry("newVm".into()).or_default().insert("cpus".into(), serde_json::json!(6));
        assert_eq!(field_value(&app, "newVm", &cpus), serde_json::json!(6));
        // The page is asked again with the values
        let shown = app.current().unwrap();
        assert_eq!(shown.params["values"]["cpus"], serde_json::json!(6));
    }

    #[test]
    fn choices_show_their_labels() {
        let n: NewVmPage = golden("newVm");
        let network = n.sections.iter().flat_map(|s| &s.fields).find(|f| f.kind == FieldKind::Choice).unwrap();
        let items: Vec<ChoiceItem> =
            network.choices.iter().map(|c| ChoiceItem { value: c.value.clone(), label: s(&c.label) }).collect();
        assert!(items.iter().any(|i| i.value == network.value));
        assert!(items.iter().all(|i| !i.to_string().is_empty()));
    }

    /// The app ticks (and redraws) only while a page shows something working (plan B123)
    #[test]
    fn only_working_pages_tick() {
        let v = |n: &str| -> Value { golden(n) };
        assert!(crate::app::pulses(&v("build")));
        assert!(crate::app::pulses(&serde_json::json!({"rows": [{"lamp": {"state": "working"}}]})));
        assert!(crate::app::pulses(&serde_json::json!({"actions": [{"id": "stop", "busy": true}]})));
        assert!(crate::app::pulses(&serde_json::json!({"loading": true})));
        assert!(!crate::app::pulses(&serde_json::json!({"rows": [{"lamp": {"state": "on"}}], "loading": false})));
        assert!(!crate::app::pulses(&v("settings")));
        let (mut app, _) = App::boot();
        app.set_model("a".into(), "build", v("build"));
        assert!(app.animated.contains("a"));
        app.set_model("a".into(), "settings", v("settings"));
        assert!(app.animated.is_empty());
    }
}
