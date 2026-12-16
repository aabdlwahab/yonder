use std::sync::Arc;

use agent_client_protocol::v2::schema::SessionId;
use anyhow::{Context as _, Result, ensure};
use db::{
    query, sqlez::domain::Domain, sqlez::thread_safe_connection::ThreadSafeConnection,
    sqlez_macros::sql,
};
use gpui::{
    Action, Anchor, App, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Global,
    SharedString, Subscription, Task, TaskExt, WeakEntity, Window,
};
use picker::{Picker, PickerDelegate};
use serde::{Deserialize, Serialize};
use settings::Settings;
use theme_settings::ThemeSettings;
use ui::{
    ContextMenu, ContextMenuEntry, ListItem, ListItemSpacing, PopoverMenu, prelude::*,
    utils::WithRemSize,
};
use util::ResultExt as _;
use workspace::{
    ItemId, SerializableItem, Workspace, WorkspaceDb, WorkspaceId,
    item::{Item, ItemEvent, TabContentParams},
};

use crate::{
    Agent, AgentPanel, AgentThreadSource, ConversationView, ThreadId,
    thread_metadata_store::{ThreadMetadata, ThreadMetadataStore},
};

struct ConversationTabs;
impl Global for ConversationTabs {}

pub fn init(cx: &mut App) {
    cx.set_global(ConversationTabs);
    workspace::register_serializable_item::<ConversationTab>(cx);
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(open_recent_chats);
    })
    .detach();
}

pub(crate) fn enabled(cx: &App) -> bool {
    cx.has_global::<ConversationTabs>()
}

pub fn close_all(workspace: &Workspace, window: &mut Window, cx: &mut App) {
    for pane in workspace.panes() {
        let tabs = pane
            .read(cx)
            .items_of_type::<ConversationTab>()
            .map(|tab| tab.entity_id())
            .collect::<Vec<_>>();
        if !tabs.is_empty() {
            pane.update(cx, |pane, cx| {
                pane.close_items(window, cx, workspace::SaveIntent::Close, &|item_id| {
                    tabs.contains(&item_id)
                })
                .detach_and_log_err(cx);
            });
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct SavedConversationTab {
    pub thread_id: ThreadId,
    pub agent: Agent,
    pub session_id: Option<SessionId>,
}

impl SavedConversationTab {
    fn from_conversation(conversation: &ConversationView, cx: &App) -> Self {
        Self {
            thread_id: conversation.thread_id,
            agent: conversation.agent_key().clone(),
            session_id: conversation.root_session_id.clone().filter(|_| {
                conversation
                    .root_thread(cx)
                    .is_none_or(|thread| !thread.read(cx).is_draft_thread())
            }),
        }
    }
}

struct ExplanationManager {
    panel: WeakEntity<AgentPanel>,
    focus: FocusHandle,
    _panel_changes: Subscription,
}

impl ExplanationManager {
    fn open(panel: Entity<AgentPanel>, window: &mut Window, cx: &mut App) {
        let Some(workspace) = panel.read(cx).explanation_workspace() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            let existing = workspace.items_of_type::<Self>(cx).next();
            if let Some(tab) = existing {
                workspace.activate_item(&tab, true, true, window, cx);
                return;
            }
            let tab = cx.new(|cx| Self {
                panel: panel.downgrade(),
                focus: cx.focus_handle(),
                _panel_changes: cx.observe(&panel, |_, _, cx| cx.notify()),
            });
            workspace.add_item_to_active_pane(Box::new(tab), None, true, window, cx);
        });
    }
}

impl Focusable for ExplanationManager {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<ItemEvent> for ExplanationManager {}

impl Item for ExplanationManager {
    type Event = ItemEvent;

    fn tab_content_text(&self, _: usize, _: &App) -> SharedString {
        format!("شروحات {}", explain_ui::NAME).into()
    }

    fn tab_icon(&self, _: &Window, _: &App) -> Option<Icon> {
        Some(Icon::new(IconName::Mic).color(Color::Accent))
    }
}

impl Render for ExplanationManager {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .children(self.panel.upgrade().map(|panel| {
                panel.update(cx, |panel, cx| {
                    panel.render_explain_list(cx).into_any_element()
                })
            }))
    }
}

pub(crate) struct ConversationTab {
    saved: SavedConversationTab,
    conversation: Option<Entity<ConversationView>>,
    panel: WeakEntity<AgentPanel>,
    focus_handle: FocusHandle,
    panel_added_subscription: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl ConversationTab {
    pub(crate) fn thread_id(&self, _: &App) -> ThreadId {
        self.saved.thread_id
    }

    pub(crate) fn open(
        conversation: Entity<ConversationView>,
        workspace: WeakEntity<Workspace>,
        panel: WeakEntity<AgentPanel>,
        window: &Window,
        cx: &mut App,
    ) {
        window.defer(cx, move |window, cx| {
            let Some(workspace) = workspace.upgrade() else {
                return;
            };
            let Some(agent_panel) = panel.upgrade() else {
                return;
            };
            if !agent_settings::AgentSettings::get_global(cx).enabled(cx) {
                return;
            }
            let close_dock = AgentPanel::is_visible(&workspace, cx)
                && agent_panel.read(cx).active_conversation_view() == Some(&conversation);
            workspace.update(cx, |workspace, cx| {
                if close_dock {
                    workspace.close_panel::<AgentPanel>(window, cx);
                }
                if let Some(tab) = conversation.read(cx).editor_tab()
                    && workspace.activate_item(&tab, true, true, window, cx)
                {
                    return;
                }
                let saved = SavedConversationTab::from_conversation(conversation.read(cx), cx);
                let tab = cx.new(|cx| {
                    let mut tab = Self::new(saved, window, cx);
                    tab.attach(conversation, panel, window, cx);
                    tab
                });
                workspace.add_item_to_active_pane(Box::new(tab), None, true, window, cx);
            });
        });
    }

    fn new(saved: SavedConversationTab, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let mut subscriptions = vec![cx.on_focus_in(&focus_handle, window, |tab, window, cx| {
            tab.activate_in_panel(window, cx);
        })];
        if let Some(store) = ThreadMetadataStore::try_global(cx) {
            subscriptions.push(cx.observe(&store, |_, _, cx| cx.emit(ItemEvent::UpdateTab)));
        }
        Self {
            saved,
            conversation: None,
            panel: WeakEntity::new_invalid(),
            focus_handle,
            panel_added_subscription: None,
            _subscriptions: subscriptions,
        }
    }

    fn activate_in_panel(&self, window: &Window, cx: &mut App) {
        let Some(conversation) = self.conversation.clone() else {
            return;
        };
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            panel
                .update(cx, |panel, cx| {
                    panel.activate_conversation_tab(conversation, window, cx)
                })
                .log_err();
        });
    }

    fn attach(
        &mut self,
        conversation: Entity<ConversationView>,
        panel: WeakEntity<AgentPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel_added_subscription.take();
        self.panel = panel;
        self.conversation = Some(conversation.clone());
        self._subscriptions
            .push(cx.observe(&conversation, |_, _, cx| cx.emit(ItemEvent::UpdateTab)));
        if conversation
            .read(cx)
            .root_session_id
            .as_ref()
            .is_some_and(crate::explain_voice::is_explain)
        {
            self._subscriptions
                .push(
                    cx.observe_global::<crate::explain_voice::ExplainVoice>(|_, cx| {
                        cx.emit(ItemEvent::UpdateTab);
                    }),
                );
            self._subscriptions
                .push(cx.on_release_in(window, |tab, window, cx| {
                    if let Some(panel) = tab.panel.upgrade()
                        && let Some(view) = tab.conversation.take()
                        && view.read(cx).editor_tab().is_none()
                    {
                        panel.update(cx, |panel, cx| panel.close_explain_tab(view, window, cx));
                    }
                }));
        }
        let tab = cx.weak_entity();
        conversation.update(cx, |conversation, cx| {
            conversation.set_editor_tab(tab);
            cx.notify();
        });
        if self.focus_handle.is_focused(window) {
            conversation
                .read(cx)
                .activation_focus_handle(cx)
                .focus(window, cx);
            self.activate_in_panel(window, cx);
        }
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    fn restore_with_panel(
        &mut self,
        panel: Entity<AgentPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let conversation = panel.update(cx, |panel, cx| {
            panel.restore_editor_chat(&self.saved, window, cx)
        });
        self.attach(conversation, panel.downgrade(), window, cx);
    }

    fn new_chat_menu(&self) -> impl IntoElement {
        let panel = self.panel.clone();
        PopoverMenu::new("editor-new-agent-chat")
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new("editor-new-agent-chat-button", "New chat")
                    .label_size(LabelSize::Small),
            )
            .menu(move |window, cx| {
                let panel = panel.upgrade()?;
                let agents = panel.read(cx).chat_agents(cx);
                let panel = panel.downgrade();
                Some(ContextMenu::build(window, cx, move |menu, _, _| {
                    agents.into_iter().fold(menu, |menu, (agent, label)| {
                        let panel = panel.clone();
                        menu.item(ContextMenuEntry::new(label).handler(move |window, cx| {
                            panel
                                .update(cx, |panel, cx| {
                                    panel.new_chat_for_agent(agent.clone(), window, cx);
                                })
                                .log_err();
                        }))
                    })
                }))
            })
    }
}

impl EventEmitter<ItemEvent> for ConversationTab {}

impl Item for ConversationTab {
    type Event = ItemEvent;

    fn tab_content_text(&self, _detail: usize, cx: &App) -> SharedString {
        ThreadMetadataStore::try_global(cx)
            .and_then(|store| {
                store
                    .read(cx)
                    .entry(self.thread_id(cx))
                    .and_then(|entry| entry.title())
            })
            .or_else(|| {
                self.conversation
                    .as_ref()
                    .map(|conversation| conversation.read(cx).title(cx))
            })
            .unwrap_or_else(|| crate::DEFAULT_THREAD_TITLE.into())
    }

    fn tab_content(&self, params: TabContentParams, _: &Window, cx: &App) -> AnyElement {
        let title = self.tab_content_text(params.detail.unwrap_or_default(), cx);
        if let Some(view) = self.conversation.as_ref().map(|view| view.read(cx))
            && view
                .root_session_id
                .as_ref()
                .is_some_and(crate::explain_voice::is_explain)
        {
            return h_flex()
                .gap_1()
                .child(explain_ui::face(px(18.)))
                .child(
                    Label::new(AgentPanel::explain_title(view, cx))
                        .single_line()
                        .color(Color::Accent),
                )
                .when_some(AgentPanel::explain_voice_status(view, cx), |row, status| {
                    row.child(
                        Label::new(AgentPanel::explain_voice_label(status)).size(LabelSize::Small),
                    )
                })
                .into_any_element();
        }
        Label::new(title)
            .single_line()
            .color(params.text_color())
            .into_any_element()
    }

    fn tab_icon(&self, _: &Window, cx: &App) -> Option<Icon> {
        if self.conversation.as_ref().is_some_and(|view| {
            view.read(cx)
                .root_session_id
                .as_ref()
                .is_some_and(crate::explain_voice::is_explain)
        }) {
            return None;
        }
        Some(Icon::new(IconName::Sparkle).color(Color::Accent))
    }

    fn include_in_nav_history() -> bool {
        false
    }

    fn to_item_events(event: &ItemEvent, emit: &mut dyn FnMut(ItemEvent)) {
        if matches!(event, ItemEvent::UpdateTab) {
            emit(ItemEvent::UpdateTab);
        }
    }
}

impl SerializableItem for ConversationTab {
    fn serialized_item_kind() -> &'static str {
        "ConversationTab"
    }

    fn cleanup(
        workspace_id: WorkspaceId,
        alive_items: Vec<ItemId>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        workspace::delete_unloaded_items(
            alive_items,
            workspace_id,
            "conversation_tabs",
            &ConversationTabsDb::global(cx),
            cx,
        )
    }

    fn deserialize(
        _: Entity<project::Project>,
        workspace: WeakEntity<Workspace>,
        workspace_id: WorkspaceId,
        item_id: ItemId,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Entity<Self>>> {
        let db = ConversationTabsDb::global(cx);
        let metadata = ThreadMetadataStore::try_global(cx);
        let reload = metadata.as_ref().map(|store| store.read(cx).reload_task());
        window.spawn(cx, async move |cx| {
            let data = cx
                .background_spawn(async move { db.load(item_id, workspace_id) })
                .await?
                .context("No saved conversation for this tab")?;
            let saved: SavedConversationTab = serde_json::from_str(&data)?;
            if let Some(reload) = reload {
                reload.await;
            }
            cx.update(|window, cx| {
                ensure!(
                    !metadata
                        .as_ref()
                        .and_then(|store| store.read(cx).entry(saved.thread_id))
                        .is_some_and(|entry| entry.archived),
                    "The saved conversation is archived",
                );
                let workspace = workspace.upgrade().context("The workspace was closed")?;
                let panel = workspace.read(cx).panel::<AgentPanel>(cx);
                Ok(cx.new(|cx| {
                    let mut tab = Self::new(saved, window, cx);
                    if let Some(panel) = panel {
                        tab.restore_with_panel(panel, window, cx);
                    } else {
                        // Workspace items can restore before the dock has loaded its agent panel.
                        tab.panel_added_subscription = Some(cx.subscribe_in(
                            &workspace,
                            window,
                            |tab, _, event: &workspace::Event, window, cx| {
                                if let workspace::Event::PanelAdded(view) = event
                                    && let Ok(panel) = view.clone().downcast::<AgentPanel>()
                                {
                                    tab.restore_with_panel(panel, window, cx);
                                }
                            },
                        ));
                    }
                    tab
                }))
            })?
        })
    }

    fn serialize(
        &mut self,
        workspace: &mut Workspace,
        item_id: ItemId,
        _: bool,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        let workspace_id = workspace.database_id()?;
        let db = ConversationTabsDb::global(cx);
        let saved = self
            .conversation
            .as_ref()
            .map(|view| SavedConversationTab::from_conversation(view.read(cx), cx));
        let data = serde_json::to_string(saved.as_ref().unwrap_or(&self.saved));
        Some(cx.background_spawn(async move { db.save(item_id, workspace_id, data?).await }))
    }

    fn should_serialize(&self, event: &Self::Event) -> bool {
        matches!(event, ItemEvent::UpdateTab)
    }
}

struct ConversationTabsDb(ThreadSafeConnection);

impl Domain for ConversationTabsDb {
    const NAME: &str = stringify!(ConversationTabsDb);
    const MIGRATIONS: &[&str] = &[sql!(
        CREATE TABLE conversation_tabs (
            workspace_id INTEGER NOT NULL,
            item_id INTEGER NOT NULL,
            data TEXT NOT NULL,
            PRIMARY KEY(workspace_id, item_id),
            FOREIGN KEY(workspace_id) REFERENCES workspaces(workspace_id) ON DELETE CASCADE
        ) STRICT;
    )];
}

db::static_connection!(ConversationTabsDb, [WorkspaceDb]);

impl ConversationTabsDb {
    query! {
        pub async fn save(item_id: ItemId, workspace_id: WorkspaceId, data: String) -> Result<()> {
            INSERT OR REPLACE INTO conversation_tabs (item_id, workspace_id, data) VALUES (?, ?, ?)
        }
    }

    query! {
        pub fn load(item_id: ItemId, workspace_id: WorkspaceId) -> Result<Option<String>> {
            SELECT data FROM conversation_tabs WHERE item_id = ? AND workspace_id = ?
        }
    }
}

impl Focusable for ConversationTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.conversation.as_ref().map_or_else(
            || self.focus_handle.clone(),
            |conversation| conversation.read(cx).activation_focus_handle(cx),
        )
    }
}

impl Render for ConversationTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let agents_enabled = agent_settings::AgentSettings::get_global(cx).enabled(cx);
        let Some(conversation) = self.conversation.as_ref() else {
            let label = if agents_enabled {
                "Restoring chat…"
            } else {
                "Agents are disabled in settings."
            };
            return v_flex()
                .size_full()
                .track_focus(&self.focus_handle)
                .items_center()
                .justify_center()
                .child(Label::new(label).color(Color::Muted))
                .into_any_element();
        };
        let conversation_view = conversation.read(cx);
        let thread_title = conversation_view
            .active_thread()
            .map(|thread| thread.read(cx).title_editor.clone());
        let agent_icon = conversation_view
            .agent_key()
            .icon()
            .unwrap_or(IconName::ZedAgent);
        let agent_name = conversation_view.editor_agent_name(cx);
        let font_settings = ThemeSettings::get_global(cx);

        WithRemSize::new(font_settings.agent_ui_font_size(cx))
            .size_full()
            .font_family(font_settings.agent_ui_font_family().clone())
            .child(
                v_flex()
                    .size_full()
                    .track_focus(&self.focus_handle)
                    .bg(cx.theme().colors().editor_background)
                    .when(agents_enabled, |this| {
                        this.child(
                            h_flex()
                                .flex_none()
                                .px_4()
                                .py_2()
                                .gap_2()
                                .border_b_1()
                                .border_color(cx.theme().colors().border_variant)
                                .child(
                                    Icon::new(agent_icon)
                                        .size(IconSize::Small)
                                        .color(Color::Accent),
                                )
                                .child(
                                    Label::new(agent_name)
                                        .size(LabelSize::Small)
                                        .color(Color::Muted),
                                )
                                .child(div().flex_1().min_w_0().map(|this| match thread_title {
                                    Some(title) => this.child(title),
                                    None => this.child(Label::new(self.tab_content_text(0, cx))),
                                }))
                                .child(
                                    h_flex()
                                        .id("open-explanation-manager")
                                        .debug_selector(|| "open-explanation-manager".into())
                                        .flex_none()
                                        .gap_1()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(cx.theme().colors().element_background)
                                        .hover(|style| style.bg(cx.theme().colors().element_hover))
                                        .cursor_pointer()
                                        .child(explain_ui::face(px(18.)))
                                        .child(
                                            Label::new(explain_ui::NAME)
                                                .size(LabelSize::Small)
                                                .color(Color::Accent),
                                        )
                                        .on_click({
                                            let panel = self.panel.clone();
                                            move |_, window, cx| {
                                                if let Some(panel) = panel.upgrade() {
                                                    window.defer(cx, move |window, cx| {
                                                        ExplanationManager::open(panel, window, cx);
                                                    });
                                                }
                                            }
                                        }),
                                )
                                .child(self.new_chat_menu())
                                .child(
                                    Button::new("split-chat-editor", "Split right")
                                        .label_size(LabelSize::Small)
                                        .on_click(|_, window, cx| {
                                            window.dispatch_action(
                                                workspace::pane::SplitRight {
                                                    mode: workspace::pane::SplitMode::EmptyPane,
                                                }
                                                .boxed_clone(),
                                                cx,
                                            );
                                        }),
                                ),
                        )
                        .child(div().min_h_0().flex_1().child(conversation.clone()))
                    })
                    .when(!agents_enabled, |this| {
                        this.items_center().justify_center().child(
                            Label::new("Agents are disabled in settings.").color(Color::Muted),
                        )
                    }),
            )
            .into_any_element()
    }
}

struct RecentChats {
    workspace: WeakEntity<Workspace>,
    threads: Vec<ThreadMetadata>,
    matches: Vec<usize>,
    selected: usize,
}

fn open_recent_chats(
    workspace: &mut Workspace,
    _: &zed_actions::agent::RecentChats,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if workspace.panel::<AgentPanel>(cx).is_none() {
        return;
    }
    let Some(store) = ThreadMetadataStore::try_global(cx) else {
        return;
    };
    let project = workspace.project().read(cx);
    let paths = project.default_path_list(cx);
    let connection = project.remote_connection_options(cx);
    let mut threads = store
        .read(cx)
        .entries_for_path(&paths, connection)
        .filter(|entry| !entry.is_draft() || entry.has_saved_draft_prompt(cx))
        .cloned()
        .collect::<Vec<_>>();
    threads.sort_by_key(|thread| std::cmp::Reverse(thread.updated_at));
    let matches = (0..threads.len()).collect();
    let delegate = RecentChats {
        workspace: cx.weak_entity(),
        threads,
        matches,
        selected: 0,
    };
    workspace.toggle_modal(window, cx, |window, cx| {
        Picker::uniform_list(delegate, window, cx)
    });
}

impl PickerDelegate for RecentChats {
    type ListItem = ListItem;

    fn name() -> &'static str {
        "recent-chats"
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, index: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = index;
    }

    fn placeholder_text(&self, _: &mut Window, _: &mut App) -> Arc<str> {
        "Find a recent chat in this project…".into()
    }

    fn no_matches_text(&self, _: &mut Window, _: &mut App) -> Option<SharedString> {
        Some("No matching recent chats in this project.".into())
    }

    fn update_matches(
        &mut self,
        query: String,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let query = query.trim().to_lowercase();
        self.matches = self
            .threads
            .iter()
            .enumerate()
            .filter(|(_, thread)| {
                thread.display_title().to_lowercase().contains(&query)
                    || thread.agent_id.0.to_lowercase().contains(&query)
            })
            .map(|(index, _)| index)
            .collect();
        self.selected = 0;
        Task::ready(())
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(thread) = self
            .matches
            .get(self.selected)
            .and_then(|index| self.threads.get(*index))
            .cloned()
        else {
            return;
        };
        let workspace = self.workspace.clone();
        cx.emit(DismissEvent);
        window.defer(cx, move |window, cx| {
            let Some(panel) = workspace
                .read_with(cx, |workspace, cx| workspace.panel::<AgentPanel>(cx))
                .ok()
                .flatten()
            else {
                return;
            };
            let title = thread.title();
            let paths = thread.folder_paths().clone();
            panel.update(cx, |panel, cx| {
                panel.load_agent_thread(
                    Agent::from(thread.agent_id),
                    thread.thread_id,
                    Some(paths),
                    title,
                    true,
                    AgentThreadSource::AgentPanel,
                    window,
                    cx,
                );
            });
        });
    }

    fn dismissed(&mut self, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        cx.emit(DismissEvent);
    }

    fn render_match(
        &self,
        index: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<ListItem> {
        let thread = self.threads.get(*self.matches.get(index)?)?;
        Some(
            ListItem::new(index)
                .inset(true)
                .spacing(ListItemSpacing::Sparse)
                .toggle_state(selected)
                .start_slot(Icon::new(IconName::Sparkle).color(Color::Accent))
                .child(Label::new(thread.display_title()).single_line())
                .end_slot(
                    Label::new(Agent::from(thread.agent_id.clone()).label())
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                ),
        )
    }
}
