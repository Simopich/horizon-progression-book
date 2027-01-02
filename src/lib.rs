//! Dynamic FTB Quests-style Progression & Prestige Book mod for Horizon (`MIT`, pure `horizon-mod-api`).
//!
//! Version `0.2.0` upgrades:
//! - Dynamic chapters (up to 64) & quests (up to 512) loaded from `config/progression_book-quests.toml`.
//! - 512-bit progression bitsets in player NBT, network snapshots, and multiplayer `teams.toml`.
//! - Scrollable chapter sidebar & pannable node-graph canvas with segment clipping.
//! - `AnyItem` (OR), `AllItems` (AND), and `CompletedQuests` (meta) goals.
//! - Expanded 12-perk Prestige Shop (2 pages: 6 permanent toggles + 6 repeatable bundles).

pub mod config;
pub mod state;
pub mod teams;
pub mod ui;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use mod_api::{
    ActiveEffect, ClientHost, Command, CommandArgumentValue, ConfigPath, DrawContext, Flow,
    HandlerThread, Hooks, Host, HostSide, IPayloadContext, IPayloadHandler, Identifier,
    InteractionResult, Item, ItemCraftedEvent, ItemPart, ItemPickedUpPostEvent, ItemStack,
    ItemsEvent,
    MenuButtonClickEvent, MenuPart, MenuReplace, MenuScreenClickEvent, MenuScreenDrawEvent,
    MenuScreenEvent, MenuScreenTooltipEvent, PayloadBytes, PayloadDeclaration, PayloadDirection,
    PayloadHandleError, PayloadId, PayloadProtocol, PlayerLoggedInEvent, PlayerRef,
    PlayerRespawnedEvent, Rarity, RegisterCommandsEvent, Registrar, RegistrationContext,
    RunModCommandEvent, Screen, ScreenMouseButtonPressedPreEvent,
    ScreenMouseButtonReleasedPreEvent, ScreenMouseDraggedPreEvent, ScreenMouseScrolledPreEvent,
    ScreenRenderPostEvent, ScreenWidget, ScreenWidgetClickEvent, ScreenWidgetsEvent, ServerHost,
    Text, TooltipEvent, UseItemEvent,
};

use config::{
    BOOK_ITEM_ID, ItemAmount, MENU_ID, NodeShape, PERKS, PerkKind, QUEST_CONFIG_PATH, QuestBook,
    QuestGoal, VIEW_PERKS, VIEW_TEAMS,
};
use state::{
    ClaimSummary, GuiSnapshot, NO_QUEST_SELECTED, PerkAction, PlayerProgress, QuestStatus,
};
use teams::{TEAMS_DATA_PATH, TeamStore};
use ui::{
    BTN_CHAPTER_BASE, BTN_CLAIM_ALL, BTN_CLAIM_QUEST_BASE, BTN_CLOSE_MODAL, BTN_PAN_DOWN,
    BTN_PAN_LEFT, BTN_PAN_RESET, BTN_PAN_RIGHT, BTN_PAN_UP, BTN_PERK_BASE, BTN_PERKS_PAGE_NEXT,
    BTN_PERKS_PAGE_PREV, BTN_REFRESH, BTN_SELECT_QUEST_BASE, BTN_SIDEBAR_DOWN, BTN_SIDEBAR_UP,
    BTN_TASK_ITEM_BASE, BTN_TEAM_JOIN_INVITE_BASE, BTN_TEAM_LEAVE, BTN_TOGGLE_SIDEBAR,
    BTN_VIEW_PERKS, BTN_VIEW_TEAMS,
    CLAIM_ALL_RECT, CLAIM_BTN_RECT, CLAIM_MODAL_OK_RECT, CLAIM_MODAL_RECT, COL_BG, COL_BLUE,
    COL_BORDER, COL_BORDER_BRIGHT, COL_CANVAS, COL_CANVAS_DOT, COL_CARD, COL_CYAN, COL_EMERALD,
    COL_GOLD, COL_HEADER, COL_INSPECTOR, COL_OUTER_SHADOW, COL_RED, COL_SIDEBAR, COL_TEXT,
    COL_TEXT_DIM, COL_TEXT_MUTED, DRAG_THRESHOLD_PX, HEADER_H, INSP_H, INSP_W, INSP_X, INSP_Y,
    MODAL_MAX_ITEMS, NODE_SIZE, PAN_MAX, PAN_MIN, PAN_STEP, PANEL_H, PANEL_W, PERK_NEXT_RECT,
    PERK_PREV_RECT, PERKS_PER_PAGE, REFRESH_RECT, SIDEBAR_SCROLL_DN, SIDEBAR_SCROLL_UP,
    SIDEBAR_VISIBLE_CHAPTERS, TEAM_INVITE_ROW_H, TEAM_INVITE_START_Y, TEAM_LEAVE_BTN,
    WHEEL_PAN_STEP, canvas_rect, canvas_viewport_rect, clip_segment_to_canvas, content_area_w,
    content_area_x, draw_box, draw_diamond, draw_line, hit_test, is_node_visible,
    is_point_in_canvas, modal_item_rect, node_center, node_rect, pan_button_rects, perk_btn_rect,
    perk_rect, point_in, sidebar_chapter_rect, sidebar_perks_rect, sidebar_teams_rect,
    sidebar_toggle_rect, sidebar_width, team_invite_join_rect, wrap_text,
};

const ACTION_PAYLOAD_CHANNEL: &str = "progression_book:action";
const INV_QUEST_WIDGET_ID: &str = "progression_book:open_quests";
const ACTION_OPEN_BOOK: u8 = 1;
const ACTION_PAN_TO: u8 = 2;

fn action_payload_id() -> PayloadId {
    PayloadId(ACTION_PAYLOAD_CHANNEL.to_owned())
}

fn is_player_inventory_screen(id: &str, menu: Option<&str>) -> bool {
    menu.is_none() && (id == "inventory" || id == "creative")
}

fn is_book_menu_screen(id: &str, menu: Option<&str>) -> bool {
    id == "inventory" && menu == Some(MENU_ID)
}

fn inv_button_rect(screen_rect: [f32; 4]) -> [f32; 4] {
    [screen_rect[0] + 4.0, (screen_rect[1] - 22.0).max(2.0), 20.0, 20.0]
}

#[derive(Default)]
struct ClientCanvasState {
    pressing: bool,
    dragging: bool,
    drag_start_mouse: [f32; 2],
    drag_start_pan: (i16, i16),
    /// Pending client-side pan offset preview (for silky 60fps drag/wheel before server sync).
    preview_pan: Option<(f32, f32)>,
    /// Server-reported pan values when `preview_pan` was set, to know when sync completes.
    preview_base_server_pan: (i16, i16),
}

static CLIENT_CANVAS: OnceLock<Mutex<ClientCanvasState>> = OnceLock::new();

fn client_canvas() -> &'static Mutex<ClientCanvasState> {
    CLIENT_CANVAS.get_or_init(|| Mutex::new(ClientCanvasState::default()))
}

fn current_effective_pan(server_pan_x: i16, server_pan_y: i16) -> (f32, f32) {
    if let Ok(mut st) = client_canvas().lock()
        && let Some(preview) = st.preview_pan
    {
        if !st.dragging && (server_pan_x, server_pan_y) != st.preview_base_server_pan {
            st.preview_pan = None;
            return (f32::from(server_pan_x), f32::from(server_pan_y));
        }
        return preview;
    }
    (f32::from(server_pan_x), f32::from(server_pan_y))
}

fn clear_client_canvas_state() {
    if let Ok(mut st) = client_canvas().lock() {
        *st = ClientCanvasState::default();
    }
}

fn send_pan_action(host: &dyn ClientHost, pan_x: i16, pan_y: i16) {
    let mut bytes = Vec::with_capacity(5);
    bytes.push(ACTION_PAN_TO);
    bytes.extend_from_slice(&pan_x.to_le_bytes());
    bytes.extend_from_slice(&pan_y.to_le_bytes());
    let _ = host.queue_payload_to_server(&action_payload_id(), PayloadBytes(bytes));
}

struct ActionPayloadHandler;

impl IPayloadHandler for ActionPayloadHandler {
    fn handle(
        &self,
        payload: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        let Ok(player) = context.player() else {
            return Ok(());
        };
        let Ok(server) = context.server_host() else {
            return Ok(());
        };
        let data = payload.0;
        let Some(&opcode) = data.first() else {
            return Ok(());
        };
        match opcode {
            ACTION_OPEN_BOOK => {
                let book = load_book(server);
                open_book_menu(server, player, &book, None, None);
            }
            ACTION_PAN_TO if data.len() >= 5 => {
                let pan_x = i16::from_le_bytes([data[1], data[2]]).clamp(PAN_MIN, PAN_MAX);
                let pan_y = i16::from_le_bytes([data[3], data[4]]).clamp(PAN_MIN, PAN_MAX);
                let book = load_book(server);
                let mut progress = load_progress(server, player);
                progress.pan_x = pan_x;
                progress.pan_y = pan_y;
                open_book_menu(server, player, &book, Some(progress), None);
            }
            _ => {}
        }
        Ok(())
    }
}

fn format_config_error(err: &mod_api::ConfigFileError) -> String {
    match err {
        mod_api::ConfigFileError::NotFound => "file not found".to_owned(),
        mod_api::ConfigFileError::TooLarge => "file exceeds engine size limit".to_owned(),
        mod_api::ConfigFileError::Io(msg) => format!("I/O error: {msg}"),
        other => format!("{other:?}"),
    }
}

fn load_book(host: &dyn Host) -> QuestBook {
    let config_err = match ConfigPath::new(QUEST_CONFIG_PATH) {
        Ok(path) => match host.config_files().read(&path) {
            Ok(bytes) => match std::str::from_utf8(&bytes) {
                Ok(src) => return QuestBook::from_toml(src),
                Err(_) => return QuestBook::error_book(format!(
                    "config/{QUEST_CONFIG_PATH}: invalid UTF-8"
                )),
            },
            Err(err) => format_config_error(&err),
        },
        Err(err) => format_config_error(&err),
    };

    let data_err = match ConfigPath::new("quests.toml") {
        Ok(path) => match host.data_files().read(&path) {
            Ok(bytes) => match std::str::from_utf8(&bytes) {
                Ok(src) => return QuestBook::from_toml(src),
                Err(_) => return QuestBook::error_book(
                    "horizon-mod-data/progression_book/quests.toml: invalid UTF-8",
                ),
            },
            Err(err) => format_config_error(&err),
        },
        Err(err) => format_config_error(&err),
    };

    QuestBook::error_book(format!(
        "No custom quest book could be loaded.\nconfig/{QUEST_CONFIG_PATH}: {config_err}\nhorizon-mod-data/progression_book/quests.toml: {data_err}\nFix the file path or size and click Refresh."
    ))
}

fn load_teams(host: &dyn ServerHost) -> TeamStore {
    let Ok(path) = ConfigPath::new(TEAMS_DATA_PATH) else {
        return TeamStore::default();
    };
    let Ok(bytes) = host.world_data_files().read(&path) else {
        return TeamStore::default();
    };
    let Ok(src) = std::str::from_utf8(&bytes) else {
        return TeamStore::default();
    };
    TeamStore::from_toml(src)
}

fn save_teams(host: &dyn ServerHost, store: &TeamStore) {
    let Ok(path) = ConfigPath::new(TEAMS_DATA_PATH) else {
        return;
    };
    let _ = host.world_data_files().write(&path, store.to_toml().as_bytes());
}

fn player_display_name(host: &dyn ServerHost, player: PlayerRef) -> String {
    player
        .name(host)
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| format!("Player_{:04x}", player.uuid() & 0xFFFF))
}

fn notify_teammates(
    host: &mut dyn ServerHost,
    store: &TeamStore,
    team_name: &str,
    except_uuid: u128,
    message: &str,
) {
    let Some(team) = store.find_by_name(team_name) else {
        return;
    };
    let mates: Vec<u128> = team
        .members
        .iter()
        .map(|m| m.uuid)
        .filter(|&u| u != except_uuid)
        .collect();
    for uuid in mates {
        if let Some(mate) = host.player(uuid) {
            let _ = mate.tell(host, Text::literal(message.to_owned()));
        }
    }
}

fn load_progress(host: &dyn Host, player: PlayerRef) -> PlayerProgress {
    player
        .persistent_data(host)
        .map(|root| PlayerProgress::from_root_nbt(&root))
        .unwrap_or_default()
}

fn save_progress(host: &mut dyn ServerHost, player: PlayerRef, progress: &PlayerProgress) {
    let mut root = player.persistent_data(host).unwrap_or_default();
    progress.write_to_root_nbt(&mut root);
    let _ = player.set_persistent_data(host, root);
}

fn count_inventory_items(host: &dyn Host, player: PlayerRef) -> BTreeMap<String, u32> {
    let mut counts = BTreeMap::new();
    if let Some(stacks) = player.inventory(host) {
        for stack in stacks {
            let count = stack.count();
            if count == 0 {
                continue;
            }
            let id = stack.item().id(host);
            let entry = counts.entry(id).or_insert(0u32);
            *entry = (*entry).saturating_add(count);
        }
    }
    counts
}

fn scan_player_progress(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    book: &QuestBook,
) -> (PlayerProgress, Vec<(u16, u8)>, u32) {
    let mut progress = load_progress(host, player);
    let mut store = load_teams(host);
    let uuid = player.uuid();
    let team_name = store.team_of(uuid).map(|t| t.name.clone());

    if let Some(team) = store.team_of(uuid) {
        team.apply_to_progress(&mut progress);
    }

    let counts = count_inventory_items(host, player);
    let (newly_unlocked, percents) =
        progress.evaluate_with(book, |id| counts.get(id).copied().unwrap_or(0));

    if newly_unlocked > 0 {
        save_progress(host, player, &progress);
        if let Some(ref tname) = team_name {
            if let Some(team) = store.find_by_name_mut(tname) {
                team.sync_from_progress(&progress);
            }
            save_teams(host, &store);
            let who = player_display_name(host, player);
            notify_teammates(
                host,
                &store,
                tname,
                uuid,
                &format!(
                    "[Quests] {who} unlocked {newly_unlocked} new quest(s) for team '{tname}'!"
                ),
            );
        }
        let _ = player.tell(
            host,
            Text::literal(format!(
                "[Quests] Unlocked {newly_unlocked} new quest(s)! Open your book to claim rewards."
            )),
        );
    } else if team_name.is_some() {
        save_progress(host, player, &progress);
    }

    (progress, percents, newly_unlocked)
}

fn sync_team_after_mutation(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    progress: &PlayerProgress,
) -> (TeamStore, Option<String>) {
    save_progress(host, player, progress);
    let mut store = load_teams(host);
    let uuid = player.uuid();
    let team_name = store.team_of(uuid).map(|t| t.name.clone());
    if let Some(ref tname) = team_name {
        if let Some(team) = store.find_by_name_mut(tname) {
            team.sync_from_progress(progress);
        }
        save_teams(host, &store);
    }
    (store, team_name)
}

fn give_items(host: &mut dyn ServerHost, player: PlayerRef, items: &[ItemAmount]) {
    for reward in items {
        let Ok(ident) = Identifier::parse(&reward.item_id) else {
            continue;
        };
        let Some(key) = host.item_key(&ident) else {
            continue;
        };
        let mut remaining = reward.count;
        while remaining > 0 {
            let chunk = remaining.min(64);
            remaining -= chunk;
            if let Some(stack) = ItemStack::new(key, chunk) {
                let _ = player.give_stack(host, stack);
            }
        }
    }
}

fn give_static_items(host: &mut dyn ServerHost, player: PlayerRef, items: &[(&str, u32)]) {
    for &(id, count) in items {
        let Ok(ident) = Identifier::parse(id) else {
            continue;
        };
        let Some(key) = host.item_key(&ident) else {
            continue;
        };
        let mut remaining = count;
        while remaining > 0 {
            let chunk = remaining.min(64);
            remaining -= chunk;
            if let Some(stack) = ItemStack::new(key, chunk) {
                let _ = player.give_stack(host, stack);
            }
        }
    }
}

fn apply_effect_state(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    effect_id: &str,
    amplifier: i32,
    enabled: bool,
) {
    if effect_id == "horizon:flight" {
        if !matches!(
            player.game_mode(host),
            Some(mod_api::GameMode::Creative | mod_api::GameMode::Spectator)
        ) && let Some(mut ab) = player.abilities(host)
        {
            ab.may_fly = enabled;
            if !enabled {
                ab.flying = false;
            }
            let _ = player.set_abilities(host, ab);
        }
        return;
    }
    let Some(key) = host.effect_key(effect_id) else {
        return;
    };
    let Some(living) = host.living(player.entity()) else {
        return;
    };
    if enabled {
        let effect = ActiveEffect::new(key, -1, amplifier, true, false, true);
        let _ = living.add_effect(host, &effect);
    } else {
        let _ = living.remove_effect(host, key);
    }
}

fn sync_all_toggle_perks(host: &mut dyn ServerHost, player: PlayerRef, progress: &PlayerProgress) {
    for perk in &PERKS {
        if let PerkKind::ToggleEffect {
            bit,
            effect_id,
            amplifier,
        } = perk.kind
            && progress.has_perk_unlocked(bit)
        {
            apply_effect_state(
                host,
                player,
                effect_id,
                amplifier,
                progress.is_perk_active(bit),
            );
        }
    }
}

fn ensure_valid_selection(progress: &mut PlayerProgress, book: &QuestBook) {
    if progress.current_view != VIEW_PERKS
        && progress.current_view != VIEW_TEAMS
        && book.chapter_by_id(progress.current_view).is_none()
    {
        progress.current_view = book.first_chapter_id();
    }
    if progress.current_view != VIEW_PERKS && progress.current_view != VIEW_TEAMS {
        let valid = book
            .quest_by_id(progress.selected_quest)
            .is_some_and(|q| q.chapter == progress.current_view);
        if !valid {
            progress.selected_quest = book
                .first_quest_in_chapter(progress.current_view)
                .unwrap_or(NO_QUEST_SELECTED);
        }
    }
}

fn open_book_menu(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    book: &QuestBook,
    progress_override: Option<PlayerProgress>,
    claim_summary: Option<ClaimSummary>,
) {
    let (mut progress, percents, _) = scan_player_progress(host, player, book);
    if let Some(p) = progress_override {
        progress.current_view = p.current_view;
        progress.selected_quest = p.selected_quest;
        progress.sidebar_scroll = p.sidebar_scroll;
        progress.pan_x = p.pan_x;
        progress.pan_y = p.pan_y;
        progress.perks_page = p.perks_page;
        progress.sidebar_collapsed = p.sidebar_collapsed;
    }
    ensure_valid_selection(&mut progress, book);
    save_progress(host, player, &progress);

    let selected_percent = percents
        .iter()
        .find(|(id, _)| *id == progress.selected_quest)
        .map(|(_, p)| *p)
        .unwrap_or(0);

    let store = load_teams(host);
    let uuid = player.uuid();
    let (team_name, team_members) = match store.team_of(uuid) {
        Some(t) => (t.name.clone(), t.member_names()),
        None => (String::new(), Vec::new()),
    };
    let pending_invites = store.pending_invites_for(uuid);

    let snapshot = GuiSnapshot {
        progress,
        selected_percent,
        team_name,
        team_members,
        pending_invites,
        claim_summary,
    };

    let Some(menu_key) = host.menu_keys().into_iter().find(|k| k.id(host) == MENU_ID) else {
        return;
    };
    let _ = player.open_mod_menu(
        host,
        menu_key,
        Text::literal(book.title.clone()),
        snapshot.encode(),
        None,
        MenuReplace::InPlace,
    );
}

fn handle_claim(host: &mut dyn ServerHost, player: PlayerRef, book: &QuestBook, quest_id: u16) {
    let (mut progress, _, _) = scan_player_progress(host, player, book);
    let Some(spec) = book.quest_by_id(quest_id) else {
        return;
    };
    if let Some(points) = progress.claim(book, quest_id) {
        let (store, team_name) = sync_team_after_mutation(host, player, &progress);
        give_items(host, player, &spec.rewards);
        let _ = player.tell(
            host,
            Text::literal(format!(
                "[Quests] Claimed '{}' (+{} PP). Total: {} PP",
                spec.title, points, progress.prestige_points
            )),
        );
        if let Some(tname) = team_name {
            let who = player_display_name(host, player);
            notify_teammates(
                host,
                &store,
                &tname,
                player.uuid(),
                &format!(
                    "[Quests] {who} claimed '{}' for team '{tname}' (+{} PP -> {} PP).",
                    spec.title, points, progress.prestige_points
                ),
            );
        }
    }
    progress.selected_quest = quest_id;
    open_book_menu(host, player, book, Some(progress), None);
}

fn handle_claim_all(host: &mut dyn ServerHost, player: PlayerRef, book: &QuestBook) {
    let (mut progress, _, _) = scan_player_progress(host, player, book);
    let summary = progress.claim_all(book);
    if summary.quests_claimed == 0 {
        let _ = player.tell(
            host,
            Text::literal("[Quests] No completed unclaimed quests to claim right now."),
        );
        open_book_menu(host, player, book, Some(progress), None);
        return;
    }

    let (store, team_name) = sync_team_after_mutation(host, player, &progress);
    let aggregated: Vec<ItemAmount> = summary
        .items
        .iter()
        .map(|(item_id, count)| ItemAmount {
            item_id: item_id.clone(),
            count: *count,
        })
        .collect();
    give_items(host, player, &aggregated);

    let _ = player.tell(
        host,
        Text::literal(format!(
            "[Quests] Claimed {} quest(s) across all chapters (+{} PP). Total: {} PP",
            summary.quests_claimed, summary.total_pp, progress.prestige_points
        )),
    );
    if let Some(tname) = team_name {
        let who = player_display_name(host, player);
        notify_teammates(
            host,
            &store,
            &tname,
            player.uuid(),
            &format!(
                "[Quests] {who} claimed {} quest(s) for team '{tname}' (+{} PP -> {} PP).",
                summary.quests_claimed, summary.total_pp, progress.prestige_points
            ),
        );
    }
    open_book_menu(host, player, book, Some(progress), Some(summary));
}

fn handle_perk_click(host: &mut dyn ServerHost, player: PlayerRef, book: &QuestBook, perk_index: u8) {
    let (mut progress, _, _) = scan_player_progress(host, player, book);
    match progress.activate_perk(perk_index) {
        Ok(PerkAction::Toggle {
            name,
            effect_id,
            amplifier,
            enabled,
            purchased,
        }) => {
            let _ = sync_team_after_mutation(host, player, &progress);
            apply_effect_state(host, player, effect_id, amplifier, enabled);
            let verb = if purchased {
                "Unlocked & enabled"
            } else if enabled {
                "Enabled"
            } else {
                "Disabled"
            };
            let _ = player.tell(
                host,
                Text::literal(format!(
                    "[Prestige] {verb} {name}. Balance: {} PP",
                    progress.prestige_points
                )),
            );
        }
        Ok(PerkAction::Bundle { name, items }) => {
            let _ = sync_team_after_mutation(host, player, &progress);
            give_static_items(host, player, items);
            let _ = player.tell(
                host,
                Text::literal(format!(
                    "[Prestige] Purchased {name}! Balance: {} PP",
                    progress.prestige_points
                )),
            );
        }
        Err(reason) => {
            let _ = player.tell(host, Text::literal(format!("[Prestige] {reason}")));
        }
    }
    progress.current_view = VIEW_PERKS;
    open_book_menu(host, player, book, Some(progress), None);
}

fn handle_team_leave(host: &mut dyn ServerHost, player: PlayerRef) {
    let mut store = load_teams(host);
    let uuid = player.uuid();
    let mut progress = load_progress(host, player);
    if let Some(team) = store.team_of(uuid) {
        team.apply_to_progress(&mut progress);
    }
    match store.leave_team(uuid) {
        Ok((name, disbanded)) => {
            save_teams(host, &store);
            save_progress(host, player, &progress);
            let suffix = if disbanded { " (team disbanded)" } else { "" };
            let _ = player.tell(
                host,
                Text::literal(format!("[Teams] Left team '{name}'{suffix}.")),
            );
        }
        Err(err) => {
            let _ = player.tell(host, Text::literal(format!("[Teams] {err}")));
        }
    }
}

fn handle_team_join(host: &mut dyn ServerHost, player: PlayerRef, team_name: &str) {
    let mut store = load_teams(host);
    let uuid = player.uuid();
    let who = player_display_name(host, player);
    let mut progress = load_progress(host, player);
    match store.join_team(uuid, &who, team_name, &progress) {
        Ok(canonical) => {
            if let Some(team) = store.find_by_name(&canonical) {
                team.apply_to_progress(&mut progress);
            }
            save_teams(host, &store);
            save_progress(host, player, &progress);
            let _ = player.tell(
                host,
                Text::literal(format!(
                    "[Teams] Joined team '{canonical}'! Quests & Prestige Points are synced."
                )),
            );
            notify_teammates(
                host,
                &store,
                &canonical,
                uuid,
                &format!("[Teams] {who} joined your team '{canonical}'!"),
            );
        }
        Err(err) => {
            let _ = player.tell(host, Text::literal(format!("[Teams] {err}")));
        }
    }
}

const MAX_TASK_CHIPS: usize = 5;

fn task_chip_rect(slot: usize) -> [f32; 4] {
    [INSP_X + 7.0 + (slot as f32) * 22.0, INSP_Y + 91.0, 20.0, 20.0]
}

/// Returns `(item_id, required_count, is_or_choice)` for up to `MAX_TASK_CHIPS` required items.
fn goal_item_chips(goal: &QuestGoal) -> Vec<(String, u32, bool)> {
    match goal {
        QuestGoal::AnyItem { items, count } => items
            .iter()
            .take(MAX_TASK_CHIPS)
            .map(|id| (id.clone(), *count, true))
            .collect(),
        QuestGoal::AllItems { items } => items
            .iter()
            .take(MAX_TASK_CHIPS)
            .map(|ia| (ia.item_id.clone(), ia.count, false))
            .collect(),
        QuestGoal::CompletedQuests { .. } => Vec::new(),
    }
}

fn pretty_item_name(item_id: &str) -> String {
    let raw = item_id.split_once(':').map_or(item_id, |(_, path)| path);
    raw.split('_')
        .filter(|s| !s.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn draw_item_icon(draw: &mut dyn DrawContext, host: &dyn ClientHost, item_id: &str, at: [f32; 2]) {
    if let Ok(ident) = Identifier::parse(item_id)
        && let Some(key) = host.item_key(&ident)
    {
        let _ = draw.item(key, at, 16.0);
    }
}

fn draw_status_badge(status: QuestStatus) -> (u32, u32, &'static str, u32) {
    match status {
        QuestStatus::Locked => (0xFF2B_3240, 0xFF1A_1E27, "LOCKED", COL_TEXT_DIM),
        QuestStatus::Available => (COL_BLUE, 0xFF21_2938, "AVAILABLE", COL_BLUE),
        QuestStatus::ReadyToClaim => (COL_GOLD, 0xFF33_2813, "READY", COL_GOLD),
        QuestStatus::Completed => (COL_EMERALD, 0xFF14_2B22, "DONE", COL_EMERALD),
    }
}

pub struct GuideBookItem;

#[mod_api::horizon_part]
impl ItemPart for GuideBookItem {
    fn use_item(
        &self,
        host: HostSide<'_>,
        event: &mut UseItemEvent<'_>,
    ) -> Option<InteractionResult> {
        match host {
            HostSide::Server(server) => {
                if let Some(player) = server.player(event.player) {
                    let book = load_book(server);
                    open_book_menu(server, player, &book, None, None);
                    return Some(InteractionResult::Success);
                }
                Some(InteractionResult::Pass)
            }
            HostSide::Client(_) => Some(InteractionResult::Success),
        }
    }

    fn tooltip(&self, _host: &dyn ClientHost, event: &mut TooltipEvent<'_>) {
        event.lines.push((
            Text::literal("Right-click to open FTB-style Quests, Teams & Prestige."),
            0xFF8C_96A8,
        ));
    }
}

pub struct ProgressionMenu;

#[mod_api::horizon_part]
impl MenuPart for ProgressionMenu {
    fn menu_screen(
        &self,
        _host: &dyn ClientHost,
        _event: &mut MenuScreenEvent<'_>,
    ) -> Option<Screen> {
        Some(Screen {
            width: PANEL_W,
            height: PANEL_H,
            slots: vec![Some([-10000.0, -10000.0])],
            inventory_x: -10000.0,
            inventory_y: -10000.0,
            own_labels: true,
            own_background: true,
            recipe_book: None,
            recipe_book_toggle: None,
        })
    }

    fn menu_screen_draw(&self, host: &dyn ClientHost, event: &mut MenuScreenDrawEvent<'_>) {
        let [ox, oy] = event.origin;
        let book = load_book(host);
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        let progress = &snap.progress;
        let view = progress.current_view;
        let collapsed = progress.sidebar_collapsed;
        let sb_w = sidebar_width(collapsed);
        let (eff_pan_x, eff_pan_y) = current_effective_pan(progress.pan_x, progress.pan_y);

        let cursor = host.cursor();
        let mouse = [cursor[0] - ox, cursor[1] - oy];
        let modal_open = snap.claim_summary.is_some();

        // Outer slate-charcoal shell
        draw_box(
            event.draw,
            [ox - 1.0, oy - 1.0, PANEL_W + 2.0, PANEL_H + 2.0],
            COL_OUTER_SHADOW,
            COL_OUTER_SHADOW,
        );
        draw_box(event.draw, [ox, oy, PANEL_W, PANEL_H], COL_BORDER, COL_BG);

        // Top Header Bar
        event.draw.fill([ox + 1.0, oy + 1.0, PANEL_W - 2.0, HEADER_H - 1.0], COL_HEADER);
        event.draw.fill([ox + 1.0, oy + HEADER_H, PANEL_W - 2.0, 1.0], COL_BORDER);

        draw_item_icon(event.draw, host, BOOK_ITEM_ID, [ox + 6.0, oy + 4.0]);
        let title_short: String = book.title.chars().take(18).collect();
        event.draw.text(&title_short, [ox + 25.0, oy + 8.0], COL_TEXT, true);

        let team_chip = if snap.team_name.is_empty() {
            "Solo".to_owned()
        } else {
            let short: String = snap.team_name.chars().take(9).collect();
            format!("T:{short}")
        };
        event.draw.text(
            &team_chip,
            [ox + 136.0, oy + 8.0],
            if snap.team_name.is_empty() {
                COL_TEXT_DIM
            } else {
                COL_CYAN
            },
            false,
        );

        let pp_text = format!("{} PP", progress.prestige_points);
        event.draw.text(&pp_text, [ox + 200.0, oy + 8.0], COL_GOLD, true);

        let total_done = progress.claimed_count();
        let total_quests = book.total_quests().max(1);
        let pct_label = format!("{total_done}/{}", book.total_quests());
        event.draw.text(&pct_label, [ox + 241.0, oy + 8.0], COL_EMERALD, false);
        let bar_x = ox + 274.0;
        let bar_y = oy + 10.0;
        let bar_w = 34.0;
        draw_box(event.draw, [bar_x, bar_y, bar_w, 5.0], COL_BORDER, 0xFF10_141C);
        let fill_w =
            ((total_done as f32 / total_quests as f32) * (bar_w - 2.0)).clamp(0.0, bar_w - 2.0);
        if fill_w > 0.0 {
            event.draw.fill([bar_x + 1.0, bar_y + 1.0, fill_w, 3.0], COL_EMERALD);
        }

        // Claim All button (across ALL chapters)
        let ready_total = progress.ready_count();
        let [ax, ay, aw, ah] = CLAIM_ALL_RECT;
        let claim_all_hover = !modal_open && point_in(CLAIM_ALL_RECT, mouse);
        let claim_all_label = if ready_total > 0 {
            format!("Claim All ({ready_total})")
        } else {
            "Claim All".to_owned()
        };
        let (ca_border, ca_bg, ca_fg) = if ready_total > 0 {
            (
                if claim_all_hover { 0xFFFF_F3B0 } else { COL_GOLD },
                if claim_all_hover { 0xFFB0_7D10 } else { 0xFF7A_5608 },
                0xFFFF_FFFF,
            )
        } else {
            (
                if claim_all_hover { COL_BORDER_BRIGHT } else { COL_BORDER },
                COL_CARD,
                COL_TEXT_DIM,
            )
        };
        draw_box(event.draw, [ox + ax, oy + ay, aw, ah], ca_border, ca_bg);
        let ca_text_w = event.draw.text_width(&claim_all_label);
        let ca_tx = ox + ax + ((aw - ca_text_w) * 0.5).max(2.0);
        event
            .draw
            .text(&claim_all_label, [ca_tx, oy + ay + 3.0], ca_fg, ready_total > 0);

        // Scan button
        let [rx, ry, rw, rh] = REFRESH_RECT;
        let scan_hover = !modal_open && point_in(REFRESH_RECT, mouse);
        draw_box(
            event.draw,
            [ox + rx, oy + ry, rw, rh],
            if scan_hover { COL_CYAN } else { COL_BORDER_BRIGHT },
            if scan_hover { 0xFF22_3347 } else { COL_CARD },
        );
        let scan_w = event.draw.text_width("Scan");
        event.draw.text(
            "Scan",
            [ox + rx + ((rw - scan_w) * 0.5).max(2.0), oy + ry + 3.0],
            COL_TEXT,
            false,
        );

        // Left Scrollable Vertical Chapter Sidebar (collapsible)
        event.draw.fill(
            [ox + 1.0, oy + HEADER_H + 1.0, sb_w - 1.0, PANEL_H - HEADER_H - 2.0],
            COL_SIDEBAR,
        );
        event.draw.fill(
            [ox + sb_w, oy + HEADER_H + 1.0, 1.0, PANEL_H - HEADER_H - 2.0],
            COL_BORDER,
        );

        // Collapse / Expand toggle button
        let t_rect = sidebar_toggle_rect(collapsed);
        let t_hover = !modal_open && point_in(t_rect, mouse);
        draw_box(
            event.draw,
            [ox + t_rect[0], oy + t_rect[1], t_rect[2], t_rect[3]],
            if t_hover { COL_CYAN } else { COL_BORDER_BRIGHT },
            if t_hover { 0xFF22_3347 } else { COL_CARD },
        );
        let t_glyph = if collapsed { ">" } else { "<" };
        let tg_w = event.draw.text_width(t_glyph);
        event.draw.text(
            t_glyph,
            [
                ox + t_rect[0] + ((t_rect[2] - tg_w) * 0.5).max(1.0),
                oy + t_rect[1] + ((t_rect[3] - 8.0) * 0.5).max(1.0),
            ],
            if t_hover { COL_CYAN } else { COL_TEXT },
            false,
        );

        if !collapsed {
            let ordered = book.ordered_chapters();
            let sb_title = if ordered.len() > SIDEBAR_VISIBLE_CHAPTERS {
                "TABS"
            } else {
                "CHAPTERS"
            };
            event.draw.text(sb_title, [ox + 7.0, oy + 27.0], COL_TEXT_DIM, false);

            let max_scroll = ordered.len().saturating_sub(SIDEBAR_VISIBLE_CHAPTERS);
            let scroll = (progress.sidebar_scroll as usize).min(max_scroll);

            if ordered.len() > SIDEBAR_VISIBLE_CHAPTERS {
                let [ux, uy, uw, uh] = SIDEBAR_SCROLL_UP;
                draw_box(
                    event.draw,
                    [ox + ux, oy + uy, uw, uh],
                    if !modal_open && point_in(SIDEBAR_SCROLL_UP, mouse) {
                        COL_CYAN
                    } else {
                        COL_BORDER_BRIGHT
                    },
                    if scroll > 0 { COL_CARD } else { 0xFF13_171F },
                );
                event.draw.text(
                    "^",
                    [ox + ux + 4.0, oy + uy + 1.0],
                    if scroll > 0 { COL_TEXT } else { COL_TEXT_DIM },
                    false,
                );

                let [dx, dy, dw, dh] = SIDEBAR_SCROLL_DN;
                draw_box(
                    event.draw,
                    [ox + dx, oy + dy, dw, dh],
                    if !modal_open && point_in(SIDEBAR_SCROLL_DN, mouse) {
                        COL_CYAN
                    } else {
                        COL_BORDER_BRIGHT
                    },
                    if scroll < max_scroll { COL_CARD } else { 0xFF13_171F },
                );
                event.draw.text(
                    "v",
                    [ox + dx + 4.0, oy + dy + 1.0],
                    if scroll < max_scroll { COL_TEXT } else { COL_TEXT_DIM },
                    false,
                );
            }

            for (slot, ch) in ordered
                .iter()
                .skip(scroll)
                .take(SIDEBAR_VISIBLE_CHAPTERS)
                .enumerate()
            {
                let rect = sidebar_chapter_rect(slot);
                let active = view == ch.id;
                let hovered = !modal_open && point_in(rect, mouse);
                let bg = if active {
                    0xFF23_2B3A
                } else if hovered {
                    0xFF1D_2330
                } else {
                    COL_SIDEBAR
                };
                let border = if active { ch.accent_argb } else { COL_BORDER };
                draw_box(event.draw, [ox + rect[0], oy + rect[1], rect[2], rect[3]], border, bg);
                event.draw.fill(
                    [ox + rect[0] + 1.0, oy + rect[1] + 1.0, 3.0, rect[3] - 2.0],
                    ch.accent_argb,
                );

                draw_item_icon(
                    event.draw,
                    host,
                    &ch.icon_item,
                    [ox + rect[0] + 6.0, oy + rect[1] + 6.0],
                );

                let done = progress.chapter_completed_count(&book, ch.id);
                let total = book.chapter_quests(ch.id).len() as u32;
                let ready = progress.chapter_ready_count(&book, ch.id);
                event.draw.text(
                    &ch.short_tab,
                    [ox + rect[0] + 24.0, oy + rect[1] + 5.0],
                    if active { COL_TEXT } else { COL_TEXT_MUTED },
                    active,
                );
                let prog_txt = format!("{done}/{total}");
                event.draw.text(
                    &prog_txt,
                    [ox + rect[0] + 24.0, oy + rect[1] + 16.0],
                    COL_TEXT_DIM,
                    false,
                );

                let px = ox + rect[0] + 49.0;
                let py = oy + rect[1] + 19.0;
                let pw = 36.0;
                event.draw.fill([px, py, pw, 3.0], 0xFF10_141C);
                let fw = ((done as f32 / total.max(1) as f32) * pw).clamp(0.0, pw);
                if fw > 0.0 {
                    event.draw.fill([px, py, fw, 3.0], ch.accent_argb);
                }

                if ready > 0 {
                    event.draw.fill(
                        [ox + rect[0] + rect[2] - 11.0, oy + rect[1] + 3.0, 8.0, 9.0],
                        COL_GOLD,
                    );
                    event.draw.text(
                        "!",
                        [ox + rect[0] + rect[2] - 8.0, oy + rect[1] + 3.0],
                        0xFF14_1820,
                        true,
                    );
                }
            }

            if ordered.len() > SIDEBAR_VISIBLE_CHAPTERS {
                let ind = format!(
                    "{}-{}/{}",
                    scroll + 1,
                    (scroll + SIDEBAR_VISIBLE_CHAPTERS).min(ordered.len()),
                    ordered.len()
                );
                event.draw.text(&ind, [ox + 32.0, oy + 163.0], COL_TEXT_DIM, false);
            }

            event
                .draw
                .fill([ox + 8.0, oy + 172.0, sb_w - 16.0, 1.0], COL_BORDER);
        } else {
            // Subtle vertical divider and ready indicator dot on collapsed rail
            if ready_total > 0 {
                event.draw.fill([ox + 7.0, oy + 52.0, 8.0, 9.0], COL_GOLD);
                event.draw.text("!", [ox + 10.0, oy + 52.0], 0xFF14_1820, true);
            }
            event
                .draw
                .fill([ox + 4.0, oy + 172.0, sb_w - 8.0, 1.0], COL_BORDER);
        }

        // Prestige button (full or icon-only when collapsed)
        let pr = sidebar_perks_rect(collapsed);
        let pr_active = view == VIEW_PERKS;
        draw_box(
            event.draw,
            [ox + pr[0], oy + pr[1], pr[2], pr[3]],
            if pr_active {
                COL_GOLD
            } else if !modal_open && point_in(pr, mouse) {
                COL_BORDER_BRIGHT
            } else {
                COL_BORDER
            },
            if pr_active { 0xFF33_2813 } else { COL_CARD },
        );
        if collapsed {
            draw_item_icon(
                event.draw,
                host,
                "minecraft:nether_star",
                [ox + pr[0] + 1.0, oy + pr[1] + 3.0],
            );
        } else {
            draw_item_icon(
                event.draw,
                host,
                "minecraft:nether_star",
                [ox + pr[0] + 5.0, oy + pr[1] + 3.0],
            );
            event.draw.text(
                "Prestige",
                [ox + pr[0] + 24.0, oy + pr[1] + 7.0],
                if pr_active { COL_GOLD } else { COL_TEXT },
                pr_active,
            );
        }

        // Teams button (full or icon-only when collapsed)
        let tr = sidebar_teams_rect(collapsed);
        let tr_active = view == VIEW_TEAMS;
        draw_box(
            event.draw,
            [ox + tr[0], oy + tr[1], tr[2], tr[3]],
            if tr_active {
                COL_CYAN
            } else if !modal_open && point_in(tr, mouse) {
                COL_BORDER_BRIGHT
            } else {
                COL_BORDER
            },
            if tr_active { 0xFF16_2C3A } else { COL_CARD },
        );
        if collapsed {
            draw_item_icon(
                event.draw,
                host,
                "minecraft:white_banner",
                [ox + tr[0] + 1.0, oy + tr[1] + 3.0],
            );
        } else {
            draw_item_icon(
                event.draw,
                host,
                "minecraft:white_banner",
                [ox + tr[0] + 5.0, oy + tr[1] + 3.0],
            );
            event.draw.text(
                "Teams",
                [ox + tr[0] + 24.0, oy + tr[1] + 7.0],
                if tr_active { COL_CYAN } else { COL_TEXT },
                tr_active,
            );
            if !snap.pending_invites.is_empty() {
                event
                    .draw
                    .fill([ox + tr[0] + tr[2] - 11.0, oy + tr[1] + 6.0, 8.0, 9.0], COL_CYAN);
                event.draw.text(
                    "!",
                    [ox + tr[0] + tr[2] - 8.0, oy + tr[1] + 6.0],
                    0xFF14_1820,
                    true,
                );
            }
        }

        // Main view
        if view == VIEW_PERKS {
            draw_perks_view(event.draw, host, ox, oy, &snap, mouse, collapsed);
        } else if view == VIEW_TEAMS {
            draw_teams_view(event.draw, ox, oy, &book, &snap, mouse, collapsed);
        } else if let Some(err) = &book.load_error {
            draw_error_view(event.draw, ox, oy, sb_w, err);
        } else {
            draw_quest_graph_view(
                event.draw,
                host,
                [ox, oy],
                view,
                &book,
                &snap,
                mouse,
                (eff_pan_x, eff_pan_y),
            );
        }

        let footer = if book.load_error.is_some() && view != VIEW_PERKS && view != VIEW_TEAMS {
            "Custom quest book missing or invalid — click Refresh after fixing."
        } else {
            match view {
                VIEW_PERKS => "Toggle perks persist across deaths & logins. Use < > for page 1/2.",
                VIEW_TEAMS => "Use /qteam (or /pbteam) to create, invite, join, or inspect teams.",
                _ => "Drag or scroll canvas to pan. Amber '!' = ready to claim.",
            }
        };
        event
            .draw
            .text(footer, [ox + sb_w + 6.0, oy + PANEL_H - 12.0], COL_TEXT_DIM, false);

        // Claim All rewards summary modal overlay
        if let Some(summary) = &snap.claim_summary {
            draw_claim_modal(event.draw, host, [ox, oy], summary, mouse);
        }
    }

    fn menu_screen_click(
        &self,
        host: &dyn ClientHost,
        event: &mut MenuScreenClickEvent<'_>,
    ) -> Option<i32> {
        let book = load_book(host);
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        let pan = current_effective_pan(snap.progress.pan_x, snap.progress.pan_y);
        if snap.progress.current_view != VIEW_PERKS
            && snap.progress.current_view != VIEW_TEAMS
            && snap.claim_summary.is_none()
            && let Some(spec) = book.quest_by_id(snap.progress.selected_quest)
        {
            for (slot, _) in goal_item_chips(&spec.goal).into_iter().enumerate() {
                if point_in(task_chip_rect(slot), event.at) {
                    return Some(BTN_TASK_ITEM_BASE + slot as i32);
                }
            }
        }
        hit_test(&snap, &book, event.at, Some(pan))
    }

    fn menu_screen_tooltip(&self, host: &dyn ClientHost, event: &mut MenuScreenTooltipEvent<'_>) {
        let book = load_book(host);
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        let view = snap.progress.current_view;
        let collapsed = snap.progress.sidebar_collapsed;

        if let Some(summary) = &snap.claim_summary {
            for (slot, (item_id, qty)) in summary.items.iter().take(MODAL_MAX_ITEMS).enumerate() {
                if point_in(modal_item_rect(slot), event.at) {
                    event.lines.push(pretty_item_name(item_id));
                    event.lines.push(item_id.clone());
                    event.lines.push(format!("Received: x{qty}"));
                    return;
                }
            }
            return;
        }

        if point_in(CLAIM_ALL_RECT, event.at) {
            let ready = snap.progress.ready_count();
            if ready > 0 {
                event
                    .lines
                    .push(format!("Claim all {ready} ready quest(s) across all chapters"));
            } else {
                event
                    .lines
                    .push("No completed unclaimed quests right now".to_owned());
            }
            return;
        }
        if point_in(REFRESH_RECT, event.at) {
            event
                .lines
                .push("Scan inventory for completed quests".to_owned());
            return;
        }
        if point_in(sidebar_toggle_rect(collapsed), event.at) {
            event.lines.push(if collapsed {
                "Expand chapter sidebar".to_owned()
            } else {
                "Collapse chapter sidebar".to_owned()
            });
            return;
        }
        if collapsed && point_in(sidebar_perks_rect(true), event.at) {
            event.lines.push("Prestige Perks".to_owned());
            return;
        }
        if collapsed && point_in(sidebar_teams_rect(true), event.at) {
            event.lines.push("Teams".to_owned());
            return;
        }
        if view == VIEW_PERKS {
            let start = (snap.progress.perks_page as usize) * PERKS_PER_PAGE;
            for (slot, perk) in PERKS.iter().skip(start).take(PERKS_PER_PAGE).enumerate() {
                if point_in(perk_rect(slot, collapsed), event.at) {
                    event.lines.push(perk.name.to_owned());
                    event.lines.push(perk.summary.to_owned());
                    event.lines.push(format!("Cost: {} PP", perk.cost));
                    return;
                }
            }
            return;
        }
        if view != VIEW_TEAMS {
            if let Some(spec) = book.quest_by_id(snap.progress.selected_quest) {
                for (slot, (item_id, count, is_or)) in
                    goal_item_chips(&spec.goal).into_iter().enumerate()
                {
                    if point_in(task_chip_rect(slot), event.at) {
                        event.lines.push(pretty_item_name(&item_id));
                        event.lines.push(item_id);
                        event.lines.push(if is_or {
                            format!("Need: x{count} (any option)")
                        } else {
                            format!("Need: x{count} (required)")
                        });
                        event
                            .lines
                            .push("JEI: [R] Recipe  [U] Uses  [A] Pin".to_owned());
                        return;
                    }
                }
            }
            let (pan_x, pan_y) = current_effective_pan(snap.progress.pan_x, snap.progress.pan_y);
            if is_point_in_canvas(event.at, collapsed) {
                for quest in book.chapter_quests(view) {
                    let rect = node_rect(quest, pan_x, pan_y, collapsed);
                    if is_node_visible(rect, collapsed) && point_in(rect, event.at) {
                        let status = snap.progress.quest_status(&book, quest.id);
                        let tag = draw_status_badge(status).2;
                        event.lines.push(format!("{} [{}]", quest.title, tag));
                        event.lines.push(format!("Task: {}", quest.task_label));
                        event.lines.push(format!(
                            "Reward: {} (+{} PP)",
                            quest.reward_hint, quest.prestige_points
                        ));
                        return;
                    }
                }
            }
        }
    }

    fn menu_button_click(
        &self,
        host: &mut dyn ServerHost,
        event: &mut MenuButtonClickEvent<'_>,
    ) {
        let Some(player) = host.player(event.context.player) else {
            return;
        };
        let book = load_book(host);
        let mut progress = load_progress(host, player);
        let id = event.context.id;

        if id == BTN_REFRESH {
            let (_, _, newly) = scan_player_progress(host, player, &book);
            if newly == 0 {
                let _ = player.tell(
                    host,
                    Text::literal("[Quests] Inventory scanned — no new quests yet."),
                );
            }
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_CLAIM_ALL {
            handle_claim_all(host, player, &book);
        } else if id == BTN_CLOSE_MODAL {
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_TOGGLE_SIDEBAR {
            progress.sidebar_collapsed = !progress.sidebar_collapsed;
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_VIEW_PERKS {
            progress.current_view = VIEW_PERKS;
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_VIEW_TEAMS {
            progress.current_view = VIEW_TEAMS;
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_SIDEBAR_UP {
            progress.sidebar_scroll = progress.sidebar_scroll.saturating_sub(1);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_SIDEBAR_DOWN {
            let max_scroll = book.chapters.len().saturating_sub(SIDEBAR_VISIBLE_CHAPTERS) as u16;
            progress.sidebar_scroll = (progress.sidebar_scroll + 1).min(max_scroll);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_PAN_LEFT {
            progress.pan_x = (progress.pan_x + PAN_STEP).clamp(PAN_MIN, PAN_MAX);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_PAN_RIGHT {
            progress.pan_x = (progress.pan_x - PAN_STEP).clamp(PAN_MIN, PAN_MAX);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_PAN_UP {
            progress.pan_y = (progress.pan_y + PAN_STEP).clamp(PAN_MIN, PAN_MAX);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_PAN_DOWN {
            progress.pan_y = (progress.pan_y - PAN_STEP).clamp(PAN_MIN, PAN_MAX);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_PAN_RESET {
            progress.pan_x = 0;
            progress.pan_y = 0;
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_PERKS_PAGE_PREV {
            progress.perks_page = progress.perks_page.saturating_sub(1);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if id == BTN_PERKS_PAGE_NEXT {
            let max_page = ((PERKS.len().saturating_sub(1)) / PERKS_PER_PAGE) as u8;
            progress.perks_page = (progress.perks_page + 1).min(max_page);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if (BTN_CHAPTER_BASE..BTN_CHAPTER_BASE + 64).contains(&id) {
            let ch_id = (id - BTN_CHAPTER_BASE) as u16;
            progress.current_view = ch_id;
            progress.pan_x = 0;
            progress.pan_y = 0;
            progress.selected_quest = book
                .first_quest_in_chapter(ch_id)
                .unwrap_or(NO_QUEST_SELECTED);
            open_book_menu(host, player, &book, Some(progress), None);
        } else if (BTN_SELECT_QUEST_BASE..BTN_SELECT_QUEST_BASE + 512).contains(&id) {
            let qid = (id - BTN_SELECT_QUEST_BASE) as u16;
            if let Some(q) = book.quest_by_id(qid) {
                progress.current_view = q.chapter;
                progress.selected_quest = qid;
            }
            open_book_menu(host, player, &book, Some(progress), None);
        } else if (BTN_CLAIM_QUEST_BASE..BTN_CLAIM_QUEST_BASE + 512).contains(&id) {
            handle_claim(host, player, &book, (id - BTN_CLAIM_QUEST_BASE) as u16);
        } else if (BTN_PERK_BASE..BTN_PERK_BASE + PERKS.len() as i32).contains(&id) {
            handle_perk_click(host, player, &book, (id - BTN_PERK_BASE) as u8);
        } else if id == BTN_TEAM_LEAVE {
            handle_team_leave(host, player);
            progress.current_view = VIEW_TEAMS;
            open_book_menu(host, player, &book, Some(progress), None);
        } else if (BTN_TEAM_JOIN_INVITE_BASE..BTN_TEAM_JOIN_INVITE_BASE + 10).contains(&id) {
            let idx = (id - BTN_TEAM_JOIN_INVITE_BASE) as usize;
            let store = load_teams(host);
            let invites = store.pending_invites_for(player.uuid());
            if let Some(team_name) = invites.get(idx) {
                handle_team_join(host, player, team_name);
            }
            progress.current_view = VIEW_TEAMS;
            open_book_menu(host, player, &book, Some(progress), None);
        } else if (BTN_TASK_ITEM_BASE..BTN_TASK_ITEM_BASE + MAX_TASK_CHIPS as i32).contains(&id) {
            let slot = (id - BTN_TASK_ITEM_BASE) as usize;
            if let Some(spec) = book.quest_by_id(progress.selected_quest)
                && let Some((item_id, _, _)) = goal_item_chips(&spec.goal).into_iter().nth(slot)
            {
                let u = player.uuid();
                let uuid_str = format!(
                    "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
                    (u >> 96) as u32,
                    (u >> 80) as u16,
                    (u >> 64) as u16,
                    (u >> 48) as u16,
                    u & 0xFFFF_FFFF_FFFF
                );
                let _ = host
                    .commands()
                    .run_command(&format!("execute as {uuid_str} run jei recipe {item_id}"));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_error_view(
    draw: &mut dyn DrawContext,
    ox: f32,
    oy: f32,
    sb_w: f32,
    message: &str,
) {
    let x = ox + sb_w + 4.0;
    let y = oy + HEADER_H + 4.0;
    let w = PANEL_W - sb_w - 10.0;
    let h = PANEL_H - HEADER_H - 22.0;

    draw_box(draw, [x, y, w, h], COL_RED, COL_CARD);
    draw.fill([x + 1.0, y + 1.0, w - 2.0, 20.0], 0xFF2B_171B);
    draw.fill([x + 1.0, y + 21.0, w - 2.0, 1.0], COL_RED);
    draw.text(
        "Quest Book Failed to Load",
        [x + 10.0, y + 7.0],
        COL_RED,
        true,
    );

    let max_chars = ((w - 20.0) / 5.4).floor().max(24.0) as usize;
    let mut cy = y + 32.0;
    let max_y = y + h - 14.0;
    for raw_line in message.lines() {
        let wrapped = if raw_line.is_empty() {
            vec![String::new()]
        } else {
            wrap_text(raw_line, max_chars)
        };
        for line in wrapped {
            if cy > max_y {
                break;
            }
            if !line.is_empty() {
                draw.text(&line, [x + 10.0, cy], COL_TEXT, false);
            }
            cy += 11.0;
        }
        cy += 3.0;
        if cy > max_y {
            break;
        }
    }
}

fn draw_quest_graph_view(
    draw: &mut dyn DrawContext,
    host: &dyn ClientHost,
    origin: [f32; 2],
    chapter_id: u16,
    book: &QuestBook,
    snap: &GuiSnapshot,
    mouse: [f32; 2],
    pan: (f32, f32),
) {
    let [ox, oy] = origin;
    let progress = &snap.progress;
    let collapsed = progress.sidebar_collapsed;
    let (pan_x, pan_y) = pan;
    let [cx, cy, cw, ch_h] = canvas_rect(collapsed);

    // Canvas backdrop with dotted grid
    draw_box(draw, [ox + cx, oy + cy, cw, ch_h], COL_BORDER, COL_CANVAS);
    let mut gy = cy + 20.0;
    while gy < cy + ch_h - 6.0 {
        let mut gx = cx + 10.0;
        while gx < cx + cw - 6.0 {
            draw.fill([ox + gx, oy + gy, 1.0, 1.0], COL_CANVAS_DOT);
            gx += 14.0;
        }
        gy += 14.0;
    }

    // Canvas title bar strip
    draw.fill([ox + cx + 1.0, oy + cy + 1.0, cw - 2.0, 16.0], 0xFF14_1820);
    if let Some(ch) = book.chapter_by_id(chapter_id) {
        let max_chars = if collapsed { 30 } else { 19 };
        let label: String = ch.title.chars().take(max_chars).collect();
        draw.text(&label, [ox + cx + 5.0, oy + cy + 5.0], ch.accent_argb, false);
    }

    // Pan buttons (fallback alongside mouse drag & wheel)
    for (rect, _, glyph) in pan_button_rects(collapsed) {
        let hover = snap.claim_summary.is_none() && point_in(rect, mouse);
        draw_box(
            draw,
            [ox + rect[0], oy + rect[1], rect[2], rect[3]],
            if hover { COL_CYAN } else { COL_BORDER_BRIGHT },
            if hover { 0xFF22_3347 } else { COL_CARD },
        );
        draw.text(glyph, [ox + rect[0] + 3.0, oy + rect[1] + 2.0], COL_TEXT, false);
    }

    // Clip dependency connectors & nodes cleanly to the canvas viewport.
    let [vx, vy, vw, vh] = canvas_viewport_rect(collapsed);
    let clipped = draw.push_clip([ox + vx, oy + vy, vw, vh]).is_ok();

    // Pass 1: Clipped dependency connector lines
    let quests = book.chapter_quests(chapter_id);
    for quest in &quests {
        let child_c = node_center(quest, pan_x, pan_y, collapsed);
        for &dep_id in &quest.deps {
            let Some(parent) = book.quest_by_id(dep_id) else {
                continue;
            };
            if parent.chapter != chapter_id {
                continue;
            }
            let parent_c = node_center(parent, pan_x, pan_y, collapsed);
            let Some((ca, cb)) = clip_segment_to_canvas(parent_c, child_c, collapsed) else {
                continue;
            };
            let line_col = match progress.quest_status(book, parent.id) {
                QuestStatus::Completed => COL_EMERALD,
                QuestStatus::ReadyToClaim => COL_GOLD,
                QuestStatus::Available => 0xFF3E_5273,
                QuestStatus::Locked => 0xFF28_2F3D,
            };
            draw_line(
                draw,
                [ox + ca[0], oy + ca[1]],
                [ox + cb[0], oy + cb[1]],
                2.2,
                line_col,
            );
        }
    }

    // Pass 2: Visible quest nodes
    for quest in &quests {
        let rect = node_rect(quest, pan_x, pan_y, collapsed);
        if !is_node_visible(rect, collapsed) {
            continue;
        }
        let center = node_center(quest, pan_x, pan_y, collapsed);
        let status = progress.quest_status(book, quest.id);
        let (border, fill, _, _) = draw_status_badge(status);
        let selected = progress.selected_quest == quest.id;
        let hovered = snap.claim_summary.is_none()
            && is_point_in_canvas(mouse, collapsed)
            && point_in(rect, mouse);

        if selected {
            draw_box(
                draw,
                [ox + rect[0] - 2.0, oy + rect[1] - 2.0, rect[2] + 4.0, rect[3] + 4.0],
                0xFFFF_FFFF,
                0x20FF_FFFF,
            );
        } else if hovered {
            draw_box(
                draw,
                [ox + rect[0] - 1.0, oy + rect[1] - 1.0, rect[2] + 2.0, rect[3] + 2.0],
                COL_TEXT_MUTED,
                0x0000_0000,
            );
        }

        match quest.shape {
            NodeShape::Diamond => {
                draw_diamond(
                    draw,
                    [ox + center[0], oy + center[1]],
                    NODE_SIZE * 0.56,
                    border,
                    fill,
                );
            }
            NodeShape::Circle => {
                draw_box(
                    draw,
                    [ox + rect[0] + 1.0, oy + rect[1], rect[2] - 2.0, rect[3]],
                    border,
                    fill,
                );
                draw_box(
                    draw,
                    [ox + rect[0], oy + rect[1] + 1.0, rect[2], rect[3] - 2.0],
                    border,
                    fill,
                );
                draw.fill(
                    [ox + rect[0] + 2.0, oy + rect[1] + 2.0, rect[2] - 4.0, rect[3] - 4.0],
                    fill,
                );
            }
            NodeShape::Square => {
                draw_box(draw, [ox + rect[0], oy + rect[1], rect[2], rect[3]], border, fill);
            }
        }

        draw_item_icon(
            draw,
            host,
            &quest.icon_item,
            [ox + rect[0] + 4.0, oy + rect[1] + 4.0],
        );

        match status {
            QuestStatus::ReadyToClaim => {
                draw.fill(
                    [ox + rect[0] + rect[2] - 7.0, oy + rect[1] - 2.0, 9.0, 9.0],
                    COL_GOLD,
                );
                draw.text(
                    "!",
                    [ox + rect[0] + rect[2] - 4.0, oy + rect[1] - 2.0],
                    0xFF14_1820,
                    true,
                );
            }
            QuestStatus::Completed => {
                draw.fill(
                    [ox + rect[0] + rect[2] - 7.0, oy + rect[1] - 2.0, 9.0, 9.0],
                    COL_EMERALD,
                );
                draw.text(
                    "+",
                    [ox + rect[0] + rect[2] - 5.0, oy + rect[1] - 2.0],
                    0xFF0E_1F18,
                    true,
                );
            }
            _ => {}
        }
    }

    if clipped {
        let _ = draw.pop_clip();
    }

    // Right Quest Detail Inspector
    draw_box(draw, [ox + INSP_X, oy + INSP_Y, INSP_W, INSP_H], COL_BORDER, COL_INSPECTOR);
    let Some(spec) = book.quest_by_id(progress.selected_quest) else {
        draw.text(
            "Select a quest",
            [ox + INSP_X + 20.0, oy + INSP_Y + 88.0],
            COL_TEXT_DIM,
            false,
        );
        return;
    };

    let status = progress.quest_status(book, spec.id);
    let (badge_border, badge_fill, badge_text, badge_col) = draw_status_badge(status);

    draw_item_icon(draw, host, &spec.icon_item, [ox + INSP_X + 6.0, oy + INSP_Y + 6.0]);
    let title_lines = wrap_text(&spec.title, 18);
    let two_lines = title_lines.len() >= 2;
    if let Some(l0) = title_lines.first() {
        draw.text(l0, [ox + INSP_X + 26.0, oy + INSP_Y + 5.0], COL_TEXT, true);
    }
    let (badge_y, div_y, desc_y, max_desc_lines) = if two_lines {
        if let Some(l1) = title_lines.get(1) {
            draw.text(l1, [ox + INSP_X + 26.0, oy + INSP_Y + 14.5], COL_TEXT, true);
        }
        (oy + INSP_Y + 25.0, oy + INSP_Y + 38.0, oy + INSP_Y + 42.0, 3)
    } else {
        (oy + INSP_Y + 18.0, oy + INSP_Y + 32.0, oy + INSP_Y + 37.0, 4)
    };
    draw_box(
        draw,
        [ox + INSP_X + 26.0, badge_y, 56.0, 10.0],
        badge_border,
        badge_fill,
    );
    draw.text(badge_text, [ox + INSP_X + 30.0, badge_y + 1.0], badge_col, false);

    draw.fill([ox + INSP_X + 6.0, div_y, INSP_W - 12.0, 1.0], COL_BORDER);

    let mut y = desc_y;
    for line in wrap_text(&spec.description, 21).into_iter().take(max_desc_lines) {
        draw.text(&line, [ox + INSP_X + 7.0, y], COL_TEXT_MUTED, false);
        y += 9.5;
    }

    y = oy + INSP_Y + 80.0;
    let chips = goal_item_chips(&spec.goal);
    let task_hdr = if matches!(&spec.goal, QuestGoal::AnyItem { items, .. } if items.len() > 1) {
        "TASK (ANY)"
    } else if matches!(spec.goal, QuestGoal::AllItems { .. }) {
        "TASK (ALL)"
    } else {
        "TASK"
    };
    draw.text(task_hdr, [ox + INSP_X + 7.0, y], COL_TEXT_DIM, false);
    let pct = snap.selected_percent;
    draw.text(&format!("{pct}%"), [ox + INSP_X + INSP_W - 28.0, y], COL_CYAN, false);

    if chips.is_empty() {
        y += 10.0;
        for line in wrap_text(&spec.task_label, 21).into_iter().take(2) {
            draw.text(&line, [ox + INSP_X + 7.0, y], COL_TEXT, false);
            y += 9.5;
        }
        let pbar_w = INSP_W - 16.0;
        draw_box(draw, [ox + INSP_X + 7.0, y + 1.0, pbar_w, 7.0], COL_BORDER, 0xFF10_141C);
        let pfill_w = ((pct as f32 / 100.0) * (pbar_w - 2.0)).clamp(0.0, pbar_w - 2.0);
        if pfill_w > 0.0 {
            draw.fill(
                [ox + INSP_X + 8.0, y + 2.0, pfill_w, 5.0],
                if pct >= 100 { COL_EMERALD } else { COL_BLUE },
            );
        }
    } else {
        for (slot, (item_id, count, _)) in chips.iter().enumerate() {
            let r = task_chip_rect(slot);
            let hovered = snap.claim_summary.is_none() && point_in(r, mouse);
            draw_box(
                draw,
                [ox + r[0], oy + r[1], r[2], r[3]],
                if hovered { COL_GOLD } else { COL_BORDER_BRIGHT },
                0xFF10_141C,
            );
            draw_item_icon(draw, host, item_id, [ox + r[0] + 2.0, oy + r[1] + 2.0]);
            if *count > 1 {
                let lbl = if *count > 99 {
                    "99+".to_owned()
                } else {
                    format!("{count}")
                };
                let tx = ox + r[0] + r[2] - (lbl.len() as f32 * 5.0) - 1.0;
                draw.text(&lbl, [tx, oy + r[1] + 11.0], 0xFFFF_FFFF, true);
            }
        }
        let pbar_w = INSP_W - 16.0;
        let py = oy + INSP_Y + 114.0;
        draw_box(draw, [ox + INSP_X + 7.0, py, pbar_w, 6.0], COL_BORDER, 0xFF10_141C);
        let pfill_w = ((pct as f32 / 100.0) * (pbar_w - 2.0)).clamp(0.0, pbar_w - 2.0);
        if pfill_w > 0.0 {
            draw.fill(
                [ox + INSP_X + 8.0, py + 1.0, pfill_w, 4.0],
                if pct >= 100 { COL_EMERALD } else { COL_BLUE },
            );
        }
    }

    y = oy + INSP_Y + 123.0;
    draw.text("REWARDS", [ox + INSP_X + 7.0, y], COL_TEXT_DIM, false);
    y += 9.5;
    for line in wrap_text(&spec.reward_hint, 21).into_iter().take(2) {
        draw.text(&line, [ox + INSP_X + 7.0, y], COL_TEXT_MUTED, false);
        y += 9.0;
    }
    let pp_y = y.min(oy + INSP_Y + 148.5);
    draw.text(
        &format!("+{} Prestige Points", spec.prestige_points),
        [ox + INSP_X + 7.0, pp_y],
        COL_GOLD,
        false,
    );

    // Only render dependency status when this quest actually has dependencies.
    if !spec.deps.is_empty() {
        let deps_met = progress.deps_met(book, spec.id);
        let dep_text = if deps_met {
            "Deps: Complete".to_owned()
        } else {
            format!("Deps: Locked ({})", spec.deps.len())
        };
        draw.text(
            &dep_text,
            [ox + INSP_X + 7.0, oy + INSP_Y + 158.0],
            if deps_met { COL_EMERALD } else { COL_RED },
            false,
        );
    }

    let [bx, by, bw, bh] = CLAIM_BTN_RECT;
    let (btn_border, btn_bg, btn_label, btn_fg) = match status {
        QuestStatus::ReadyToClaim => (COL_GOLD, 0xFF8C_620A, "Claim Reward", 0xFFFF_FFFF),
        QuestStatus::Completed => (COL_EMERALD, 0xFF1A_4A36, "Claimed", COL_EMERALD),
        QuestStatus::Available => (COL_BORDER_BRIGHT, COL_CARD, "In Progress", COL_TEXT_MUTED),
        QuestStatus::Locked => (COL_BORDER, 0xFF15_1922, "Locked", COL_TEXT_DIM),
    };
    let hovered =
        snap.claim_summary.is_none() && point_in(CLAIM_BTN_RECT, mouse) && status == QuestStatus::ReadyToClaim;
    draw_box(
        draw,
        [ox + bx, oy + by, bw, bh],
        if hovered { 0xFFFF_F3B0 } else { btn_border },
        if hovered { 0xFFB0_7D10 } else { btn_bg },
    );
    let bl_w = draw.text_width(btn_label);
    draw.text(
        btn_label,
        [ox + bx + ((bw - bl_w) * 0.5).max(2.0), oy + by + 5.0],
        btn_fg,
        status == QuestStatus::ReadyToClaim,
    );
}

fn draw_claim_modal(
    draw: &mut dyn DrawContext,
    host: &dyn ClientHost,
    origin: [f32; 2],
    summary: &ClaimSummary,
    mouse: [f32; 2],
) {
    let [ox, oy] = origin;
    // Translucent dark backdrop covering the entire panel.
    draw.fill([ox + 1.0, oy + 1.0, PANEL_W - 2.0, PANEL_H - 2.0], 0xC009_0C12);

    let [mx, my, mw, mh] = CLAIM_MODAL_RECT;
    draw_box(
        draw,
        [ox + mx - 1.0, oy + my - 1.0, mw + 2.0, mh + 2.0],
        COL_OUTER_SHADOW,
        COL_OUTER_SHADOW,
    );
    draw_box(draw, [ox + mx, oy + my, mw, mh], COL_GOLD, COL_BG);
    draw.fill([ox + mx + 1.0, oy + my + 1.0, mw - 2.0, 28.0], COL_HEADER);
    draw.fill([ox + mx + 1.0, oy + my + 29.0, mw - 2.0, 1.0], COL_BORDER);

    draw.text("Claimed Rewards", [ox + mx + 10.0, oy + my + 6.0], COL_GOLD, true);
    let sub = format!(
        "{} quest(s) claimed  •  +{} PP",
        summary.quests_claimed, summary.total_pp
    );
    draw.text(&sub, [ox + mx + 10.0, oy + my + 18.0], COL_EMERALD, false);

    if summary.items.is_empty() {
        draw.text(
            "Prestige Points awarded (no item rewards).",
            [ox + mx + 24.0, oy + my + 78.0],
            COL_TEXT_MUTED,
            false,
        );
    } else {
        for (slot, (item_id, qty)) in summary.items.iter().take(MODAL_MAX_ITEMS).enumerate() {
            let r = modal_item_rect(slot);
            let hovered = point_in(r, mouse);
            draw_box(
                draw,
                [ox + r[0], oy + r[1], r[2], r[3]],
                if hovered { COL_GOLD } else { COL_BORDER },
                COL_CARD,
            );
            draw_item_icon(draw, host, item_id, [ox + r[0] + 2.0, oy + r[1] + 2.0]);
            let qty_lbl = format!("x{qty}");
            let qty_w = draw.text_width(&qty_lbl);
            let name_raw = pretty_item_name(item_id);
            let avail_w = (r[2] - 20.0 - qty_w - 8.0).max(24.0);
            let name_short = if draw.text_width(&name_raw) <= avail_w {
                name_raw
            } else {
                let mut s = String::new();
                for ch in name_raw.chars() {
                    let cand = format!("{s}{ch}...");
                    if draw.text_width(&cand) > avail_w {
                        break;
                    }
                    s.push(ch);
                }
                if s.is_empty() {
                    name_raw.chars().take(1).collect()
                } else {
                    format!("{s}...")
                }
            };
            draw.text(
                &name_short,
                [ox + r[0] + 20.0, oy + r[1] + 6.0],
                COL_TEXT,
                false,
            );
            draw.text(
                &qty_lbl,
                [ox + r[0] + r[2] - qty_w - 4.0, oy + r[1] + 6.0],
                COL_GOLD,
                true,
            );
        }
        if summary.items.len() > MODAL_MAX_ITEMS {
            let more = summary.items.len() - MODAL_MAX_ITEMS;
            draw.text(
                &format!("+ {more} more item type(s) added to inventory"),
                [ox + mx + 14.0, oy + my + 148.0],
                COL_TEXT_DIM,
                false,
            );
        }
    }

    let [kx, ky, kw, kh] = CLAIM_MODAL_OK_RECT;
    let ok_hover = point_in(CLAIM_MODAL_OK_RECT, mouse);
    draw_box(
        draw,
        [ox + kx, oy + ky, kw, kh],
        if ok_hover { 0xFFFF_F3B0 } else { COL_GOLD },
        if ok_hover { 0xFFB0_7D10 } else { 0xFF7A_5608 },
    );
    let ok_w = draw.text_width("OK");
    draw.text(
        "OK",
        [ox + kx + ((kw - ok_w) * 0.5).max(2.0), oy + ky + 4.0],
        0xFFFF_FFFF,
        true,
    );
}

fn draw_perks_view(
    draw: &mut dyn DrawContext,
    host: &dyn ClientHost,
    ox: f32,
    oy: f32,
    snap: &GuiSnapshot,
    mouse: [f32; 2],
    collapsed: bool,
) {
    let progress = &snap.progress;
    let page = progress.perks_page as usize;
    let total_pages = PERKS.len().div_ceil(PERKS_PER_PAGE);
    let area_x = content_area_x(collapsed);
    let page_title = if page == 0 {
        "Prestige Perks — Toggles"
    } else {
        "Prestige Perks — Bundles"
    };
    draw.text(page_title, [ox + area_x + 2.0, oy + 32.0], COL_GOLD, true);

    draw_box(
        draw,
        [ox + PERK_PREV_RECT[0], oy + PERK_PREV_RECT[1], PERK_PREV_RECT[2], PERK_PREV_RECT[3]],
        if snap.claim_summary.is_none() && point_in(PERK_PREV_RECT, mouse) {
            COL_CYAN
        } else {
            COL_BORDER_BRIGHT
        },
        COL_CARD,
    );
    draw.text(
        "<",
        [ox + PERK_PREV_RECT[0] + 14.0, oy + PERK_PREV_RECT[1] + 3.0],
        COL_TEXT,
        false,
    );

    draw_box(
        draw,
        [ox + PERK_NEXT_RECT[0], oy + PERK_NEXT_RECT[1], PERK_NEXT_RECT[2], PERK_NEXT_RECT[3]],
        if snap.claim_summary.is_none() && point_in(PERK_NEXT_RECT, mouse) {
            COL_CYAN
        } else {
            COL_BORDER_BRIGHT
        },
        COL_CARD,
    );
    draw.text(
        ">",
        [ox + PERK_NEXT_RECT[0] + 14.0, oy + PERK_NEXT_RECT[1] + 3.0],
        COL_TEXT,
        false,
    );

    draw.text(
        &format!("P{}/{total_pages} | {} PP", page + 1, progress.prestige_points),
        [ox + 356.0, oy + 32.0],
        COL_TEXT_MUTED,
        false,
    );

    let start = page * PERKS_PER_PAGE;
    for (slot, perk) in PERKS.iter().skip(start).take(PERKS_PER_PAGE).enumerate() {
        let rect = perk_rect(slot, collapsed);
        draw_box(draw, [ox + rect[0], oy + rect[1], rect[2], rect[3]], COL_BORDER, COL_CARD);
        draw_item_icon(draw, host, perk.icon_item, [ox + rect[0] + 6.0, oy + rect[1] + 6.0]);
        draw.text(perk.name, [ox + rect[0] + 25.0, oy + rect[1] + 7.0], COL_TEXT, true);
        draw.text(perk.summary, [ox + rect[0] + 6.0, oy + rect[1] + 24.0], COL_TEXT_MUTED, false);
        draw.text(&format!("{} PP", perk.cost), [ox + rect[0] + 6.0, oy + rect[1] + 36.0], COL_GOLD, false);

        let btn = perk_btn_rect(slot, collapsed);
        let (border, bg, label) = match perk.kind {
            PerkKind::ToggleEffect { bit, .. } => {
                if !progress.has_perk_unlocked(bit) {
                    if progress.prestige_points >= perk.cost {
                        (COL_GOLD, 0xFF8C_620A, "Unlock")
                    } else {
                        (COL_BORDER, 0xFF15_1922, "Need PP")
                    }
                } else if progress.is_perk_active(bit) {
                    (COL_EMERALD, 0xFF1F_5C3E, "ON")
                } else {
                    (COL_RED, 0xFF5C_2323, "OFF")
                }
            }
            PerkKind::Bundle { .. } => {
                if progress.prestige_points >= perk.cost {
                    (COL_CYAN, 0xFF1B_4E6B, "Buy")
                } else {
                    (COL_BORDER, 0xFF15_1922, "Need PP")
                }
            }
        };
        let hovered = snap.claim_summary.is_none() && point_in(btn, mouse);
        draw_box(
            draw,
            [ox + btn[0], oy + btn[1], btn[2], btn[3]],
            if hovered { COL_TEXT } else { border },
            bg,
        );
        draw.text(label, [ox + btn[0] + 9.0, oy + btn[1] + 4.0], COL_TEXT, false);
    }
}

fn draw_teams_view(
    draw: &mut dyn DrawContext,
    ox: f32,
    oy: f32,
    book: &QuestBook,
    snap: &GuiSnapshot,
    mouse: [f32; 2],
    collapsed: bool,
) {
    let area_x = content_area_x(collapsed);
    let area_w = content_area_w(collapsed);
    draw_box(draw, [ox + area_x, oy + 30.0, area_w, 52.0], COL_BORDER, COL_CARD);
    if snap.team_name.is_empty() {
        draw.text("Solo Player", [ox + area_x + 10.0, oy + 40.0], COL_TEXT, true);
        draw.text(
            "Create or join a team to sync quests & share Prestige Points.",
            [ox + area_x + 10.0, oy + 54.0],
            COL_TEXT_MUTED,
            false,
        );
        draw.text("Tip: /qteam create <name>", [ox + area_x + 10.0, oy + 66.0], COL_CYAN, false);
    } else {
        draw.text(
            &format!("Team: {}", snap.team_name),
            [ox + area_x + 10.0, oy + 39.0],
            COL_CYAN,
            true,
        );
        let stats = format!(
            "Shared Pool: {} PP  |  Quests: {}/{}",
            snap.progress.prestige_points,
            snap.progress.claimed_count(),
            book.total_quests()
        );
        draw.text(&stats, [ox + area_x + 10.0, oy + 53.0], COL_GOLD, false);
        let members = if snap.team_members.is_empty() {
            "Members: -".to_owned()
        } else {
            format!("Members: {}", snap.team_members.join(", "))
        };
        draw.text(&members, [ox + area_x + 10.0, oy + 66.0], COL_TEXT_MUTED, false);

        let [lx, ly, lw, lh] = TEAM_LEAVE_BTN;
        let hovered = snap.claim_summary.is_none() && point_in(TEAM_LEAVE_BTN, mouse);
        draw_box(
            draw,
            [ox + lx, oy + ly, lw, lh],
            if hovered { COL_RED } else { COL_BORDER_BRIGHT },
            if hovered { 0xFF4F_1E1E } else { 0xFF2B_1B1B },
        );
        draw.text("Leave Team", [ox + lx + 10.0, oy + ly + 4.0], COL_RED, false);
    }

    draw_box(draw, [ox + area_x, oy + 88.0, area_w, 62.0], COL_BORDER, COL_CARD);
    draw.text("PENDING INVITES", [ox + area_x + 10.0, oy + 93.0], COL_TEXT_DIM, false);
    if snap.pending_invites.is_empty() {
        draw.text(
            "No pending team invites.",
            [ox + area_x + 10.0, oy + 112.0],
            COL_TEXT_MUTED,
            false,
        );
    } else {
        for (i, inv) in snap.pending_invites.iter().take(2).enumerate() {
            let ry = TEAM_INVITE_START_Y + (i as f32) * (TEAM_INVITE_ROW_H + 3.0);
            draw.text(inv, [ox + area_x + 10.0, oy + ry + 3.0], COL_TEXT, false);
            let jr = team_invite_join_rect(i);
            let hovered = snap.claim_summary.is_none() && point_in(jr, mouse);
            draw_box(
                draw,
                [ox + jr[0], oy + jr[1], jr[2], jr[3]],
                if hovered { COL_EMERALD } else { COL_CYAN },
                if hovered { 0xFF1A_4A36 } else { 0xFF16_3447 },
            );
            draw.text("Join", [ox + jr[0] + 17.0, oy + jr[1] + 4.0], COL_TEXT, false);
        }
    }

    draw_box(draw, [ox + area_x, oy + 156.0, area_w, 64.0], COL_BORDER, COL_CARD);
    draw.text(
        "TEAM COMMANDS  (/qteam or /pbteam)",
        [ox + area_x + 10.0, oy + 162.0],
        COL_TEXT_DIM,
        false,
    );
    draw.text(
        "/qteam create <name>   - Start a team",
        [ox + area_x + 10.0, oy + 175.0],
        COL_TEXT_MUTED,
        false,
    );
    draw.text(
        "/qteam invite <player> - Invite teammate",
        [ox + area_x + 10.0, oy + 187.0],
        COL_TEXT_MUTED,
        false,
    );
    draw.text(
        "/qteam join <name>     - Accept invite",
        [ox + area_x + 10.0, oy + 199.0],
        COL_TEXT_MUTED,
        false,
    );
    draw.text("/qteam leave | info", [ox + 296.0, oy + 199.0], COL_TEXT_MUTED, false);
}

#[derive(Default)]
pub struct ProgressionBookMod;

#[mod_api::horizon_mod]
impl Hooks for ProgressionBookMod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let book_key = r.item_key(BOOK_ITEM_ID);
        r.item_part(book_key, GuideBookItem);
        r.menu_part(MENU_ID, ProgressionMenu);
        r.add_payload(
            PayloadDeclaration::new(
                action_payload_id(),
                "1".to_owned(),
                PayloadProtocol::Play,
                PayloadDirection::ToServer,
                true,
                HandlerThread::Main,
            ),
            Some(Arc::new(ActionPayloadHandler)),
            None,
        );
    }

    fn screen_widgets(&self, _host: &dyn ClientHost, event: &mut ScreenWidgetsEvent<'_>) {
        if !is_player_inventory_screen(event.screen.id, event.screen.menu) {
            return;
        }
        let rect = inv_button_rect(event.screen.rect);
        event.widgets.push(ScreenWidget::button(
            INV_QUEST_WIDGET_ID,
            Text::literal(""),
            rect,
        ));
    }

    fn screen_widget_click(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenWidgetClickEvent<'_>,
    ) -> Option<bool> {
        if event.id == INV_QUEST_WIDGET_ID
            && is_player_inventory_screen(event.screen.id, event.screen.menu)
        {
            clear_client_canvas_state();
            let _ = host.queue_payload_to_server(
                &action_payload_id(),
                PayloadBytes(vec![ACTION_OPEN_BOOK]),
            );
            return Some(true);
        }
        None
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if !is_player_inventory_screen(event.screen.id, event.screen.menu) {
            return;
        }
        let rect = inv_button_rect(event.screen.rect);
        draw_item_icon(event.draw, host, BOOK_ITEM_ID, [rect[0] + 2.0, rect[1] + 2.0]);
        if point_in(rect, event.screen.mouse) {
            event.draw.text(
                "Quests",
                [rect[0] + rect[2] + 4.0, rect[1] + 6.0],
                COL_GOLD,
                true,
            );
        }
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if event.button != 0 || !is_book_menu_screen(event.screen.id, event.screen.menu) {
            return Flow::Continue;
        }
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        if snap.claim_summary.is_some()
            || snap.progress.current_view == VIEW_PERKS
            || snap.progress.current_view == VIEW_TEAMS
        {
            return Flow::Continue;
        }
        let collapsed = snap.progress.sidebar_collapsed;
        let local = [
            event.screen.mouse[0] - event.screen.rect[0],
            event.screen.mouse[1] - event.screen.rect[1],
        ];
        if !is_point_in_canvas(local, collapsed) {
            return Flow::Continue;
        }
        if let Ok(mut st) = client_canvas().lock() {
            st.pressing = true;
            st.dragging = false;
            st.drag_start_mouse = local;
            let (cur_x, cur_y) = st
                .preview_pan
                .unwrap_or((f32::from(snap.progress.pan_x), f32::from(snap.progress.pan_y)));
            st.drag_start_pan = (cur_x.round() as i16, cur_y.round() as i16);
        }
        Flow::Continue
    }

    fn screen_mouse_dragged_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseDraggedPreEvent<'_>,
    ) -> Flow {
        if event.button != 0 || !is_book_menu_screen(event.screen.id, event.screen.menu) {
            return Flow::Continue;
        }
        let local = [
            event.screen.mouse[0] - event.screen.rect[0],
            event.screen.mouse[1] - event.screen.rect[1],
        ];
        let mut should_cancel = false;
        if let Ok(mut st) = client_canvas().lock()
            && st.pressing
        {
            let dx = local[0] - st.drag_start_mouse[0];
            let dy = local[1] - st.drag_start_mouse[1];
            if !st.dragging && (dx * dx + dy * dy).sqrt() >= DRAG_THRESHOLD_PX {
                st.dragging = true;
            }
            if st.dragging {
                let next_x = (f32::from(st.drag_start_pan.0) + dx)
                    .clamp(f32::from(PAN_MIN), f32::from(PAN_MAX));
                let next_y = (f32::from(st.drag_start_pan.1) + dy)
                    .clamp(f32::from(PAN_MIN), f32::from(PAN_MAX));
                st.preview_pan = Some((next_x, next_y));
                if let Some(snap) = host.screen_extra_data().and_then(|b| GuiSnapshot::decode(&b)) {
                    st.preview_base_server_pan = (snap.progress.pan_x, snap.progress.pan_y);
                }
                should_cancel = true;
            }
        }
        if should_cancel {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        if event.button != 0 || !is_book_menu_screen(event.screen.id, event.screen.menu) {
            return Flow::Continue;
        }
        let commit: Option<(i16, i16)> = if let Ok(mut st) = client_canvas().lock() {
            let was_dragging = st.dragging;
            let preview = st.preview_pan;
            st.pressing = false;
            st.dragging = false;
            if was_dragging {
                preview.map(|(px, py)| {
                    (
                        px.round().clamp(f32::from(PAN_MIN), f32::from(PAN_MAX)) as i16,
                        py.round().clamp(f32::from(PAN_MIN), f32::from(PAN_MAX)) as i16,
                    )
                })
            } else {
                None
            }
        } else {
            None
        };
        if let Some((pan_x, pan_y)) = commit {
            send_pan_action(host, pan_x, pan_y);
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn screen_mouse_scrolled_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseScrolledPreEvent<'_>,
    ) -> Flow {
        if !is_book_menu_screen(event.screen.id, event.screen.menu) {
            return Flow::Continue;
        }
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        if snap.claim_summary.is_some()
            || snap.progress.current_view == VIEW_PERKS
            || snap.progress.current_view == VIEW_TEAMS
        {
            return Flow::Continue;
        }
        let local = [
            event.screen.mouse[0] - event.screen.rect[0],
            event.screen.mouse[1] - event.screen.rect[1],
        ];
        if !is_point_in_canvas(local, snap.progress.sidebar_collapsed) {
            return Flow::Continue;
        }
        let shift = (event.modifiers & 1) != 0;
        let dx = if shift {
            event.scroll[1] as f32 * WHEEL_PAN_STEP
        } else {
            event.scroll[0] as f32 * WHEEL_PAN_STEP
        };
        let dy = if shift {
            0.0
        } else {
            event.scroll[1] as f32 * WHEEL_PAN_STEP
        };
        if dx.abs() < 0.1 && dy.abs() < 0.1 {
            return Flow::Continue;
        }
        let (cur_x, cur_y) = current_effective_pan(snap.progress.pan_x, snap.progress.pan_y);
        let next_x = (cur_x + dx).round().clamp(f32::from(PAN_MIN), f32::from(PAN_MAX)) as i16;
        let next_y = (cur_y + dy).round().clamp(f32::from(PAN_MIN), f32::from(PAN_MAX)) as i16;
        if let Ok(mut st) = client_canvas().lock() {
            st.preview_pan = Some((f32::from(next_x), f32::from(next_y)));
            st.preview_base_server_pan = (snap.progress.pan_x, snap.progress.pan_y);
        }
        send_pan_action(host, next_x, next_y);
        Flow::Cancel
    }

    fn items(&self, _cx: &RegistrationContext, event: &mut ItemsEvent<'_>) {
        let mut book = Item::new(BOOK_ITEM_ID, "minecraft:book");
        book.max_stack_size = Some(1);
        book.rarity = Some(Rarity::Uncommon);
        event.items.push(book);
    }

    fn register_commands(
        &self,
        _host: &mut dyn ServerHost,
        event: &mut RegisterCommandsEvent<'_>,
    ) {
        event.commands.push(Command::new("prestige"));
        event.commands.push(Command::new("prestige points"));
        event.commands.push(Command::new("prestige open"));
        event.commands.push(Command::new("prestige perks"));

        event.commands.push(Command::new("qteam").alias("pbteam"));
        event.commands.push(Command::new("qteam create <name:word>").alias("pbteam"));
        event.commands.push(Command::new("qteam invite <player:player>").alias("pbteam"));
        event.commands.push(Command::new("qteam join <name:word>").alias("pbteam"));
        event.commands.push(Command::new("qteam leave").alias("pbteam"));
        event.commands.push(Command::new("qteam info").alias("pbteam"));
    }

    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        let Some(root) = event.command.literals.first().map(String::as_str) else {
            return Flow::Continue;
        };
        let book = load_book(host);

        if root == "prestige" {
            let Some(player) = event.command.player() else {
                return Flow::Cancel;
            };
            let sub = event.command.literals.get(1).map(String::as_str);
            match sub {
                Some("open") => {
                    let mut p = load_progress(host, player);
                    p.current_view = book.first_chapter_id();
                    open_book_menu(host, player, &book, Some(p), None);
                }
                Some("perks") => {
                    let mut p = load_progress(host, player);
                    p.current_view = VIEW_PERKS;
                    open_book_menu(host, player, &book, Some(p), None);
                }
                _ => {
                    let (progress, _, _) = scan_player_progress(host, player, &book);
                    let _ = player.tell(
                        host,
                        Text::literal(format!(
                            "[Prestige] Balance: {} PP | Claimed: {}/{} | Ready: {} (/prestige open | perks)",
                            progress.prestige_points,
                            progress.claimed_count(),
                            book.total_quests(),
                            progress.ready_count()
                        )),
                    );
                }
            }
            return Flow::Cancel;
        }

        if root == "qteam" || root == "pbteam" {
            let Some(player) = event.command.player() else {
                return Flow::Cancel;
            };
            let sub = event.command.literals.get(1).map(String::as_str);
            match sub {
                Some("create") => {
                    let Some(CommandArgumentValue::String(name)) =
                        event.command.arguments.first().map(|a| &a.value)
                    else {
                        let _ = player.tell(host, Text::literal("[Teams] Usage: /qteam create <name>"));
                        return Flow::Cancel;
                    };
                    let mut store = load_teams(host);
                    let (progress, _, _) = scan_player_progress(host, player, &book);
                    let who = player_display_name(host, player);
                    match store.create_team(player.uuid(), &who, name, &progress) {
                        Ok(created) => {
                            save_teams(host, &store);
                            let _ = player.tell(
                                host,
                                Text::literal(format!(
                                    "[Teams] Created team '{created}'! Invite friends with /qteam invite <player>."
                                )),
                            );
                        }
                        Err(err) => {
                            let _ = player.tell(host, Text::literal(format!("[Teams] {err}")));
                        }
                    }
                }
                Some("invite") => {
                    let Some(CommandArgumentValue::Player(target)) =
                        event.command.arguments.first().map(|a| &a.value)
                    else {
                        let _ = player.tell(host, Text::literal("[Teams] Usage: /qteam invite <player>"));
                        return Flow::Cancel;
                    };
                    let target = *target;
                    let target_name = player_display_name(host, target);
                    let mut store = load_teams(host);
                    match store.invite_player(player.uuid(), target.uuid(), &target_name) {
                        Ok(team_name) => {
                            save_teams(host, &store);
                            let _ = player.tell(host, Text::literal(format!("[Teams] Invited {target_name} to '{team_name}'.")));
                            let inviter = player_display_name(host, player);
                            let _ = target.tell(
                                host,
                                Text::literal(format!("[Teams] {inviter} invited you to '{team_name}'! Type /qteam join {team_name}.")),
                            );
                        }
                        Err(err) => {
                            let _ = player.tell(host, Text::literal(format!("[Teams] {err}")));
                        }
                    }
                }
                Some("join") => {
                    let Some(CommandArgumentValue::String(name)) =
                        event.command.arguments.first().map(|a| &a.value)
                    else {
                        let _ = player.tell(host, Text::literal("[Teams] Usage: /qteam join <name>"));
                        return Flow::Cancel;
                    };
                    handle_team_join(host, player, name);
                }
                Some("leave") => handle_team_leave(host, player),
                _ => {
                    let store = load_teams(host);
                    if let Some(team) = store.team_of(player.uuid()) {
                        let _ = player.tell(
                            host,
                            Text::literal(format!(
                                "[Teams] '{}' | Pool: {} PP | Quests: {}/{} | Members: {}",
                                team.name,
                                team.prestige_points,
                                team.claimed.count_ones(),
                                book.total_quests(),
                                team.member_names().join(", ")
                            )),
                        );
                    } else {
                        let invites = store.pending_invites_for(player.uuid());
                        let hint = if invites.is_empty() {
                            "No pending invites.".to_owned()
                        } else {
                            format!("Pending invites: {}", invites.join(", "))
                        };
                        let _ = player.tell(host, Text::literal(format!("[Teams] Solo. Use /qteam create <name>. {hint}")));
                    }
                }
            }
            return Flow::Cancel;
        }

        Flow::Continue
    }

    fn player_logged_in(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerLoggedInEvent<'_>,
    ) {
        let Some(player) = host.player(event.player) else {
            return;
        };
        let book = load_book(host);
        let (mut progress, _, _) = scan_player_progress(host, player, &book);
        if !progress.starter_given {
            progress.starter_given = true;
            save_progress(host, player, &progress);
            give_static_items(host, player, &[(BOOK_ITEM_ID, 1)]);
            let _ = player.tell(
                host,
                Text::literal(format!(
                    "[{}] Welcome! Right-click your Progression Book to open quests.",
                    book.title
                )),
            );
        }
        sync_all_toggle_perks(host, player, &progress);
    }

    fn player_respawned(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerRespawnedEvent<'_>,
    ) {
        if let Some(player) = host.player(event.player) {
            let progress = load_progress(host, player);
            sync_all_toggle_perks(host, player, &progress);
        }
    }

    fn item_crafted(&self, host: &mut dyn ServerHost, event: &mut ItemCraftedEvent<'_>) {
        if let Some(player) = host.player(event.player) {
            let book = load_book(host);
            let _ = scan_player_progress(host, player, &book);
        }
    }

    fn item_picked_up_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut ItemPickedUpPostEvent<'_>,
    ) {
        if let Some(player) = host.player(event.player) {
            let book = load_book(host);
            let _ = scan_player_progress(host, player, &book);
        }
    }
}
