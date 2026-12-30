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

use mod_api::{
    ActiveEffect, ClientHost, Command, CommandArgumentValue, ConfigPath, DrawContext, Flow, Hooks,
    Host, HostSide, Identifier, InteractionResult, Item, ItemCraftedEvent, ItemPart,
    ItemPickedUpPostEvent, ItemStack, ItemsEvent, MenuButtonClickEvent, MenuPart, MenuReplace,
    MenuScreenClickEvent, MenuScreenDrawEvent, MenuScreenEvent, MenuScreenTooltipEvent,
    PlayerLoggedInEvent, PlayerRef, PlayerRespawnedEvent, Rarity, RegisterCommandsEvent,
    Registrar, RegistrationContext, RunModCommandEvent, Screen, ServerHost, Text, TooltipEvent,
    UseItemEvent,
};

use config::{
    BOOK_ITEM_ID, ItemAmount, MENU_ID, NodeShape, PERKS, PerkKind, QUEST_CONFIG_PATH, QuestBook,
    QuestGoal, VIEW_PERKS, VIEW_TEAMS,
};
use state::{GuiSnapshot, NO_QUEST_SELECTED, PerkAction, PlayerProgress, QuestStatus};
use teams::{TEAMS_DATA_PATH, TeamStore};
use ui::{
    BTN_CHAPTER_BASE, BTN_CLAIM_QUEST_BASE, BTN_PAN_DOWN, BTN_PAN_LEFT, BTN_PAN_RESET,
    BTN_PAN_RIGHT, BTN_PAN_UP, BTN_PERK_BASE, BTN_PERKS_PAGE_NEXT, BTN_PERKS_PAGE_PREV,
    BTN_REFRESH, BTN_SELECT_QUEST_BASE, BTN_SIDEBAR_DOWN, BTN_SIDEBAR_UP,
    BTN_TEAM_JOIN_INVITE_BASE, BTN_TEAM_LEAVE, BTN_VIEW_PERKS, BTN_VIEW_TEAMS, CANVAS_H, CANVAS_W,
    CANVAS_X, CANVAS_Y, CLAIM_BTN_RECT, COL_BG, COL_BLUE, COL_BORDER, COL_BORDER_BRIGHT,
    COL_CANVAS, COL_CANVAS_DOT, COL_CARD, COL_CYAN, COL_EMERALD, COL_GOLD, COL_HEADER,
    COL_INSPECTOR, COL_OUTER_SHADOW, COL_RED, COL_SIDEBAR, COL_TEXT, COL_TEXT_DIM, COL_TEXT_MUTED,
    HEADER_H, INSP_H, INSP_W, INSP_X, INSP_Y, NODE_SIZE, PAN_DOWN_RECT, PAN_LEFT_RECT,
    PAN_RESET_RECT, PAN_RIGHT_RECT, PAN_STEP, PAN_UP_RECT, PANEL_H, PANEL_W, PERK_NEXT_RECT,
    PERK_PREV_RECT, PERKS_PER_PAGE, REFRESH_RECT, SIDEBAR_SCROLL_DN, SIDEBAR_SCROLL_UP,
    SIDEBAR_VISIBLE_CHAPTERS, SIDEBAR_W, TEAM_INVITE_ROW_H, TEAM_INVITE_START_Y, TEAM_LEAVE_BTN,
    clip_segment_to_canvas, draw_box, draw_diamond, draw_line, hit_test, is_node_visible,
    is_point_in_canvas, node_center, node_rect, perk_btn_rect, perk_rect, point_in,
    sidebar_chapter_rect, sidebar_perks_rect, sidebar_teams_rect, team_invite_join_rect, wrap_text,
};

fn load_book(host: &dyn Host) -> QuestBook {
    if let Ok(path) = ConfigPath::new(QUEST_CONFIG_PATH)
        && let Ok(bytes) = host.config_files().read(&path)
        && let Ok(src) = std::str::from_utf8(&bytes)
    {
        return QuestBook::from_toml(src);
    }
    // Fallback for modpack `.hpack` overrides stored in `horizon-mods/.horizon-mod-data/progression_book/quests.toml`.
    if let Ok(path) = ConfigPath::new("quests.toml")
        && let Ok(bytes) = host.data_files().read(&path)
        && let Ok(src) = std::str::from_utf8(&bytes)
    {
        return QuestBook::from_toml(src);
    }
    QuestBook::default_skyblock()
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
        let Some(stack) = ItemStack::new(key, reward.count) else {
            continue;
        };
        let _ = player.give_stack(host, stack);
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
        let Some(stack) = ItemStack::new(key, count) else {
            continue;
        };
        let _ = player.give_stack(host, stack);
    }
}

fn apply_effect_state(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    effect_id: &str,
    amplifier: i32,
    enabled: bool,
) {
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
) {
    let (mut progress, percents, _) = scan_player_progress(host, player, book);
    if let Some(p) = progress_override {
        progress.current_view = p.current_view;
        progress.selected_quest = p.selected_quest;
        progress.sidebar_scroll = p.sidebar_scroll;
        progress.pan_x = p.pan_x;
        progress.pan_y = p.pan_y;
        progress.perks_page = p.perks_page;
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
    open_book_menu(host, player, book, Some(progress));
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
    open_book_menu(host, player, book, Some(progress));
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
                    open_book_menu(server, player, &book, None);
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

        let cursor = host.cursor();
        let mouse = [cursor[0] - ox, cursor[1] - oy];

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
        let title_short: String = book.title.chars().take(22).collect();
        event.draw.text(&title_short, [ox + 26.0, oy + 8.0], COL_TEXT, true);

        let team_chip = if snap.team_name.is_empty() {
            "Solo".to_owned()
        } else {
            format!("Team: {}", snap.team_name)
        };
        event.draw.text(
            &team_chip,
            [ox + 158.0, oy + 8.0],
            if snap.team_name.is_empty() {
                COL_TEXT_DIM
            } else {
                COL_CYAN
            },
            false,
        );

        let pp_text = format!("{} PP", progress.prestige_points);
        event.draw.text(&pp_text, [ox + 252.0, oy + 8.0], COL_GOLD, true);

        let total_done = progress.claimed_count();
        let total_quests = book.total_quests().max(1);
        let pct_label = format!("{total_done}/{}", book.total_quests());
        event.draw.text(&pct_label, [ox + 298.0, oy + 8.0], COL_EMERALD, false);
        let bar_x = ox + 340.0;
        let bar_y = oy + 10.0;
        let bar_w = 38.0;
        draw_box(event.draw, [bar_x, bar_y, bar_w, 5.0], COL_BORDER, 0xFF10_141C);
        let fill_w = ((total_done as f32 / total_quests as f32) * (bar_w - 2.0)).clamp(0.0, bar_w - 2.0);
        if fill_w > 0.0 {
            event.draw.fill([bar_x + 1.0, bar_y + 1.0, fill_w, 3.0], COL_EMERALD);
        }

        let [rx, ry, rw, rh] = REFRESH_RECT;
        let scan_hover = point_in(REFRESH_RECT, mouse);
        draw_box(
            event.draw,
            [ox + rx, oy + ry, rw, rh],
            if scan_hover { COL_CYAN } else { COL_BORDER_BRIGHT },
            if scan_hover { 0xFF22_3347 } else { COL_CARD },
        );
        event.draw.text("Scan", [ox + rx + 11.0, oy + ry + 3.0], COL_TEXT, false);

        // Left Scrollable Vertical Chapter Sidebar
        event.draw.fill(
            [ox + 1.0, oy + HEADER_H + 1.0, SIDEBAR_W - 1.0, PANEL_H - HEADER_H - 2.0],
            COL_SIDEBAR,
        );
        event.draw.fill([ox + SIDEBAR_W, oy + HEADER_H + 1.0, 1.0, PANEL_H - HEADER_H - 2.0], COL_BORDER);
        event.draw.text("CHAPTERS", [ox + 8.0, oy + 27.0], COL_TEXT_DIM, false);

        let ordered = book.ordered_chapters();
        let max_scroll = ordered.len().saturating_sub(SIDEBAR_VISIBLE_CHAPTERS);
        let scroll = (progress.sidebar_scroll as usize).min(max_scroll);

        if ordered.len() > SIDEBAR_VISIBLE_CHAPTERS {
            let [ux, uy, uw, uh] = SIDEBAR_SCROLL_UP;
            draw_box(
                event.draw,
                [ox + ux, oy + uy, uw, uh],
                if point_in(SIDEBAR_SCROLL_UP, mouse) { COL_CYAN } else { COL_BORDER_BRIGHT },
                if scroll > 0 { COL_CARD } else { 0xFF13_171F },
            );
            event.draw.text("^", [ox + ux + 5.0, oy + uy + 1.0], if scroll > 0 { COL_TEXT } else { COL_TEXT_DIM }, false);

            let [dx, dy, dw, dh] = SIDEBAR_SCROLL_DN;
            draw_box(
                event.draw,
                [ox + dx, oy + dy, dw, dh],
                if point_in(SIDEBAR_SCROLL_DN, mouse) { COL_CYAN } else { COL_BORDER_BRIGHT },
                if scroll < max_scroll { COL_CARD } else { 0xFF13_171F },
            );
            event.draw.text("v", [ox + dx + 5.0, oy + dy + 1.0], if scroll < max_scroll { COL_TEXT } else { COL_TEXT_DIM }, false);
        }

        for (slot, ch) in ordered
            .iter()
            .skip(scroll)
            .take(SIDEBAR_VISIBLE_CHAPTERS)
            .enumerate()
        {
            let rect = sidebar_chapter_rect(slot);
            let active = view == ch.id;
            let hovered = point_in(rect, mouse);
            let bg = if active {
                0xFF23_2B3A
            } else if hovered {
                0xFF1D_2330
            } else {
                COL_SIDEBAR
            };
            let border = if active { ch.accent_argb } else { COL_BORDER };
            draw_box(event.draw, [ox + rect[0], oy + rect[1], rect[2], rect[3]], border, bg);
            event.draw.fill([ox + rect[0] + 1.0, oy + rect[1] + 1.0, 3.0, rect[3] - 2.0], ch.accent_argb);

            draw_item_icon(event.draw, host, &ch.icon_item, [ox + rect[0] + 6.0, oy + rect[1] + 6.0]);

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
            event.draw.text(&prog_txt, [ox + rect[0] + 24.0, oy + rect[1] + 16.0], COL_TEXT_DIM, false);

            let px = ox + rect[0] + 49.0;
            let py = oy + rect[1] + 19.0;
            let pw = 36.0;
            event.draw.fill([px, py, pw, 3.0], 0xFF10_141C);
            let fw = ((done as f32 / total.max(1) as f32) * pw).clamp(0.0, pw);
            if fw > 0.0 {
                event.draw.fill([px, py, fw, 3.0], ch.accent_argb);
            }

            if ready > 0 {
                event.draw.fill([ox + rect[0] + rect[2] - 11.0, oy + rect[1] + 3.0, 8.0, 9.0], COL_GOLD);
                event.draw.text("!", [ox + rect[0] + rect[2] - 8.0, oy + rect[1] + 3.0], 0xFF14_1820, true);
            }
        }

        // Scroll page indicator
        if ordered.len() > SIDEBAR_VISIBLE_CHAPTERS {
            let ind = format!("{}-{}/{}", scroll + 1, (scroll + SIDEBAR_VISIBLE_CHAPTERS).min(ordered.len()), ordered.len());
            event.draw.text(&ind, [ox + 32.0, oy + 163.0], COL_TEXT_DIM, false);
        }

        event.draw.fill([ox + 8.0, oy + 172.0, SIDEBAR_W - 16.0, 1.0], COL_BORDER);

        // Prestige button
        let pr = sidebar_perks_rect();
        let pr_active = view == VIEW_PERKS;
        draw_box(
            event.draw,
            [ox + pr[0], oy + pr[1], pr[2], pr[3]],
            if pr_active { COL_GOLD } else if point_in(pr, mouse) { COL_BORDER_BRIGHT } else { COL_BORDER },
            if pr_active { 0xFF33_2813 } else { COL_CARD },
        );
        draw_item_icon(event.draw, host, "minecraft:nether_star", [ox + pr[0] + 5.0, oy + pr[1] + 3.0]);
        event.draw.text("Prestige", [ox + pr[0] + 24.0, oy + pr[1] + 7.0], if pr_active { COL_GOLD } else { COL_TEXT }, pr_active);

        // Teams button
        let tr = sidebar_teams_rect();
        let tr_active = view == VIEW_TEAMS;
        draw_box(
            event.draw,
            [ox + tr[0], oy + tr[1], tr[2], tr[3]],
            if tr_active { COL_CYAN } else if point_in(tr, mouse) { COL_BORDER_BRIGHT } else { COL_BORDER },
            if tr_active { 0xFF16_2C3A } else { COL_CARD },
        );
        draw_item_icon(event.draw, host, "minecraft:white_banner", [ox + tr[0] + 5.0, oy + tr[1] + 3.0]);
        event.draw.text("Teams", [ox + tr[0] + 24.0, oy + tr[1] + 7.0], if tr_active { COL_CYAN } else { COL_TEXT }, tr_active);
        if !snap.pending_invites.is_empty() {
            event.draw.fill([ox + tr[0] + tr[2] - 11.0, oy + tr[1] + 6.0, 8.0, 9.0], COL_CYAN);
            event.draw.text("!", [ox + tr[0] + tr[2] - 8.0, oy + tr[1] + 6.0], 0xFF14_1820, true);
        }

        // Main view
        if view == VIEW_PERKS {
            draw_perks_view(event.draw, host, ox, oy, &snap, mouse);
        } else if view == VIEW_TEAMS {
            draw_teams_view(event.draw, ox, oy, &book, &snap, mouse);
        } else {
            draw_quest_graph_view(event.draw, host, [ox, oy], view, &book, &snap, mouse);
        }

        let footer = match view {
            VIEW_PERKS => "Toggle perks persist across deaths & logins. Use < > for page 1/2.",
            VIEW_TEAMS => "Use /qteam (or /pbteam) to create, invite, join, or inspect teams.",
            _ => "Use < ^ o v > to pan large chapters. Amber '!' = ready to claim.",
        };
        event.draw.text(footer, [ox + 110.0, oy + PANEL_H - 12.0], COL_TEXT_DIM, false);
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
        hit_test(&snap, &book, event.at)
    }

    fn menu_screen_tooltip(&self, host: &dyn ClientHost, event: &mut MenuScreenTooltipEvent<'_>) {
        let book = load_book(host);
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        let view = snap.progress.current_view;

        if point_in(REFRESH_RECT, event.at) {
            event.lines.push("Scan inventory for completed quests".to_owned());
            return;
        }
        if view == VIEW_PERKS {
            let start = (snap.progress.perks_page as usize) * PERKS_PER_PAGE;
            for (slot, perk) in PERKS.iter().skip(start).take(PERKS_PER_PAGE).enumerate() {
                if point_in(perk_rect(slot), event.at) {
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
            for quest in book.chapter_quests(view) {
                let rect = node_rect(quest, snap.progress.pan_x, snap.progress.pan_y);
                if is_node_visible(rect) && point_in(rect, event.at) {
                    let status = snap.progress.quest_status(&book, quest.id);
                    let tag = draw_status_badge(status).2;
                    event.lines.push(format!("{} [{}]", quest.title, tag));
                    event.lines.push(format!("Task: {}", quest.task_label));
                    event.lines.push(format!("Reward: {} (+{} PP)", quest.reward_hint, quest.prestige_points));
                    return;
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
                let _ = player.tell(host, Text::literal("[Quests] Inventory scanned — no new quests yet."));
            }
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_VIEW_PERKS {
            progress.current_view = VIEW_PERKS;
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_VIEW_TEAMS {
            progress.current_view = VIEW_TEAMS;
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_SIDEBAR_UP {
            progress.sidebar_scroll = progress.sidebar_scroll.saturating_sub(1);
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_SIDEBAR_DOWN {
            let max_scroll = book.chapters.len().saturating_sub(SIDEBAR_VISIBLE_CHAPTERS) as u16;
            progress.sidebar_scroll = (progress.sidebar_scroll + 1).min(max_scroll);
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_PAN_LEFT {
            progress.pan_x = (progress.pan_x + PAN_STEP).clamp(-900, 300);
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_PAN_RIGHT {
            progress.pan_x = (progress.pan_x - PAN_STEP).clamp(-900, 300);
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_PAN_UP {
            progress.pan_y = (progress.pan_y + PAN_STEP).clamp(-900, 300);
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_PAN_DOWN {
            progress.pan_y = (progress.pan_y - PAN_STEP).clamp(-900, 300);
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_PAN_RESET {
            progress.pan_x = 0;
            progress.pan_y = 0;
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_PERKS_PAGE_PREV {
            progress.perks_page = progress.perks_page.saturating_sub(1);
            open_book_menu(host, player, &book, Some(progress));
        } else if id == BTN_PERKS_PAGE_NEXT {
            let max_page = ((PERKS.len().saturating_sub(1)) / PERKS_PER_PAGE) as u8;
            progress.perks_page = (progress.perks_page + 1).min(max_page);
            open_book_menu(host, player, &book, Some(progress));
        } else if (BTN_CHAPTER_BASE..BTN_CHAPTER_BASE + 64).contains(&id) {
            let ch_id = (id - BTN_CHAPTER_BASE) as u16;
            progress.current_view = ch_id;
            progress.pan_x = 0;
            progress.pan_y = 0;
            progress.selected_quest = book
                .first_quest_in_chapter(ch_id)
                .unwrap_or(NO_QUEST_SELECTED);
            open_book_menu(host, player, &book, Some(progress));
        } else if (BTN_SELECT_QUEST_BASE..BTN_SELECT_QUEST_BASE + 512).contains(&id) {
            let qid = (id - BTN_SELECT_QUEST_BASE) as u16;
            if let Some(q) = book.quest_by_id(qid) {
                progress.current_view = q.chapter;
                progress.selected_quest = qid;
            }
            open_book_menu(host, player, &book, Some(progress));
        } else if (BTN_CLAIM_QUEST_BASE..BTN_CLAIM_QUEST_BASE + 512).contains(&id) {
            handle_claim(host, player, &book, (id - BTN_CLAIM_QUEST_BASE) as u16);
        } else if (BTN_PERK_BASE..BTN_PERK_BASE + PERKS.len() as i32).contains(&id) {
            handle_perk_click(host, player, &book, (id - BTN_PERK_BASE) as u8);
        } else if id == BTN_TEAM_LEAVE {
            handle_team_leave(host, player);
            progress.current_view = VIEW_TEAMS;
            open_book_menu(host, player, &book, Some(progress));
        } else if (BTN_TEAM_JOIN_INVITE_BASE..BTN_TEAM_JOIN_INVITE_BASE + 10).contains(&id) {
            let idx = (id - BTN_TEAM_JOIN_INVITE_BASE) as usize;
            let store = load_teams(host);
            let invites = store.pending_invites_for(player.uuid());
            if let Some(team_name) = invites.get(idx) {
                handle_team_join(host, player, team_name);
            }
            progress.current_view = VIEW_TEAMS;
            open_book_menu(host, player, &book, Some(progress));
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
) {
    let [ox, oy] = origin;
    let progress = &snap.progress;
    let pan_x = progress.pan_x;
    let pan_y = progress.pan_y;

    // Canvas backdrop with dotted grid
    draw_box(draw, [ox + CANVAS_X, oy + CANVAS_Y, CANVAS_W, CANVAS_H], COL_BORDER, COL_CANVAS);
    let mut gy = CANVAS_Y + 20.0;
    while gy < CANVAS_Y + CANVAS_H - 6.0 {
        let mut gx = CANVAS_X + 10.0;
        while gx < CANVAS_X + CANVAS_W - 6.0 {
            draw.fill([ox + gx, oy + gy, 1.0, 1.0], COL_CANVAS_DOT);
            gx += 14.0;
        }
        gy += 14.0;
    }

    // Canvas title bar strip
    draw.fill([ox + CANVAS_X + 1.0, oy + CANVAS_Y + 1.0, CANVAS_W - 2.0, 16.0], 0xFF14_1820);
    if let Some(ch) = book.chapter_by_id(chapter_id) {
        let label: String = ch.title.chars().take(19).collect();
        draw.text(&label, [ox + CANVAS_X + 5.0, oy + CANVAS_Y + 5.0], ch.accent_argb, false);
    }

    // Pan buttons
    let pan_btns = [
        (PAN_LEFT_RECT, "<"),
        (PAN_UP_RECT, "^"),
        (PAN_RESET_RECT, "o"),
        (PAN_DOWN_RECT, "v"),
        (PAN_RIGHT_RECT, ">"),
    ];
    for (rect, glyph) in pan_btns {
        let hover = point_in(rect, mouse);
        draw_box(
            draw,
            [ox + rect[0], oy + rect[1], rect[2], rect[3]],
            if hover { COL_CYAN } else { COL_BORDER_BRIGHT },
            if hover { 0xFF22_3347 } else { COL_CARD },
        );
        draw.text(glyph, [ox + rect[0] + 3.0, oy + rect[1] + 2.0], COL_TEXT, false);
    }

    // Pass 1: Clipped dependency connector lines
    let quests = book.chapter_quests(chapter_id);
    for quest in &quests {
        let child_c = node_center(quest, pan_x, pan_y);
        for &dep_id in &quest.deps {
            let Some(parent) = book.quest_by_id(dep_id) else {
                continue;
            };
            if parent.chapter != chapter_id {
                continue;
            }
            let parent_c = node_center(parent, pan_x, pan_y);
            let Some((ca, cb)) = clip_segment_to_canvas(parent_c, child_c) else {
                continue;
            };
            let line_col = match progress.quest_status(book, parent.id) {
                QuestStatus::Completed => COL_EMERALD,
                QuestStatus::ReadyToClaim => COL_GOLD,
                QuestStatus::Available => 0xFF3E_5273,
                QuestStatus::Locked => 0xFF28_2F3D,
            };
            draw_line(draw, [ox + ca[0], oy + ca[1]], [ox + cb[0], oy + cb[1]], 2.2, line_col);
        }
    }

    // Pass 2: Visible quest nodes
    for quest in &quests {
        let rect = node_rect(quest, pan_x, pan_y);
        if !is_node_visible(rect) {
            continue;
        }
        let center = node_center(quest, pan_x, pan_y);
        if !is_point_in_canvas(center) {
            continue;
        }
        let status = progress.quest_status(book, quest.id);
        let (border, fill, _, _) = draw_status_badge(status);
        let selected = progress.selected_quest == quest.id;
        let hovered = point_in(rect, mouse);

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
                draw_diamond(draw, [ox + center[0], oy + center[1]], NODE_SIZE * 0.56, border, fill);
            }
            NodeShape::Circle => {
                draw_box(draw, [ox + rect[0] + 1.0, oy + rect[1], rect[2] - 2.0, rect[3]], border, fill);
                draw_box(draw, [ox + rect[0], oy + rect[1] + 1.0, rect[2], rect[3] - 2.0], border, fill);
                draw.fill([ox + rect[0] + 2.0, oy + rect[1] + 2.0, rect[2] - 4.0, rect[3] - 4.0], fill);
            }
            NodeShape::Square => {
                draw_box(draw, [ox + rect[0], oy + rect[1], rect[2], rect[3]], border, fill);
            }
        }

        draw_item_icon(draw, host, &quest.icon_item, [ox + rect[0] + 4.0, oy + rect[1] + 4.0]);

        match status {
            QuestStatus::ReadyToClaim => {
                draw.fill([ox + rect[0] + rect[2] - 7.0, oy + rect[1] - 2.0, 9.0, 9.0], COL_GOLD);
                draw.text("!", [ox + rect[0] + rect[2] - 4.0, oy + rect[1] - 2.0], 0xFF14_1820, true);
            }
            QuestStatus::Completed => {
                draw.fill([ox + rect[0] + rect[2] - 7.0, oy + rect[1] - 2.0, 9.0, 9.0], COL_EMERALD);
                draw.text("+", [ox + rect[0] + rect[2] - 5.0, oy + rect[1] - 2.0], 0xFF0E_1F18, true);
            }
            _ => {}
        }
    }

    // Right Quest Detail Inspector
    draw_box(draw, [ox + INSP_X, oy + INSP_Y, INSP_W, INSP_H], COL_BORDER, COL_INSPECTOR);
    let Some(spec) = book.quest_by_id(progress.selected_quest) else {
        draw.text("Select a quest", [ox + INSP_X + 20.0, oy + INSP_Y + 88.0], COL_TEXT_DIM, false);
        return;
    };

    let status = progress.quest_status(book, spec.id);
    let (badge_border, badge_fill, badge_text, badge_col) = draw_status_badge(status);

    draw_item_icon(draw, host, &spec.icon_item, [ox + INSP_X + 6.0, oy + INSP_Y + 6.0]);
    let title_lines = wrap_text(&spec.title, 15);
    if let Some(l0) = title_lines.first() {
        draw.text(l0, [ox + INSP_X + 26.0, oy + INSP_Y + 6.0], COL_TEXT, true);
    }
    draw_box(draw, [ox + INSP_X + 26.0, oy + INSP_Y + 18.0, 56.0, 10.0], badge_border, badge_fill);
    draw.text(badge_text, [ox + INSP_X + 30.0, oy + INSP_Y + 19.0], badge_col, false);

    draw.fill([ox + INSP_X + 6.0, oy + INSP_Y + 32.0, INSP_W - 12.0, 1.0], COL_BORDER);

    let mut y = oy + INSP_Y + 37.0;
    for line in wrap_text(&spec.description, 21).into_iter().take(4) {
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
            draw.fill([ox + INSP_X + 8.0, y + 2.0, pfill_w, 5.0], if pct >= 100 { COL_EMERALD } else { COL_BLUE });
        }
    } else {
        for (slot, (item_id, count, _)) in chips.iter().enumerate() {
            let r = task_chip_rect(slot);
            let hovered = point_in(r, mouse);
            draw_box(
                draw,
                [ox + r[0], oy + r[1], r[2], r[3]],
                if hovered { COL_GOLD } else { COL_BORDER_BRIGHT },
                0xFF10_141C,
            );
            draw_item_icon(draw, host, item_id, [ox + r[0] + 2.0, oy + r[1] + 2.0]);
            if *count > 1 {
                let lbl = if *count > 99 { "99+".to_owned() } else { format!("{count}") };
                let tx = ox + r[0] + r[2] - (lbl.len() as f32 * 5.0) - 1.0;
                draw.text(&lbl, [tx, oy + r[1] + 11.0], 0xFFFF_FFFF, true);
            }
        }
        let pbar_w = INSP_W - 16.0;
        let py = oy + INSP_Y + 114.0;
        draw_box(draw, [ox + INSP_X + 7.0, py, pbar_w, 6.0], COL_BORDER, 0xFF10_141C);
        let pfill_w = ((pct as f32 / 100.0) * (pbar_w - 2.0)).clamp(0.0, pbar_w - 2.0);
        if pfill_w > 0.0 {
            draw.fill([ox + INSP_X + 8.0, py + 1.0, pfill_w, 4.0], if pct >= 100 { COL_EMERALD } else { COL_BLUE });
        }
    }

    y = oy + INSP_Y + 124.0;
    draw.text("REWARDS", [ox + INSP_X + 7.0, y], COL_TEXT_DIM, false);
    y += 10.0;
    for line in wrap_text(&spec.reward_hint, 21).into_iter().take(2) {
        draw.text(&line, [ox + INSP_X + 7.0, y], COL_TEXT_MUTED, false);
        y += 9.0;
    }
    draw.text(&format!("+{} Prestige Points", spec.prestige_points), [ox + INSP_X + 7.0, y], COL_GOLD, false);

    let dep_text = if spec.deps.is_empty() {
        "Deps: None".to_owned()
    } else if progress.deps_met(book, spec.id) {
        "Deps: Complete".to_owned()
    } else {
        format!("Deps: Locked ({})", spec.deps.len())
    };
    draw.text(
        &dep_text,
        [ox + INSP_X + 7.0, oy + INSP_Y + 157.0],
        if progress.deps_met(book, spec.id) { COL_EMERALD } else { COL_RED },
        false,
    );

    let [bx, by, bw, bh] = CLAIM_BTN_RECT;
    let (btn_border, btn_bg, btn_label, btn_fg) = match status {
        QuestStatus::ReadyToClaim => (COL_GOLD, 0xFF8C_620A, "Claim Reward", 0xFFFF_FFFF),
        QuestStatus::Completed => (COL_EMERALD, 0xFF1A_4A36, "Claimed", COL_EMERALD),
        QuestStatus::Available => (COL_BORDER_BRIGHT, COL_CARD, "In Progress", COL_TEXT_MUTED),
        QuestStatus::Locked => (COL_BORDER, 0xFF15_1922, "Locked", COL_TEXT_DIM),
    };
    let hovered = point_in(CLAIM_BTN_RECT, mouse) && status == QuestStatus::ReadyToClaim;
    draw_box(
        draw,
        [ox + bx, oy + by, bw, bh],
        if hovered { 0xFFFF_F3B0 } else { btn_border },
        if hovered { 0xFFB0_7D10 } else { btn_bg },
    );
    draw.text(btn_label, [ox + bx + 19.0, oy + by + 5.0], btn_fg, status == QuestStatus::ReadyToClaim);
}

fn draw_perks_view(
    draw: &mut dyn DrawContext,
    host: &dyn ClientHost,
    ox: f32,
    oy: f32,
    snap: &GuiSnapshot,
    mouse: [f32; 2],
) {
    let progress = &snap.progress;
    let page = progress.perks_page as usize;
    let total_pages = PERKS.len().div_ceil(PERKS_PER_PAGE);
    let page_title = if page == 0 {
        "Prestige Perks — Toggles"
    } else {
        "Prestige Perks — Bundles"
    };
    draw.text(page_title, [ox + 114.0, oy + 32.0], COL_GOLD, true);

    draw_box(
        draw,
        [ox + PERK_PREV_RECT[0], oy + PERK_PREV_RECT[1], PERK_PREV_RECT[2], PERK_PREV_RECT[3]],
        if point_in(PERK_PREV_RECT, mouse) { COL_CYAN } else { COL_BORDER_BRIGHT },
        COL_CARD,
    );
    draw.text("<", [ox + PERK_PREV_RECT[0] + 14.0, oy + PERK_PREV_RECT[1] + 3.0], COL_TEXT, false);

    draw_box(
        draw,
        [ox + PERK_NEXT_RECT[0], oy + PERK_NEXT_RECT[1], PERK_NEXT_RECT[2], PERK_NEXT_RECT[3]],
        if point_in(PERK_NEXT_RECT, mouse) { COL_CYAN } else { COL_BORDER_BRIGHT },
        COL_CARD,
    );
    draw.text(">", [ox + PERK_NEXT_RECT[0] + 14.0, oy + PERK_NEXT_RECT[1] + 3.0], COL_TEXT, false);

    draw.text(
        &format!("P{}/{total_pages} | {} PP", page + 1, progress.prestige_points),
        [ox + 356.0, oy + 32.0],
        COL_TEXT_MUTED,
        false,
    );

    let start = page * PERKS_PER_PAGE;
    for (slot, perk) in PERKS.iter().skip(start).take(PERKS_PER_PAGE).enumerate() {
        let rect = perk_rect(slot);
        draw_box(draw, [ox + rect[0], oy + rect[1], rect[2], rect[3]], COL_BORDER, COL_CARD);
        draw_item_icon(draw, host, perk.icon_item, [ox + rect[0] + 6.0, oy + rect[1] + 6.0]);
        draw.text(perk.name, [ox + rect[0] + 25.0, oy + rect[1] + 7.0], COL_TEXT, true);
        draw.text(perk.summary, [ox + rect[0] + 6.0, oy + rect[1] + 24.0], COL_TEXT_MUTED, false);
        draw.text(&format!("{} PP", perk.cost), [ox + rect[0] + 6.0, oy + rect[1] + 36.0], COL_GOLD, false);

        let btn = perk_btn_rect(slot);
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
        let hovered = point_in(btn, mouse);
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
) {
    draw_box(draw, [ox + 112.0, oy + 30.0, 316.0, 52.0], COL_BORDER, COL_CARD);
    if snap.team_name.is_empty() {
        draw.text("Solo Player", [ox + 122.0, oy + 40.0], COL_TEXT, true);
        draw.text("Create or join a team to sync quests & share Prestige Points.", [ox + 122.0, oy + 54.0], COL_TEXT_MUTED, false);
        draw.text("Tip: /qteam create <name>", [ox + 122.0, oy + 66.0], COL_CYAN, false);
    } else {
        draw.text(&format!("Team: {}", snap.team_name), [ox + 122.0, oy + 39.0], COL_CYAN, true);
        let stats = format!(
            "Shared Pool: {} PP  |  Quests: {}/{}",
            snap.progress.prestige_points,
            snap.progress.claimed_count(),
            book.total_quests()
        );
        draw.text(&stats, [ox + 122.0, oy + 53.0], COL_GOLD, false);
        let members = if snap.team_members.is_empty() {
            "Members: -".to_owned()
        } else {
            format!("Members: {}", snap.team_members.join(", "))
        };
        draw.text(&members, [ox + 122.0, oy + 66.0], COL_TEXT_MUTED, false);

        let [lx, ly, lw, lh] = TEAM_LEAVE_BTN;
        let hovered = point_in(TEAM_LEAVE_BTN, mouse);
        draw_box(
            draw,
            [ox + lx, oy + ly, lw, lh],
            if hovered { COL_RED } else { COL_BORDER_BRIGHT },
            if hovered { 0xFF4F_1E1E } else { 0xFF2B_1B1B },
        );
        draw.text("Leave Team", [ox + lx + 10.0, oy + ly + 4.0], COL_RED, false);
    }

    draw_box(draw, [ox + 112.0, oy + 88.0, 316.0, 62.0], COL_BORDER, COL_CARD);
    draw.text("PENDING INVITES", [ox + 122.0, oy + 93.0], COL_TEXT_DIM, false);
    if snap.pending_invites.is_empty() {
        draw.text("No pending team invites.", [ox + 122.0, oy + 112.0], COL_TEXT_MUTED, false);
    } else {
        for (i, inv) in snap.pending_invites.iter().take(2).enumerate() {
            let ry = TEAM_INVITE_START_Y + (i as f32) * (TEAM_INVITE_ROW_H + 3.0);
            draw.text(inv, [ox + 122.0, oy + ry + 3.0], COL_TEXT, false);
            let jr = team_invite_join_rect(i);
            let hovered = point_in(jr, mouse);
            draw_box(
                draw,
                [ox + jr[0], oy + jr[1], jr[2], jr[3]],
                if hovered { COL_EMERALD } else { COL_CYAN },
                if hovered { 0xFF1A_4A36 } else { 0xFF16_3447 },
            );
            draw.text("Join", [ox + jr[0] + 17.0, oy + jr[1] + 4.0], COL_TEXT, false);
        }
    }

    draw_box(draw, [ox + 112.0, oy + 156.0, 316.0, 64.0], COL_BORDER, COL_CARD);
    draw.text("TEAM COMMANDS  (/qteam or /pbteam)", [ox + 122.0, oy + 162.0], COL_TEXT_DIM, false);
    draw.text("/qteam create <name>   - Start a team", [ox + 122.0, oy + 175.0], COL_TEXT_MUTED, false);
    draw.text("/qteam invite <player> - Invite teammate", [ox + 122.0, oy + 187.0], COL_TEXT_MUTED, false);
    draw.text("/qteam join <name>     - Accept invite", [ox + 122.0, oy + 199.0], COL_TEXT_MUTED, false);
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
                    open_book_menu(host, player, &book, Some(p));
                }
                Some("perks") => {
                    let mut p = load_progress(host, player);
                    p.current_view = VIEW_PERKS;
                    open_book_menu(host, player, &book, Some(p));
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
