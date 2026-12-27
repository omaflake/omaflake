// SPDX-License-Identifier: AGPL-3.0-or-later
//! The tray icon (plan B119): a StatusNotifierItem (`kernoid-desktop`; KDE, Cinnamon, XFCE, waybar's `tray`; GNOME only
//! with the AppIndicator extension) with the VMs, their start/stop, running builds, "Open omaflake" and Quit. What it
//! shows is built here from the `vms` page and the jobs, the same on every platform (and tested); the D-Bus side
//! exists only on Linux.

use omaflake_client::types::{JobDto, JobKind};
use omaflake_client::views::common::{Action, LampState};
use omaflake_client::views::vms::VmsPage;

use kernoid_desktop::{Icon, Item};

use crate::text::{s, tr, trf};

/// What the tray shows
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrayModel {
    pub tooltip: String,
    pub entries: Vec<Entry>,
    /// Something needs attention or works (a running build): the icon's status
    pub busy: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    /// A VM: its name and status, the actions it offers now (start, stop, terminal)
    Vm {
        label: String,
        running: bool,
        actions: Vec<Action>,
    },
    /// A line that only informs (a running build, "No VMs")
    Note(String),
    Separator,
    Open,
    Quit,
}

/// What a click in the tray asks of the app
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Open,
    Quit,
    Run(Box<Action>),
}

/// The row actions the tray offers
const OFFERED: [&str; 4] = ["startWindow", "startHeadless", "terminal", "stop"];

/// The tray's menu and tooltip from the (unfiltered) VM list and the jobs
pub fn model(vms: Option<&VmsPage>, jobs: &[JobDto]) -> TrayModel {
    let mut entries = Vec::new();
    let mut running = 0;
    match vms {
        Some(page) if !page.rows.is_empty() => {
            for row in &page.rows {
                let on = row.lamp.state == LampState::On;
                running += on as usize;
                let actions: Vec<Action> = OFFERED
                    .iter()
                    .filter_map(|id| row.actions.iter().find(|a| a.id == *id && a.enabled))
                    .cloned()
                    .collect();
                entries.push(Entry::Vm {
                    label: format!("{} – {}", row.name, s(&row.lamp.help)),
                    running: on,
                    actions,
                });
            }
        }
        Some(_) => entries.push(Entry::Note(tr("No VMs yet"))),
        None => entries.push(Entry::Note(tr("Connecting …"))),
    }
    let builds: Vec<&JobDto> = jobs.iter().filter(|j| j.kind == JobKind::Build && j.state.is_active()).collect();
    if !builds.is_empty() {
        entries.push(Entry::Separator);
        for b in &builds {
            let step = b
                .progress
                .as_ref()
                .filter(|p| p.total > 0)
                .map(|p| format!(" ({}/{})", p.step, p.total))
                .unwrap_or_default();
            entries.push(Entry::Note(format!("{}{step}", b.title)));
        }
    }
    entries.push(Entry::Separator);
    entries.push(Entry::Open);
    entries.push(Entry::Quit);
    let mut parts = vec![match running {
        0 => tr("No VM running"),
        1 => tr("1 VM running"),
        n => trf("%lld VMs running", &[n.into()]),
    }];
    match builds.len() {
        0 => {}
        1 => parts.push(tr("1 build")),
        n => parts.push(trf("%lld builds", &[n.into()])),
    }
    TrayModel { tooltip: parts.join(" · "), entries, busy: !builds.is_empty() }
}

/// The menu as the desktop gets it
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn menu(entries: &[Entry]) -> Vec<Item<Command>> {
    entries
        .iter()
        .map(|e| match e {
            Entry::Vm { label, running, actions } => {
                let items: Vec<_> =
                    actions.iter().map(|a| Item::new(s(&a.label), Command::Run(Box::new(a.clone())))).collect();
                let offers = !items.is_empty();
                Item::submenu(format!("{} {label}", if *running { "●" } else { "○" }), items).enabled(offers)
            }
            Entry::Note(text) => Item::note(text.as_str()),
            Entry::Separator => Item::separator(),
            Entry::Open => Item::new(tr("Open omaflake"), Command::Open),
            Entry::Quit => Item::new(tr("Quit"), Command::Quit),
        })
        .collect()
}

/// The brand's app icon (rounded, works on light and dark panels), as pixels: brand/png/icon/omaflake-icon-<size>.png
/// through ImageMagick's `magick <png> -depth 8 rgba:<file>`
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn icons() -> Vec<Icon> {
    let icon = |size, pixels: &[u8]| Icon::rgba(size, size, pixels).expect("tested below");
    vec![
        icon(32, include_bytes!("../assets/omaflake-icon-32.rgba")),
        icon(64, include_bytes!("../assets/omaflake-icon-64.rgba")),
    ]
}

#[cfg(target_os = "linux")]
pub use linux::{TrayHandle, stream};

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::{Arc, mpsc};

    use iced::futures::channel::mpsc::Sender;
    use iced::futures::{SinkExt, Stream};
    use kernoid_desktop::{Look, Tray, View};

    use super::{Command, TrayModel, icons, menu};

    fn view(model: &TrayModel) -> View<Command> {
        View { tooltip: model.tooltip.clone(), menu: menu(&model.entries) }
    }

    /// The running tray: the app updates its model, and drops it when the user switches it off. The desktop is spoken to
    /// on a thread of its own, not on the UI's – which also takes the icon away, as the last to hold it.
    #[derive(Clone)]
    pub struct TrayHandle {
        tray: Arc<Tray<Command>>,
        models: mpsc::Sender<TrayModel>,
    }

    impl std::fmt::Debug for TrayHandle {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("TrayHandle")
        }
    }

    impl TrayHandle {
        fn new(tray: Tray<Command>) -> TrayHandle {
            let tray = Arc::new(tray);
            let (models, changes) = mpsc::channel();
            let shown = tray.clone();
            std::thread::spawn(move || {
                while let Ok(model) = changes.recv() {
                    shown.set(view(&model));
                }
                drop(shown);
            });
            TrayHandle { tray, models }
        }

        pub fn set(&self, model: TrayModel) {
            let _ = self.models.send(model);
        }

        /// Whether a panel shows the icon now: without one the app must not hide behind it
        pub fn visible(&self) -> bool {
            self.tray.visible()
        }
    }

    #[derive(Debug, Clone)]
    pub enum Event {
        Ready(TrayHandle),
        Command(Command),
        Failed(String),
    }

    /// The tray as a stream for `Subscription::run`
    pub fn stream() -> impl Stream<Item = Event> {
        iced::stream::channel(32, async |mut out: Sender<Event>| {
            let (tx, rx) = mpsc::channel();
            let start = move || {
                let look = Look::new("omaflake", icons()).on_click(Command::Open);
                Tray::start(look, view(&TrayModel::default()), move |command| {
                    let _ = tx.send(command);
                })
            };
            match std::thread::spawn(start).join() {
                Ok(Ok(tray)) => {
                    let _ = out.send(Event::Ready(TrayHandle::new(tray))).await;
                }
                Ok(Err(e)) => {
                    let _ = out.send(Event::Failed(e.to_string())).await;
                    return;
                }
                Err(_) => return,
            }
            std::thread::spawn(move || {
                while let Ok(c) = rx.recv() {
                    if iced::futures::executor::block_on(out.send(Event::Command(c))).is_err() {
                        return;
                    }
                }
            });
            std::future::pending::<()>().await
        })
    }
}

#[cfg(target_os = "linux")]
pub use linux::Event;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::tests::golden;

    #[test]
    fn menu_from_the_vm_list() {
        let page: VmsPage = golden("vms");
        let m = model(Some(&page), &[]);
        let vms: Vec<&Entry> = m.entries.iter().filter(|e| matches!(e, Entry::Vm { .. })).collect();
        assert_eq!(vms.len(), page.rows.len());
        // A running VM offers its terminal and stop, never a start
        let running = m.entries.iter().find_map(|e| match e {
            Entry::Vm { running: true, actions, label } => Some((label, actions)),
            _ => None,
        });
        let (label, actions) = running.expect("the fixture has a running VM");
        assert!(label.contains("Running"), "{label}");
        let ids: Vec<&str> = actions.iter().map(|a| a.id.as_str()).collect();
        assert!(ids.contains(&"stop") && !ids.contains(&"startWindow"), "{ids:?}");
        assert!(actions.iter().all(|a| a.enabled));
        assert_eq!(m.entries[m.entries.len() - 2..], [Entry::Open, Entry::Quit]);
        assert!(m.tooltip.starts_with("1 VM running"), "{}", m.tooltip);
        assert!(!m.busy);
    }

    #[test]
    fn builds_and_empty_lists() {
        let images: omaflake_client::views::images::ImagesPage = golden("images");
        let jobs: Vec<JobDto> = images.jobs.iter().map(|j| j.job.clone()).collect();
        let active = jobs.iter().filter(|j| j.kind == JobKind::Build && j.state.is_active()).count();
        let m = model(None, &jobs);
        assert_eq!(m.entries[0], Entry::Note("Connecting …".into()));
        assert_eq!(m.busy, active > 0);
        let notes = m.entries.iter().filter(|e| matches!(e, Entry::Note(_))).count();
        assert_eq!(notes, 1 + active);
        if active > 0 {
            assert!(m.tooltip.contains("build"), "{}", m.tooltip);
        }
        let empty = VmsPage { rows: vec![], ..golden::<VmsPage>("vms") };
        assert_eq!(model(Some(&empty), &[]).entries[0], Entry::Note("No VMs yet".into()));
        assert_eq!(model(Some(&empty), &[]).tooltip, "No VM running");
    }

    #[test]
    fn the_menu_and_its_icon() {
        let page: VmsPage = golden("vms");
        let m = model(Some(&page), &[]);
        let menu = menu(&m.entries);
        assert_eq!(menu.len(), m.entries.len());
        assert!(menu.iter().zip(&m.entries).all(|(item, entry)| {
            // A VM that offers nothing is grey; everything else is what it says
            !matches!(entry, Entry::Vm { actions, .. } if actions.is_empty()) || *item == item.clone().enabled(false)
        }));
        assert_eq!(icons().len(), 2);
    }
}
