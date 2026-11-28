//! The left pane's activity bar and its views. A strip of icons on the
//! pane's edge picks what the pane shows: projects on every machine, the
//! file tree, threads, or Dispatch. Clicking the open view's icon folds the
//! pane down to the strip, and clicking any icon unfolds it again.

use agent_servers::HubStatus;
use agent_ui::{Agent, AgentPanel, NewThread, hub_sync::HubSync};
use chrono::{DateTime, Utc};
use collections::{HashMap, HashSet};
use db::kvp::KeyValueStore;
use gpui::{
    Action as _, AnyElement, App, ClickEvent, Context, Entity, Global, Pixels, SharedString,
    WeakEntity, Window, px,
};
use project::AgentServerStore;
use remote::{ConnectionRoute, ConnectionState, RemoteConnectionOptions, SshConnectionOptions};
use serde::{Deserialize, Serialize};
use sidebar::ThreadActivity;
use ui::{
    ContextMenu, Indicator, ListItem, ListItemSpacing, PopoverMenu, Tooltip, prelude::*,
    right_click_menu,
};
use util::ResultExt as _;
use workspace::{
    Workspace,
    dock::{Panel as _, PanelSizeState},
};
use zed_actions::OpenRemote;

use crate::{
    FleetMachine, FleetPanel, FleetProject, FleetThread, LOCAL_MACHINE_KEY, SshRoutes,
    matches_in_order, set_fleet_route, short_age, ssh_machine_key,
};

const LEFT_PANE_KEY: &str = "fleet_panel_left_pane";
const PINNED_PROJECTS_KEY: &str = "fleet_panel_pinned_projects";

/// Recent projects a machine lists before "Show N more". Pinned projects
/// list on top of these.
pub(crate) const RECENT_SHOWN_PER_MACHINE: usize = 4;

/// The pane's width when folded down to the strip.
const FOLDED_WIDTH: Pixels = px(45.);
/// Narrower than this, the pane counts as folded.
const FOLDED_BELOW: Pixels = px(80.);
/// The width the pane unfolds to when no earlier width is known.
const UNFOLDED_WIDTH: Pixels = px(300.);

/// What the left pane shows next to its strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum LeftPaneView {
    #[default]
    Projects,
    Files,
    Threads,
    Dispatch,
}

impl LeftPaneView {
    fn icon(self) -> IconName {
        match self {
            Self::Projects => IconName::Server,
            Self::Files => IconName::FileTree,
            Self::Threads => IconName::Chat,
            Self::Dispatch => IconName::Sparkle,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Projects => "Projects",
            Self::Files => "Files",
            Self::Threads => "Threads",
            Self::Dispatch => "Dispatch",
        }
    }
}

/// What the pane remembers between launches.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct SavedLeftPane {
    #[serde(default)]
    pub view: LeftPaneView,
    /// The width to unfold to, saved when the pane is folded.
    #[serde(default)]
    pub unfolded_width: Option<f32>,
}

pub(crate) fn load_left_pane(cx: &App) -> SavedLeftPane {
    KeyValueStore::global(cx)
        .read_kvp(LEFT_PANE_KEY)
        .log_err()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).log_err())
        .unwrap_or_default()
}

fn save_left_pane(saved: &SavedLeftPane, cx: &App) {
    let Some(json) = serde_json::to_string(saved).log_err() else {
        return;
    };
    let kvp = KeyValueStore::global(cx);
    cx.background_spawn(async move {
        kvp.write_kvp(LEFT_PANE_KEY.to_string(), json)
            .await
            .log_err();
    })
    .detach();
}

/// Projects pinned to the top of their machine, by `FleetProject::pin_key`.
#[derive(Default)]
pub(crate) struct PinnedProjects(HashSet<String>);

impl Global for PinnedProjects {}

impl PinnedProjects {
    pub(crate) fn contains(&self, project: &FleetProject) -> bool {
        self.0.contains(&project.pin_key())
    }
}

pub(crate) fn load_pinned_projects(cx: &mut App) {
    let pinned = KeyValueStore::global(cx)
        .read_kvp(PINNED_PROJECTS_KEY)
        .log_err()
        .flatten()
        .and_then(|json| serde_json::from_str::<Vec<String>>(&json).log_err())
        .unwrap_or_default();
    cx.set_global(PinnedProjects(pinned.into_iter().collect()));
}

fn toggle_pin(project: &FleetProject, cx: &mut App) {
    let key = project.pin_key();
    cx.update_global::<PinnedProjects, _>(|pinned, _| {
        if !pinned.0.remove(&key) {
            pinned.0.insert(key);
        }
    });
    let mut keys = cx
        .global::<PinnedProjects>()
        .0
        .iter()
        .cloned()
        .collect::<Vec<_>>();
    keys.sort();
    let Some(json) = serde_json::to_string(&keys).log_err() else {
        return;
    };
    let kvp = KeyValueStore::global(cx);
    cx.background_spawn(async move {
        kvp.write_kvp(PINNED_PROJECTS_KEY.to_string(), json)
            .await
            .log_err();
    })
    .detach();
}

impl FleetProject {
    /// Identifies a project across launches: its machine and its folders.
    pub(crate) fn pin_key(&self) -> String {
        project_key(&self.machine_key, self.paths.ordered_paths())
    }
}

fn project_key<'a>(
    machine_key: &str,
    paths: impl Iterator<Item = &'a std::path::PathBuf>,
) -> String {
    let mut key = machine_key.to_string();
    for path in paths {
        key.push('\n');
        key.push_str(&path.to_string_lossy());
    }
    key
}

/// The projects a machine lists: pinned ones first, then the others in
/// order, up to `limit` unless `show_all`. Also returns how many are left out.
pub(crate) fn visible_projects(
    projects: &[FleetProject],
    is_pinned: impl Fn(&FleetProject) -> bool,
    show_all: bool,
    limit: usize,
) -> (Vec<&FleetProject>, usize) {
    let (pinned, others): (Vec<_>, Vec<_>) =
        projects.iter().partition(|project| is_pinned(project));
    let shown = if show_all {
        others.len()
    } else {
        limit.min(others.len())
    };
    let hidden = others.len() - shown;
    let visible = pinned
        .into_iter()
        .chain(others.into_iter().take(shown))
        .collect();
    (visible, hidden)
}

/// How many of a project's threads need you, are running, or finished unread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectThreads {
    pub waiting: usize,
    pub running: usize,
    pub unread: usize,
}

impl ProjectThreads {
    /// The short status a project row shows, if any of its threads is active.
    pub(crate) fn label(self) -> Option<(String, Color)> {
        if self.waiting > 0 {
            Some(("needs you".to_string(), Color::Error))
        } else if self.running > 0 {
            Some((format!("{} running", self.running), Color::Warning))
        } else if self.unread > 0 {
            Some(("done".to_string(), Color::Success))
        } else {
            None
        }
    }
}

/// Active threads counted per project, keyed like `FleetProject::pin_key`.
/// `primaries` moves threads opened over a secondary address to their machine.
pub(crate) fn threads_by_project(
    threads: &[FleetThread],
    primaries: &HashMap<String, SshConnectionOptions>,
) -> HashMap<String, ProjectThreads> {
    let mut counts = HashMap::<String, ProjectThreads>::default();
    for thread in threads {
        let Some(activity) = thread.activity else {
            continue;
        };
        let Some(key) = thread_project_key(thread, primaries) else {
            continue;
        };
        let entry = counts.entry(key).or_default();
        match activity {
            ThreadActivity::WaitingForApproval => entry.waiting += 1,
            ThreadActivity::Running => entry.running += 1,
            ThreadActivity::Unread => entry.unread += 1,
        }
    }
    counts
}

/// Threads waiting for approval, for the badge on the Threads icon.
/// Threads in the project keyed `project` that wait for approval, for the
/// badge on the Threads icon.
pub(crate) fn approvals(
    threads: &[FleetThread],
    project: Option<&str>,
    primaries: &HashMap<String, SshConnectionOptions>,
) -> usize {
    threads
        .iter()
        .filter(|thread| thread.activity == Some(ThreadActivity::WaitingForApproval))
        .filter(|thread| {
            project.is_some() && thread_project_key(thread, primaries).as_deref() == project
        })
        .count()
}

/// Everything the Projects view shows, gathered by the panel's render.
pub(crate) struct ProjectsData {
    pub machines: Vec<FleetMachine>,
    pub open: Vec<FleetProject>,
    pub active: Option<FleetProject>,
    pub configured: HashMap<String, SshConnectionOptions>,
    pub machine_status: HashMap<String, (Option<ConnectionRoute>, ConnectionState)>,
    pub threads: HashMap<String, ProjectThreads>,
}

impl FleetPanel {
    pub(crate) fn dispatch_available(cx: &App) -> bool {
        HubSync::try_global(cx).is_some_and(|hub| *hub.read(cx).status() != HubStatus::Off)
    }

    /// Switches the pane to `view`, or folds the pane when `view` is already
    /// showing. A folded pane unfolds on any click.
    fn select_view(&mut self, view: LeftPaneView, window: &mut Window, cx: &mut Context<Self>) {
        let reselected = self.view == view;
        if !reselected {
            self.view = view;
            self.save_left_pane(cx);
            cx.notify();
        }
        let workspace = self.workspace.clone();
        // Deferred: resizing reads this panel, which is busy handling the click.
        window.defer(cx, move |window, cx| {
            resize_for_selection(workspace, reselected, window, cx)
        });
    }

    fn save_left_pane(&self, cx: &App) {
        save_left_pane(
            &SavedLeftPane {
                view: self.view,
                unfolded_width: self.unfolded_width.map(f32::from),
            },
            cx,
        );
    }

    /// The view to show: the chosen one, unless it isn't available here.
    pub(crate) fn effective_view(&self, window: &Window, cx: &App) -> LeftPaneView {
        match self.view {
            LeftPaneView::Threads if !Self::threads_available(window, cx) => LeftPaneView::Projects,
            LeftPaneView::Dispatch if !Self::dispatch_available(cx) => LeftPaneView::Projects,
            view => view,
        }
    }

    pub(crate) fn threads_available(window: &Window, cx: &App) -> bool {
        window
            .root::<workspace::MultiWorkspace>()
            .flatten()
            .is_some_and(|workspace| workspace.read(cx).multi_workspace_enabled(cx))
    }

    pub(crate) fn render_activity_bar(
        &self,
        approvals: usize,
        network_names: &[String],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.theme().colors();
        let current = self.effective_view(window, cx);
        let (hover, selected_bg, accent, badge_text) = (
            colors.element_hover,
            colors.element_selected,
            colors.text_accent,
            colors.background,
        );
        let mut views = vec![LeftPaneView::Projects, LeftPaneView::Files];
        if Self::threads_available(window, cx) {
            views.push(LeftPaneView::Threads);
        }
        if Self::dispatch_available(cx) {
            views.push(LeftPaneView::Dispatch);
        }
        let on_left = self.position != workspace::dock::DockPosition::Right;
        let buttons = views.into_iter().map(|view| {
            let selected = view == current;
            let badge = (view == LeftPaneView::Threads && approvals > 0).then_some(approvals);
            let tooltip = match badge {
                Some(count) => format!("Threads · {count} in this project need you"),
                None => view.label().to_string(),
            };
            div()
                .id(SharedString::from(format!("fleet-view-{}", view.label())))
                .relative()
                .size(px(34.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .when(selected, |this| this.bg(selected_bg))
                .hover(move |style| style.bg(hover))
                .child(Icon::new(view.icon()).color(if selected {
                    Color::Default
                } else {
                    Color::Muted
                }))
                .when(selected, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(8.))
                            .h(px(18.))
                            .w(px(2.))
                            .rounded_sm()
                            .bg(accent)
                            .map(|bar| {
                                if on_left {
                                    bar.left(px(-5.))
                                } else {
                                    bar.right(px(-5.))
                                }
                            }),
                    )
                })
                .when_some(badge, |this, count| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(1.))
                            .right(px(0.))
                            .min_w(px(14.))
                            .h(px(14.))
                            .px(px(3.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(accent)
                            .text_color(badge_text)
                            .text_size(px(9.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(count.to_string()),
                    )
                })
                .tooltip(Tooltip::text(tooltip))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select_view(view, window, cx)
                }))
        });

        let network = (!network_names.is_empty()).then(|| {
            let current = cx
                .try_global::<SshRoutes>()
                .and_then(|routes| routes.fleet.clone());
            let names = network_names.to_vec();
            PopoverMenu::new("fleet-network-menu")
                .trigger(
                    IconButton::new("fleet-network-button", IconName::SignalHigh)
                        .icon_color(Color::Muted)
                        .tooltip(Tooltip::text(format!(
                            "Network: {}",
                            current.as_deref().unwrap_or("Auto")
                        ))),
                )
                .anchor(if on_left {
                    gpui::Anchor::BottomLeft
                } else {
                    gpui::Anchor::BottomRight
                })
                .menu(move |window, cx| {
                    let current = current.clone();
                    let names = names.clone();
                    Some(ContextMenu::build(window, cx, move |mut menu, _, _| {
                        menu = menu.header("Network for every machine").toggleable_entry(
                            "Auto",
                            current.is_none(),
                            IconPosition::Start,
                            None,
                            |_, cx| set_fleet_route(None, cx),
                        );
                        for name in names {
                            let selected = current.as_deref() == Some(name.as_str());
                            menu = menu.toggleable_entry(
                                name.clone(),
                                selected,
                                IconPosition::Start,
                                None,
                                move |_, cx| set_fleet_route(Some(name.clone()), cx),
                            );
                        }
                        menu
                    }))
                })
        });

        v_flex()
            .flex_none()
            .w(FOLDED_WIDTH - px(1.))
            .h_full()
            .py_1p5()
            .gap_1()
            .items_center()
            .map(|strip| {
                if on_left {
                    strip.border_r_1()
                } else {
                    strip.border_l_1()
                }
            })
            .border_color(colors.border_variant)
            .children(buttons)
            .child(div().flex_1())
            .children(network)
            .child(
                IconButton::new("fleet-settings-button", IconName::Settings)
                    .icon_color(Color::Muted)
                    .tooltip(Tooltip::text("Settings"))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(zed_actions::OpenSettings), cx)
                    }),
            )
    }

    fn view_header(&self, title: SharedString, detail: Option<SharedString>) -> gpui::Div {
        h_flex()
            .flex_none()
            .h(px(32.))
            .pl_3()
            .pr_1()
            .gap_1p5()
            .child(Label::new(title).size(LabelSize::Small))
            .children(detail.map(|detail| {
                Label::new(detail)
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .truncate()
            }))
            .child(div().flex_1())
    }

    pub(crate) fn render_projects_view(
        &mut self,
        data: ProjectsData,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ProjectsData {
            mut machines,
            open,
            active,
            configured,
            machine_status,
            threads,
        } = data;
        let query = self.project_filter.read(cx).text(cx);
        let query = query.trim().to_string();
        let has_remote_machines = machines
            .iter()
            .any(|machine| machine.key != LOCAL_MACHINE_KEY);
        // Remote machines first: they are where the work is.
        machines.sort_by_key(|machine| machine.key == LOCAL_MACHINE_KEY);
        let colors = cx.theme().colors();
        let now = Utc::now();

        let header = self
            .view_header("Projects".into(), None)
            .child(
                IconButton::new("fleet-open-folder", IconName::Plus)
                    .icon_size(IconSize::Small)
                    .icon_color(Color::Muted)
                    .tooltip(Tooltip::text("Open a folder on this computer"))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(workspace::Open::default().boxed_clone(), cx)
                    }),
            )
            .child(
                IconButton::new("fleet-add-machine-button", IconName::Server)
                    .icon_size(IconSize::Small)
                    .icon_color(Color::Muted)
                    .tooltip(Tooltip::text("Add a machine"))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(OpenRemote::default().boxed_clone(), cx)
                    }),
            );

        let search = h_flex()
            .flex_none()
            .mx_2()
            .mb_1p5()
            .px_2()
            .py_1()
            .gap_1p5()
            .rounded_md()
            .border_1()
            .border_color(colors.border)
            .bg(colors.editor_background)
            .child(
                Icon::new(IconName::MagnifyingGlass)
                    .size(IconSize::Small)
                    .color(Color::Muted),
            )
            .child(div().flex_1().min_w_0().child(self.project_filter.clone()));

        let mut list = v_flex()
            .id("fleet-projects-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb_2();

        if !query.is_empty() {
            let matches = machines
                .iter()
                .flat_map(|machine| machine.projects.iter())
                .filter(|project| {
                    let text = format!(
                        "{} {} {}",
                        project.name,
                        project.machine_label,
                        project.description()
                    );
                    query
                        .split_whitespace()
                        .all(|word| matches_in_order(word, &text))
                })
                .cloned()
                .collect::<Vec<_>>();
            if matches.is_empty() {
                list = list.child(
                    div().px_3().py_1().child(
                        Label::new("No matching projects")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
                );
            }
            for (index, project) in matches.into_iter().enumerate() {
                let is_active = active.as_ref().is_some_and(|active| active.same(&project));
                let status = threads.get(&project.pin_key()).copied().unwrap_or_default();
                let id = SharedString::from(format!("fleet-match-{index}"));
                list = list.child(
                    self.render_project_row(id, project, true, is_active, status, now, 0, cx),
                );
            }
            return v_flex()
                .size_full()
                .child(header)
                .child(search)
                .child(list)
                .into_any_element();
        }

        if !open.is_empty() {
            list = list.child(section_title(format!("Open · {}", open.len())));
            for (index, project) in open.iter().enumerate() {
                let is_active = active.as_ref().is_some_and(|active| active.same(project));
                let status = threads.get(&project.pin_key()).copied().unwrap_or_default();
                let id = SharedString::from(format!("fleet-open-{index}"));
                list = list.child(self.render_project_row(
                    id,
                    project.clone(),
                    true,
                    is_active,
                    status,
                    now,
                    0,
                    cx,
                ));
            }
        }

        list = list.child(section_title("Machines".to_string()));
        let pinned = cx.global::<PinnedProjects>().0.clone();
        for (machine_index, machine) in machines.iter().enumerate() {
            let is_local = machine.key == LOCAL_MACHINE_KEY;
            let expanded = !self.collapsed_machines.contains(&machine.key);
            let show_all = self.expanded_machines.contains(&machine.key);
            let (visible, hidden) = visible_projects(
                &machine.projects,
                |project| pinned.contains(&project.pin_key()),
                show_all,
                RECENT_SHOWN_PER_MACHINE,
            );
            let (_, hidden_when_short) = visible_projects(
                &machine.projects,
                |project| pinned.contains(&project.pin_key()),
                false,
                RECENT_SHOWN_PER_MACHINE,
            );
            let options = configured.get(&machine.key);
            let status_slot = match options {
                Some(options) if !options.secondary_hosts.is_empty() => {
                    Some(self.render_route_badge(
                        machine_index,
                        options,
                        machine_status.get(&machine.key),
                        cx,
                    ))
                }
                _ => machine_status
                    .get(&machine.key)
                    .map(|(_, state)| connection_dot(*state)),
            };

            list = list.child(
                ListItem::new(SharedString::from(format!("fleet-machine-{machine_index}")))
                    .spacing(ListItemSpacing::Sparse)
                    .toggle(Some(expanded))
                    .on_toggle(cx.listener({
                        let key = machine.key.clone();
                        move |this, _, _, cx| this.toggle_machine(&key, cx)
                    }))
                    .on_click(cx.listener({
                        let key = machine.key.clone();
                        move |this, _, _, cx| this.toggle_machine(&key, cx)
                    }))
                    .start_slot(
                        Icon::new(if is_local {
                            IconName::Screen
                        } else {
                            IconName::Server
                        })
                        .size(IconSize::Small)
                        .color(Color::Muted),
                    )
                    .child(Label::new(machine.label.clone()))
                    .end_slot(
                        h_flex()
                            .gap_1()
                            .children(status_slot)
                            .when(!expanded, |row| {
                                row.child(
                                    Label::new(machine.projects.len().to_string())
                                        .size(LabelSize::Small)
                                        .color(Color::Muted),
                                )
                            }),
                    )
                    .tooltip(Tooltip::text(machine.key.clone())),
            );
            if !expanded {
                continue;
            }
            if machine.projects.is_empty() {
                list = list.child(
                    div().pl(px(38.)).py_0p5().child(
                        Label::new("No projects yet")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
                );
            }
            for (project_index, project) in visible.into_iter().enumerate() {
                let is_active = active.as_ref().is_some_and(|active| active.same(project));
                let status = threads.get(&project.pin_key()).copied().unwrap_or_default();
                let id =
                    SharedString::from(format!("fleet-project-{machine_index}-{project_index}"));
                list = list.child(self.render_project_row(
                    id,
                    project.clone(),
                    false,
                    is_active,
                    status,
                    now,
                    1,
                    cx,
                ));
            }
            if hidden_when_short > 0 {
                let label = if show_all {
                    "Show less".to_string()
                } else {
                    format!("Show {hidden} more")
                };
                list = list.child(
                    ListItem::new(SharedString::from(format!("fleet-more-{machine_index}")))
                        .spacing(ListItemSpacing::Sparse)
                        .indent_level(1)
                        .child(
                            Label::new(label)
                                .size(LabelSize::Small)
                                .color(Color::Accent),
                        )
                        .on_click(cx.listener({
                            let key = machine.key.clone();
                            move |this, _, _, cx| {
                                if !this.expanded_machines.remove(&key) {
                                    this.expanded_machines.insert(key.clone());
                                }
                                cx.notify();
                            }
                        })),
                );
            }
        }

        if !has_remote_machines {
            list = list.child(self.render_empty_state());
        }

        v_flex()
            .size_full()
            .child(header)
            .child(search)
            .child(list)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_project_row(
        &self,
        id: SharedString,
        project: FleetProject,
        show_machine: bool,
        is_active: bool,
        threads: ProjectThreads,
        now: DateTime<Utc>,
        indent: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pinned = cx.global::<PinnedProjects>().contains(&project);
        let status = threads.label().or_else(|| {
            project
                .opened_at
                .map(|opened_at| (short_age(opened_at, now), Color::Muted))
        });
        let panel = cx.weak_entity();
        let item = ListItem::new(id.clone())
            .spacing(ListItemSpacing::Sparse)
            .indent_level(indent)
            .toggle_state(is_active)
            .start_slot(
                Icon::new(if pinned {
                    IconName::Pin
                } else {
                    IconName::Folder
                })
                .size(IconSize::Small)
                .color(Color::Muted),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .gap_1p5()
                    .child(Label::new(project.name.clone()).truncate())
                    .when(show_machine, |row| {
                        row.child(
                            Label::new(project.machine_label.clone())
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .single_line(),
                        )
                    }),
            )
            .end_slot::<Label>(
                status.map(|(text, color)| Label::new(text).size(LabelSize::XSmall).color(color)),
            )
            .end_slot_on_hover(
                IconButton::new(
                    SharedString::from(format!("{id}-pin")),
                    if pinned {
                        IconName::Unpin
                    } else {
                        IconName::Pin
                    },
                )
                .icon_size(IconSize::XSmall)
                .icon_color(Color::Muted)
                .tooltip(Tooltip::text(if pinned {
                    "Unpin"
                } else {
                    "Pin to the top of its machine"
                }))
                .on_click({
                    let project = project.clone();
                    move |_, _, cx| toggle_pin(&project, cx)
                }),
            )
            .tooltip(Tooltip::text(project.description()))
            .on_hover(cx.listener({
                let project = project.clone();
                move |this, hovered: &bool, _, cx| this.hover_project(&project, *hovered, cx)
            }))
            .on_click(cx.listener({
                let project = project.clone();
                move |this, _, window, cx| this.open_project(&project, window, cx)
            }));

        right_click_menu(SharedString::from(format!("{id}-menu")))
            .trigger(move |_, _, _| item)
            .menu(move |window, cx| {
                let panel = panel.clone();
                let project = project.clone();
                ContextMenu::build(window, cx, move |menu, _, _| {
                    menu.entry("Open", None, {
                        let panel = panel.clone();
                        let project = project.clone();
                        move |window, cx| {
                            panel
                                .update(cx, |panel, cx| panel.open_project(&project, window, cx))
                                .log_err();
                        }
                    })
                    .entry(if pinned { "Unpin" } else { "Pin" }, None, {
                        let project = project.clone();
                        move |_, cx| toggle_pin(&project, cx)
                    })
                })
            })
            .into_any_element()
    }

    pub(crate) fn render_files_view(&self, window: &Window, cx: &App) -> AnyElement {
        let active = self
            .workspace
            .upgrade()
            .and_then(|workspace| FleetProject::from_workspace(workspace.read(cx), cx));
        let header = self.view_header(
            active
                .as_ref()
                .map_or_else(|| "Files".into(), |project| project.name.clone()),
            active.map(|project| project.machine_label),
        );
        let body = match self
            .file_tree
            .as_ref()
            .filter(|files| files.position(window, cx) == self.position)
        {
            Some(files) => div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(files.to_any())
                .into_any_element(),
            None => div()
                .px_3()
                .py_1()
                .child(
                    Label::new("Open a project to see its files")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// The open project's threads: what needs you first, then what's
    /// running, then the rest, newest first.
    pub(crate) fn render_threads_view(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let workspace = self.workspace.upgrade();
        let visible_thread = workspace.as_ref().and_then(|workspace| {
            let workspace = workspace.read(cx);
            workspace
                .panel::<AgentPanel>(cx)
                .and_then(|panel| panel.read(cx).visible_thread_id(workspace, cx))
        });
        let agent_store = workspace.as_ref().map(|workspace| {
            workspace
                .read(cx)
                .project()
                .read(cx)
                .agent_server_store()
                .clone()
        });
        let primaries = crate::primary_addresses(&crate::configured_machines(cx));
        let active_project = workspace.as_ref().and_then(|workspace| {
            FleetProject::from_workspace(workspace.read(cx), cx)
                .map(|project| project.on_primary(&primaries))
        });
        let mut threads = crate::fleet_threads(false, window, cx);
        let wanted = active_project.as_ref().map(FleetProject::pin_key);
        threads
            .retain(|thread| wanted.is_some() && thread_project_key(thread, &primaries) == wanted);
        let groups = group_threads(threads);
        let now = Utc::now();

        let header = self
            .view_header(
                "Threads".into(),
                active_project.as_ref().map(|project| {
                    SharedString::from(format!("{} · {}", project.name, project.machine_label))
                }),
            )
            .child(
                IconButton::new("fleet-new-thread", IconName::Plus)
                    .icon_size(IconSize::Small)
                    .icon_color(Color::Muted)
                    .tooltip(|_, cx| Tooltip::for_action("New Thread", &NewThread, cx))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(NewThread), cx)),
            );
        let mut list = v_flex()
            .id("fleet-threads-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb_2();
        let total = groups.needs_you.len() + groups.running.len() + groups.recent.len();
        if total == 0 {
            list = list.child(
                div().px_3().py_1().child(
                    Label::new(if active_project.is_some() {
                        "No threads in this project yet"
                    } else {
                        "Open a project to see its threads"
                    })
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
            );
        }
        let row = |list: gpui::Stateful<gpui::Div>, thread: FleetThread, cx: &mut Context<Self>| {
            let selected = visible_thread == Some(thread.metadata.thread_id);
            list.child(render_thread_row(
                thread,
                selected,
                agent_store.as_ref(),
                now,
                cx,
            ))
        };
        for (title, threads) in [("Needs you", groups.needs_you), ("Running", groups.running)] {
            if threads.is_empty() {
                continue;
            }
            list = list.child(section_title(format!("{title} · {}", threads.len())));
            for thread in threads {
                list = row(list, thread, cx);
            }
        }
        if !groups.recent.is_empty() {
            list = list.child(section_title("Recent".to_string()));
            let hidden = groups.recent.len().saturating_sub(RECENT_THREADS_SHOWN);
            let shown = if self.show_all_threads {
                groups.recent.len()
            } else {
                RECENT_THREADS_SHOWN
            };
            for thread in groups.recent.into_iter().take(shown) {
                list = row(list, thread, cx);
            }
            if hidden > 0 {
                let label = if self.show_all_threads {
                    "Show less".to_string()
                } else {
                    format!("Show {hidden} more")
                };
                list = list.child(
                    ListItem::new("fleet-threads-more")
                        .spacing(ListItemSpacing::Sparse)
                        .child(
                            Label::new(label)
                                .size(LabelSize::Small)
                                .color(Color::Accent),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_all_threads = !this.show_all_threads;
                            cx.notify();
                        })),
                );
            }
        }

        v_flex()
            .size_full()
            .child(header)
            .child(list)
            .into_any_element()
    }

    pub(crate) fn render_dispatch_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        v_flex()
            .id("fleet-dispatch-view")
            .size_full()
            .overflow_y_scroll()
            .py_1()
            .children(self.render_dispatch_section(window, cx))
            .into_any_element()
    }
}

/// Recent threads listed before "Show N more".
const RECENT_THREADS_SHOWN: usize = 15;

/// Threads split the way the Threads view lists them.
#[derive(Default)]
pub(crate) struct ThreadGroups {
    pub needs_you: Vec<FleetThread>,
    pub running: Vec<FleetThread>,
    /// Finished and idle threads, newest first.
    pub recent: Vec<FleetThread>,
}

pub(crate) fn group_threads(threads: Vec<FleetThread>) -> ThreadGroups {
    let mut groups = ThreadGroups::default();
    for thread in threads {
        match thread.activity {
            Some(ThreadActivity::WaitingForApproval) => groups.needs_you.push(thread),
            Some(ThreadActivity::Running) => groups.running.push(thread),
            Some(ThreadActivity::Unread) | None => groups.recent.push(thread),
        }
    }
    for group in [
        &mut groups.needs_you,
        &mut groups.running,
        &mut groups.recent,
    ] {
        group.sort_by_key(|thread| std::cmp::Reverse(thread.metadata.updated_at));
    }
    groups
}

/// The `FleetProject::pin_key` of the project a thread belongs to.
fn thread_project_key(
    thread: &FleetThread,
    primaries: &HashMap<String, SshConnectionOptions>,
) -> Option<String> {
    let machine_key = match &thread.metadata.remote_connection {
        None => LOCAL_MACHINE_KEY.to_string(),
        Some(RemoteConnectionOptions::Ssh(options)) => {
            let key = ssh_machine_key(options);
            primaries.get(&key).map(ssh_machine_key).unwrap_or(key)
        }
        Some(_) => return None,
    };
    Some(project_key(
        &machine_key,
        thread.metadata.folder_paths().ordered_paths(),
    ))
}

/// A thread as two lines: its title and age, then its agent, project,
/// machine and state.
fn render_thread_row(
    thread: FleetThread,
    selected: bool,
    agent_store: Option<&Entity<AgentServerStore>>,
    now: DateTime<Utc>,
    cx: &mut Context<FleetPanel>,
) -> AnyElement {
    let agent_id = thread.metadata.agent_id.clone();
    let agent_name = agent_store
        .and_then(|store| store.read(cx).agent_display_name(&agent_id))
        .unwrap_or_else(|| agent_id.0.clone());
    let agent_icon = match agent_store.and_then(|store| store.read(cx).agent_icon(&agent_id)) {
        Some(svg) => Icon::from_external_svg(svg),
        None => Icon::new(Agent::from(agent_id).icon().unwrap_or(IconName::ZedAgent)),
    };
    let state = thread.activity.map(|activity| match activity {
        ThreadActivity::WaitingForApproval => ("needs approval", Color::Error),
        ThreadActivity::Running => ("running", Color::Warning),
        ThreadActivity::Unread => ("done", Color::Success),
    });
    let title = thread.metadata.display_title();
    let tooltip = format!("{title} · {agent_name} · {}", thread.location);
    let id = SharedString::from(format!(
        "fleet-thread-{}",
        thread.metadata.thread_id.to_key_string()
    ));
    ListItem::new(id)
        .spacing(ListItemSpacing::Sparse)
        .toggle_state(selected)
        .start_slot(
            div()
                .relative()
                .child(agent_icon.size(IconSize::Small).color(Color::Muted))
                .when(thread.activity == Some(ThreadActivity::Unread), |icon| {
                    icon.child(
                        div()
                            .absolute()
                            .top(px(-2.))
                            .right(px(-3.))
                            .child(Indicator::dot().color(Color::Accent)),
                    )
                }),
        )
        .child(
            v_flex()
                .min_w_0()
                .w_full()
                .child(
                    h_flex()
                        .gap_1p5()
                        .child(div().flex_1().min_w_0().child(Label::new(title).truncate()))
                        .child(
                            Label::new(short_age(thread.metadata.updated_at, now))
                                .size(LabelSize::XSmall)
                                .color(Color::Muted),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .when_some(state, |row, (state, color)| {
                            row.child(Label::new(state).size(LabelSize::XSmall).color(color))
                        })
                        .when(thread.remote_control, |row| {
                            row.child(
                                Icon::new(IconName::Share)
                                    .size(IconSize::XSmall)
                                    .color(Color::Accent),
                            )
                        })
                        .child(
                            div().flex_1().min_w_0().child(
                                Label::new(format!("{agent_name} · {}", thread.location))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted)
                                    .truncate(),
                            ),
                        ),
                ),
        )
        .tooltip(Tooltip::text(tooltip))
        .on_click(move |_, window, cx| crate::open_fleet_thread(thread.clone(), window, cx))
        .into_any_element()
}

impl FleetProject {
    /// The same folders on the same machine.
    pub(crate) fn same(&self, other: &FleetProject) -> bool {
        self.machine_key == other.machine_key && self.paths == other.paths
    }
}

fn section_title(text: String) -> impl IntoElement {
    div()
        .px_3()
        .pt_2()
        .pb_0p5()
        .child(Label::new(text).size(LabelSize::XSmall).color(Color::Muted))
}

/// A dot for a machine with one address: connected, trying, or unreachable.
fn connection_dot(state: ConnectionState) -> AnyElement {
    let (color, tooltip) = match state {
        ConnectionState::Connected => (Color::Success, "Connected"),
        ConnectionState::Disconnected => (Color::Error, "Can't reach this machine"),
        _ => (Color::Muted, "Connecting"),
    };
    div()
        .id(SharedString::from(format!("fleet-dot-{tooltip}")))
        .px_1()
        .child(Indicator::dot().color(color))
        .tooltip(Tooltip::text(tooltip))
        .into_any_element()
}

/// Folds the pane when its open view was clicked again, and unfolds it when
/// it was folded. Runs after the click, when the panel can be read.
fn resize_for_selection(
    workspace: WeakEntity<Workspace>,
    reselected: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(workspace) = workspace.upgrade() else {
        return;
    };
    workspace.update(cx, |workspace, cx| {
        let Some(panel) = workspace.panel::<FleetPanel>(cx) else {
            return;
        };
        let position = panel.read(cx).position(window, cx);
        let Some(width) = workspace
            .dock_at_position(position)
            .read(cx)
            .stored_panel_size(&panel, window, cx)
        else {
            return;
        };
        let new_width = if width < FOLDED_BELOW {
            Some(panel.read(cx).unfolded_width.unwrap_or(UNFOLDED_WIDTH))
        } else if reselected {
            panel.update(cx, |panel, cx| {
                panel.unfolded_width = Some(width);
                panel.save_left_pane(cx);
            });
            Some(FOLDED_WIDTH)
        } else {
            None
        };
        if let Some(width) = new_width {
            workspace.set_panel_size_state::<FleetPanel>(
                PanelSizeState {
                    size: Some(width),
                    flex: None,
                },
                window,
                cx,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectLocation;
    use agent_ui::ThreadId;
    use agent_ui::thread_metadata_store::ThreadMetadata;
    use workspace::PathList;

    fn project(machine: &str, path: &str) -> FleetProject {
        let location = if machine == LOCAL_MACHINE_KEY {
            ProjectLocation::Local
        } else {
            ProjectLocation::Ssh(SshConnectionOptions {
                host: machine.into(),
                ..Default::default()
            })
        };
        FleetProject::new(location, PathList::new(&[path])).unwrap()
    }

    fn names(projects: &[&FleetProject]) -> Vec<String> {
        projects
            .iter()
            .map(|project| project.name.to_string())
            .collect()
    }

    #[test]
    fn machines_list_pinned_projects_then_a_few_recent_ones() {
        let projects = ["a", "b", "c", "d", "e", "f", "g"]
            .map(|name| project("gpu-06", &format!("/home/{name}")));
        let pinned = [projects[5].pin_key()].into_iter().collect::<HashSet<_>>();
        let is_pinned = |project: &FleetProject| pinned.contains(&project.pin_key());

        let (visible, hidden) = visible_projects(&projects, is_pinned, false, 4);
        assert_eq!(names(&visible), ["f", "a", "b", "c", "d"]);
        assert_eq!(hidden, 2);

        let (visible, hidden) = visible_projects(&projects, is_pinned, true, 4);
        assert_eq!(names(&visible), ["f", "a", "b", "c", "d", "e", "g"]);
        assert_eq!(hidden, 0);

        let (visible, hidden) = visible_projects(&projects[..3], |_| false, false, 4);
        assert_eq!(names(&visible), ["a", "b", "c"]);
        assert_eq!(hidden, 0);
    }

    #[test]
    fn pins_tell_machines_and_folders_apart() {
        assert_eq!(
            project("gpu-06", "/home/a").pin_key(),
            project("gpu-06", "/home/a").pin_key()
        );
        assert_ne!(
            project("gpu-06", "/home/a").pin_key(),
            project("gpu-07", "/home/a").pin_key()
        );
        assert_ne!(
            project("gpu-06", "/home/a").pin_key(),
            project("gpu-06", "/home/b").pin_key()
        );
    }

    fn thread(
        connection: Option<SshConnectionOptions>,
        path: &str,
        activity: Option<ThreadActivity>,
    ) -> FleetThread {
        FleetThread {
            metadata: ThreadMetadata {
                thread_id: ThreadId::new(),
                session_id: None,
                agent_id: project::AgentId::new("claude-acp"),
                title: Some("thread".into()),
                title_override: None,
                updated_at: Default::default(),
                created_at: None,
                interacted_at: None,
                worktree_paths: agent_ui::thread_metadata_store::WorktreePaths::from_folder_paths(
                    &PathList::new(&[path]),
                ),
                remote_connection: connection.map(RemoteConnectionOptions::Ssh),
                archived: false,
            },
            location: "".into(),
            activity,
            remote_control: false,
        }
    }

    #[test]
    fn projects_show_whether_their_threads_need_you() {
        let office = SshConnectionOptions {
            host: "10.0.0.6".into(),
            secondary_hosts: vec![remote::SshSecondaryHost {
                host: "gpu-06.ts.net".to_string(),
                port: None,
                label: Some("Tailscale".to_string()),
            }],
            ..Default::default()
        };
        let tailscale = SshConnectionOptions {
            host: "gpu-06.ts.net".into(),
            ..Default::default()
        };
        let primaries = crate::primary_addresses(std::slice::from_ref(&office));
        let threads = [
            thread(
                Some(office.clone()),
                "/home/fwi",
                Some(ThreadActivity::Running),
            ),
            thread(Some(tailscale), "/home/fwi", Some(ThreadActivity::Running)),
            thread(
                Some(office.clone()),
                "/home/io",
                Some(ThreadActivity::WaitingForApproval),
            ),
            thread(
                Some(office.clone()),
                "/home/io",
                Some(ThreadActivity::Running),
            ),
            thread(None, "/Users/me/notes", Some(ThreadActivity::Unread)),
            thread(None, "/Users/me/idle", None),
        ];
        let counts = threads_by_project(&threads, &primaries);
        let status = |machine: &str, path: &str| {
            counts
                .get(&project(machine, path).pin_key())
                .copied()
                .unwrap_or_default()
                .label()
                .map(|(text, _)| text)
        };
        assert_eq!(
            status("10.0.0.6", "/home/fwi").as_deref(),
            Some("2 running")
        );
        assert_eq!(status("10.0.0.6", "/home/io").as_deref(), Some("needs you"));
        assert_eq!(
            status(LOCAL_MACHINE_KEY, "/Users/me/notes").as_deref(),
            Some("done")
        );
        assert_eq!(status(LOCAL_MACHINE_KEY, "/Users/me/idle"), None);
        let io = project("10.0.0.6", "/home/io").pin_key();
        let fwi = project("10.0.0.6", "/home/fwi").pin_key();
        assert_eq!(approvals(&threads, Some(&io), &primaries), 1);
        assert_eq!(approvals(&threads, Some(&fwi), &primaries), 0);
        assert_eq!(approvals(&threads, None, &primaries), 0);
    }

    #[test]
    fn threads_list_what_needs_you_then_running_then_the_rest_newest_first() {
        let now = Utc::now();
        let at = |minutes_ago: i64, activity: Option<ThreadActivity>, title: &str| {
            let mut thread = thread(None, "/p", activity);
            thread.metadata.title = Some(title.to_string().into());
            thread.metadata.updated_at = now - chrono::Duration::minutes(minutes_ago);
            thread
        };
        let groups = group_threads(vec![
            at(50, None, "old idle"),
            at(5, Some(ThreadActivity::Running), "running"),
            at(30, Some(ThreadActivity::Unread), "done"),
            at(1, None, "new idle"),
            at(90, Some(ThreadActivity::WaitingForApproval), "approval"),
        ]);
        let titles = |threads: &[FleetThread]| {
            threads
                .iter()
                .map(|thread| thread.metadata.display_title().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(&groups.needs_you), ["approval"]);
        assert_eq!(titles(&groups.running), ["running"]);
        assert_eq!(titles(&groups.recent), ["new idle", "done", "old idle"]);
    }
}
