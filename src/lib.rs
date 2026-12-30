//! FTB Quests-style Progression & Prestige Book mod for Horizon (`MIT`, pure `horizon-mod-api`).
//!
//! Features:
//! - Dark slate-charcoal FTB Quests UI with vertical chapter sidebar, branching node-graph canvas,
//!   dependency connector lines, 4-state quest nodes, real item icons, and a right-side Inspector.
//! - Zero hotbar/inventory bleed-through (`inventory_x/y` and result slot positioned far off-screen).
//! - Customizable chapter/quest ordering & node positions via `config/progression_book-quests.toml`.
//! - Persistent multiplayer Teams (`<world>/horizon-mod-data/progression_book/teams.toml`) with
//!   `/qteam` (alias `/pbteam`), synchronized quest completion, no-dupe team claims, and shared PP.
//! - `/prestige` command family and toggleable/repeatable Prestige Perks shop.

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
    BOOK_ITEM_ID, CHAPTER_COUNT, CHAPTERS, LayoutOverrides, MENU_ID, NodeShape, PERKS,
    PERKS_VIEW_INDEX, PerkKind, QUEST_CONFIG_PATH, QUEST_COUNT, QUESTS, RewardItem,
    TEAMS_VIEW_INDEX, VIEW_COUNT, chapter_quests, quest_by_id,
};
use state::{GuiSnapshot, PerkAction, PlayerProgress, QuestStatus};
use teams::{TEAMS_DATA_PATH, TeamStore};
use ui::{
    BTN_CLAIM_QUEST_BASE, BTN_PERK_BASE, BTN_REFRESH, BTN_SELECT_QUEST_BASE,
    BTN_SIDEBAR_VIEW_BASE, BTN_TEAM_JOIN_INVITE_BASE, BTN_TEAM_LEAVE, CANVAS_H, CANVAS_W, CANVAS_X,
    CANVAS_Y, CLAIM_BTN_RECT, COL_BG, COL_BLUE, COL_BORDER, COL_BORDER_BRIGHT, COL_CANVAS,
    COL_CANVAS_DOT, COL_CARD, COL_CYAN, COL_EMERALD, COL_GOLD, COL_HEADER, COL_INSPECTOR,
    COL_OUTER_SHADOW, COL_RED, COL_SIDEBAR, COL_TEXT, COL_TEXT_DIM, COL_TEXT_MUTED, HEADER_H,
    INSP_H, INSP_W, INSP_X, INSP_Y, NODE_SIZE, PANEL_H, PANEL_W, REFRESH_RECT, SIDEBAR_W,
    TEAM_INVITE_ROW_H, TEAM_INVITE_START_Y, TEAM_LEAVE_BTN, draw_box, draw_diamond, draw_line,
    hit_test, node_center, node_rect, perk_btn_rect, perk_rect, point_in, sidebar_chapter_rect,
    sidebar_perks_rect, sidebar_teams_rect, team_invite_join_rect, wrap_text,
};

// --- Config & Team Persistence Helpers ---

fn load_layout(host: &dyn Host) -> LayoutOverrides {
    let Ok(path) = ConfigPath::new(QUEST_CONFIG_PATH) else {
        return LayoutOverrides::default();
    };
    let Ok(bytes) = host.config_files().read(&path) else {
        return LayoutOverrides::default();
    };
    let Ok(src) = std::str::from_utf8(&bytes) else {
        return LayoutOverrides::default();
    };
    LayoutOverrides::parse_toml(src)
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
    let data = store.to_toml();
    let _ = host.world_data_files().write(&path, data.as_bytes());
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
    let member_uuids: Vec<u128> = team
        .members
        .iter()
        .map(|m| m.uuid)
        .filter(|&u| u != except_uuid)
        .collect();
    for uuid in member_uuids {
        if let Some(mate) = host.player(uuid) {
            let _ = mate.tell(host, Text::literal(message.to_owned()));
        }
    }
}

// --- Progress Storage & Sync ---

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
) -> (PlayerProgress, [u8; QUEST_COUNT], u32) {
    let mut progress = load_progress(host, player);
    let mut store = load_teams(host);
    let uuid = player.uuid();
    let team_name = store.team_of(uuid).map(|t| t.name.clone());

    if let Some(team) = store.team_of(uuid) {
        team.apply_to_progress(&mut progress);
    }

    let counts = count_inventory_items(host, player);
    let (newly_unlocked, percents) =
        progress.evaluate_with(|id| counts.get(id).copied().unwrap_or(0));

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
                "[Progression Book] Unlocked {newly_unlocked} new quest(s)! Open your book to claim rewards."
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

fn give_reward_items(host: &mut dyn ServerHost, player: PlayerRef, items: &[RewardItem]) {
    for reward in items {
        let Ok(ident) = Identifier::parse(reward.item_id) else {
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

fn open_book_menu(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    view_override: Option<usize>,
    selected_override: Option<u8>,
) {
    let (mut progress, percents, _) = scan_player_progress(host, player);
    if let Some(view) = view_override {
        let clamped = view.min(VIEW_COUNT - 1);
        progress.current_view = clamped as u8;
        if clamped < CHAPTER_COUNT && selected_override.is_none() {
            let keep = quest_by_id(progress.selected_quest)
                .is_some_and(|q| q.chapter == clamped);
            if !keep {
                progress.selected_quest = PlayerProgress::default_quest_for_chapter(clamped);
            }
        }
    }
    if let Some(sel) = selected_override
        && (sel as usize) < QUEST_COUNT
    {
        progress.selected_quest = sel;
    }
    save_progress(host, player, &progress);

    let layout = load_layout(host);
    let store = load_teams(host);
    let uuid = player.uuid();
    let (team_name, team_members) = match store.team_of(uuid) {
        Some(t) => (t.name.clone(), t.member_names()),
        None => (String::new(), Vec::new()),
    };
    let pending_invites = store.pending_invites_for(uuid);

    let snapshot = GuiSnapshot::from_parts(
        progress,
        percents,
        &layout,
        team_name,
        team_members,
        pending_invites,
    );

    let Some(menu_key) = host.menu_keys().into_iter().find(|k| k.id(host) == MENU_ID) else {
        return;
    };
    let _ = player.open_mod_menu(
        host,
        menu_key,
        Text::literal("FTB Quests"),
        snapshot.encode(),
        None,
        MenuReplace::InPlace,
    );
}

fn handle_claim(host: &mut dyn ServerHost, player: PlayerRef, quest_id: u8) {
    let (mut progress, _, _) = scan_player_progress(host, player);
    let Some(spec) = quest_by_id(quest_id) else {
        return;
    };
    let layout = load_layout(host);
    let pp_override = Some(layout.quest_prestige_points(spec));
    if let Some(points) = progress.claim(quest_id, pp_override) {
        let (store, team_name) = sync_team_after_mutation(host, player, &progress);
        give_reward_items(host, player, spec.rewards);
        let msg = format!(
            "[Quests] Claimed '{}' (+{} PP). Total: {} PP",
            spec.title, points, progress.prestige_points
        );
        let _ = player.tell(host, Text::literal(msg));
        if let Some(tname) = team_name {
            let who = player_display_name(host, player);
            notify_teammates(
                host,
                &store,
                &tname,
                player.uuid(),
                &format!(
                    "[Quests] {who} claimed '{}' for team '{tname}' (+{} PP pool -> {} PP).",
                    spec.title, points, progress.prestige_points
                ),
            );
        }
    }
    open_book_menu(
        host,
        player,
        Some(progress.current_view as usize),
        Some(quest_id),
    );
}

fn handle_perk_click(host: &mut dyn ServerHost, player: PlayerRef, perk_index: u8) {
    let (mut progress, _, _) = scan_player_progress(host, player);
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
            give_reward_items(host, player, items);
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
    open_book_menu(host, player, Some(PERKS_VIEW_INDEX), None);
}

// --- Team Action Helpers ---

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
                    "[Teams] Joined team '{canonical}'! Quests & Prestige Points are now synced."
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

// --- Client Drawing Helpers ---

fn draw_item_icon(draw: &mut dyn DrawContext, host: &dyn ClientHost, item_id: &str, at: [f32; 2]) {
    if let Ok(ident) = Identifier::parse(item_id)
        && let Some(key) = host.item_key(&ident)
    {
        let _ = draw.item(key, at, 16.0);
    }
}

fn draw_status_badge(status: QuestStatus) -> (u32, u32, &'static str, u32) {
    // Returns (border, fill, label, label_color)
    match status {
        QuestStatus::Locked => (0xFF2B_3240, 0xFF1A_1E27, "LOCKED", COL_TEXT_DIM),
        QuestStatus::Available => (COL_BLUE, 0xFF21_2938, "AVAILABLE", COL_BLUE),
        QuestStatus::ReadyToClaim => (COL_GOLD, 0xFF33_2813, "READY", COL_GOLD),
        QuestStatus::Completed => (COL_EMERALD, 0xFF14_2B22, "DONE", COL_EMERALD),
    }
}

// --- Item Part ---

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
                    open_book_menu(server, player, None, None);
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

// --- Menu Part ---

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
            // Move both the required dummy result slot AND all 36 player inventory/hotbar slots
            // far off-screen so the vanilla hotbar NEVER bleeds through our custom UI.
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
        let layout = load_layout(host);
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        let progress = &snap.progress;
        let view = progress.current_view as usize;

        // Cursor position relative to panel origin for crisp hover states.
        let cursor = host.cursor();
        let mouse = [cursor[0] - ox, cursor[1] - oy];

        // Outer slate-charcoal shell
        draw_box(event.draw, [ox - 1.0, oy - 1.0, PANEL_W + 2.0, PANEL_H + 2.0], COL_OUTER_SHADOW, COL_OUTER_SHADOW);
        draw_box(event.draw, [ox, oy, PANEL_W, PANEL_H], COL_BORDER, COL_BG);

        // Top Header Bar
        event.draw.fill([ox + 1.0, oy + 1.0, PANEL_W - 2.0, HEADER_H - 1.0], COL_HEADER);
        event.draw.fill([ox + 1.0, oy + HEADER_H, PANEL_W - 2.0, 1.0], COL_BORDER);

        // Book Icon + Title
        draw_item_icon(event.draw, host, BOOK_ITEM_ID, [ox + 6.0, oy + 4.0]);
        event.draw.text("Progression Quests", [ox + 26.0, oy + 8.0], COL_TEXT, true);

        // Team chip in header
        let team_chip = if snap.team_name.is_empty() {
            "Solo".to_owned()
        } else {
            format!("Team: {}", snap.team_name)
        };
        let chip_col = if snap.team_name.is_empty() {
            COL_TEXT_DIM
        } else {
            COL_CYAN
        };
        event.draw.text(&team_chip, [ox + 140.0, oy + 8.0], chip_col, false);

        // Prestige Points gold readout + global progress bar
        let pp_text = format!("{} PP", progress.prestige_points);
        event.draw.text(&pp_text, [ox + 242.0, oy + 8.0], COL_GOLD, true);

        let total_done = progress.claimed_count();
        let pct_label = format!("{total_done}/{QUEST_COUNT}");
        event.draw.text(&pct_label, [ox + 294.0, oy + 8.0], COL_EMERALD, false);
        let bar_x = ox + 324.0;
        let bar_y = oy + 10.0;
        let bar_w = 38.0;
        draw_box(event.draw, [bar_x, bar_y, bar_w, 5.0], COL_BORDER, 0xFF10_141C);
        let fill_w = ((total_done as f32 / QUEST_COUNT as f32) * (bar_w - 2.0)).clamp(0.0, bar_w - 2.0);
        if fill_w > 0.0 {
            event.draw.fill([bar_x + 1.0, bar_y + 1.0, fill_w, 3.0], COL_EMERALD);
        }

        // Scan button
        let [rx, ry, rw, rh] = REFRESH_RECT;
        let scan_hover = point_in(REFRESH_RECT, mouse);
        draw_box(
            event.draw,
            [ox + rx, oy + ry, rw, rh],
            if scan_hover { COL_CYAN } else { COL_BORDER_BRIGHT },
            if scan_hover { 0xFF22_3347 } else { COL_CARD },
        );
        event.draw.text("Scan", [ox + rx + 11.0, oy + ry + 3.0], COL_TEXT, false);

        // Left Vertical Chapter Sidebar
        event.draw.fill([ox + 1.0, oy + HEADER_H + 1.0, SIDEBAR_W - 1.0, PANEL_H - HEADER_H - 2.0], COL_SIDEBAR);
        event.draw.fill([ox + SIDEBAR_W, oy + HEADER_H + 1.0, 1.0, PANEL_H - HEADER_H - 2.0], COL_BORDER);
        event.draw.text("CHAPTERS", [ox + 8.0, oy + 26.0], COL_TEXT_DIM, false);

        for (slot, &ch_id_u8) in snap.chapter_order.iter().enumerate().take(CHAPTER_COUNT) {
            let ch_id = ch_id_u8 as usize;
            let Some(ch) = CHAPTERS.get(ch_id) else {
                continue;
            };
            let rect = sidebar_chapter_rect(slot);
            let active = view == ch_id;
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
            // Left accent stripe
            event.draw.fill([ox + rect[0] + 1.0, oy + rect[1] + 1.0, 3.0, rect[3] - 2.0], ch.accent_argb);

            draw_item_icon(event.draw, host, ch.icon_item, [ox + rect[0] + 6.0, oy + rect[1] + 6.0]);

            let done = progress.chapter_completed_count(ch_id);
            let total = chapter_quests(ch_id).count() as u32;
            let ready = progress.chapter_ready_count(ch_id);
            event.draw.text(
                ch.short_tab,
                [ox + rect[0] + 24.0, oy + rect[1] + 5.0],
                if active { COL_TEXT } else { COL_TEXT_MUTED },
                active,
            );
            let prog_txt = format!("{done}/{total}");
            event.draw.text(&prog_txt, [ox + rect[0] + 24.0, oy + rect[1] + 16.0], COL_TEXT_DIM, false);

            // Mini chapter progress bar
            let px = ox + rect[0] + 44.0;
            let py = oy + rect[1] + 19.0;
            let pw = 40.0;
            event.draw.fill([px, py, pw, 3.0], 0xFF10_141C);
            let fw = ((done as f32 / total.max(1) as f32) * pw).clamp(0.0, pw);
            if fw > 0.0 {
                event.draw.fill([px, py, fw, 3.0], ch.accent_argb);
            }

            // Ready-to-claim badge
            if ready > 0 {
                event.draw.fill([ox + rect[0] + rect[2] - 11.0, oy + rect[1] + 3.0, 8.0, 9.0], COL_GOLD);
                event.draw.text("!", [ox + rect[0] + rect[2] - 8.0, oy + rect[1] + 3.0], 0xFF14_1820, true);
            }
        }

        // Divider above bottom utility buttons
        event.draw.fill([ox + 8.0, oy + 160.0, SIDEBAR_W - 16.0, 1.0], COL_BORDER);

        // Prestige button
        let pr = sidebar_perks_rect();
        let pr_active = view == PERKS_VIEW_INDEX;
        let pr_hover = point_in(pr, mouse);
        draw_box(
            event.draw,
            [ox + pr[0], oy + pr[1], pr[2], pr[3]],
            if pr_active { COL_GOLD } else if pr_hover { COL_BORDER_BRIGHT } else { COL_BORDER },
            if pr_active { 0xFF33_2813 } else { COL_CARD },
        );
        draw_item_icon(event.draw, host, "minecraft:nether_star", [ox + pr[0] + 5.0, oy + pr[1] + 3.0]);
        event.draw.text(
            "Prestige",
            [ox + pr[0] + 24.0, oy + pr[1] + 7.0],
            if pr_active { COL_GOLD } else { COL_TEXT },
            pr_active,
        );

        // Teams button
        let tr = sidebar_teams_rect();
        let tr_active = view == TEAMS_VIEW_INDEX;
        let tr_hover = point_in(tr, mouse);
        draw_box(
            event.draw,
            [ox + tr[0], oy + tr[1], tr[2], tr[3]],
            if tr_active { COL_CYAN } else if tr_hover { COL_BORDER_BRIGHT } else { COL_BORDER },
            if tr_active { 0xFF16_2C3A } else { COL_CARD },
        );
        draw_item_icon(event.draw, host, "minecraft:white_banner", [ox + tr[0] + 5.0, oy + tr[1] + 3.0]);
        event.draw.text(
            "Teams",
            [ox + tr[0] + 24.0, oy + tr[1] + 7.0],
            if tr_active { COL_CYAN } else { COL_TEXT },
            tr_active,
        );
        if !snap.pending_invites.is_empty() {
            event.draw.fill([ox + tr[0] + tr[2] - 11.0, oy + tr[1] + 6.0, 8.0, 9.0], COL_CYAN);
            event.draw.text("!", [ox + tr[0] + tr[2] - 8.0, oy + tr[1] + 6.0], 0xFF14_1820, true);
        }

        // Main content area
        if view == PERKS_VIEW_INDEX {
            draw_perks_view(event.draw, host, ox, oy, &snap, mouse);
        } else if view == TEAMS_VIEW_INDEX {
            draw_teams_view(event.draw, ox, oy, &snap, mouse);
        } else {
            draw_quest_graph_view(event.draw, host, [ox, oy], view, &snap, &layout, mouse);
        }

        // Bottom subtle status bar
        let footer = match view {
            PERKS_VIEW_INDEX => "Toggle perks persist across deaths & logins. Team PP is shared.",
            TEAMS_VIEW_INDEX => "Use /qteam (or /pbteam) to create, invite, join, or inspect teams.",
            _ => "Click any node to inspect. Amber '!' = ready to claim.",
        };
        event.draw.text(footer, [ox + 110.0, oy + PANEL_H - 12.0], COL_TEXT_DIM, false);
    }

    fn menu_screen_click(
        &self,
        host: &dyn ClientHost,
        event: &mut MenuScreenClickEvent<'_>,
    ) -> Option<i32> {
        let layout = load_layout(host);
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        hit_test(&snap, &layout, event.at)
    }

    fn menu_screen_tooltip(&self, host: &dyn ClientHost, event: &mut MenuScreenTooltipEvent<'_>) {
        let layout = load_layout(host);
        let snap = host
            .screen_extra_data()
            .and_then(|b| GuiSnapshot::decode(&b))
            .unwrap_or_default();
        let view = snap.progress.current_view as usize;

        if point_in(REFRESH_RECT, event.at) {
            event.lines.push("Scan inventory for completed quests".to_owned());
            return;
        }
        if view == PERKS_VIEW_INDEX {
            for perk in &PERKS {
                if point_in(perk_rect(perk.index as usize), event.at) {
                    event.lines.push(perk.name.to_owned());
                    event.lines.push(perk.summary.to_owned());
                    event.lines.push(format!("Cost: {} PP", perk.cost));
                    return;
                }
            }
            return;
        }
        if view < CHAPTER_COUNT {
            for quest in chapter_quests(view) {
                if point_in(node_rect(quest, &layout), event.at) {
                    let status = snap.progress.quest_status(quest.id);
                    let tag = draw_status_badge(status).2;
                    event.lines.push(format!("{} [{}]", quest.title, tag));
                    event.lines.push(format!("Task: {}", quest.task_label));
                    event.lines.push(format!(
                        "Reward: {} (+{} PP)",
                        quest.reward_hint,
                        layout.quest_prestige_points(quest)
                    ));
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
        let id = event.context.id;
        if id == BTN_REFRESH {
            let (progress, _, newly) = scan_player_progress(host, player);
            if newly == 0 {
                let _ = player.tell(
                    host,
                    Text::literal("[Progression Book] Inventory scanned — no new quests yet."),
                );
            }
            open_book_menu(host, player, Some(progress.current_view as usize), None);
        } else if (BTN_SIDEBAR_VIEW_BASE..BTN_SIDEBAR_VIEW_BASE + VIEW_COUNT as i32).contains(&id) {
            let view = (id - BTN_SIDEBAR_VIEW_BASE) as usize;
            open_book_menu(host, player, Some(view), None);
        } else if (BTN_SELECT_QUEST_BASE..BTN_SELECT_QUEST_BASE + QUEST_COUNT as i32).contains(&id) {
            let quest_id = (id - BTN_SELECT_QUEST_BASE) as u8;
            let chapter = quest_by_id(quest_id).map(|q| q.chapter);
            open_book_menu(host, player, chapter, Some(quest_id));
        } else if (BTN_CLAIM_QUEST_BASE..BTN_CLAIM_QUEST_BASE + QUEST_COUNT as i32).contains(&id) {
            handle_claim(host, player, (id - BTN_CLAIM_QUEST_BASE) as u8);
        } else if (BTN_PERK_BASE..BTN_PERK_BASE + PERKS.len() as i32).contains(&id) {
            handle_perk_click(host, player, (id - BTN_PERK_BASE) as u8);
        } else if id == BTN_TEAM_LEAVE {
            handle_team_leave(host, player);
            open_book_menu(host, player, Some(TEAMS_VIEW_INDEX), None);
        } else if (BTN_TEAM_JOIN_INVITE_BASE..BTN_TEAM_JOIN_INVITE_BASE + 6).contains(&id) {
            let idx = (id - BTN_TEAM_JOIN_INVITE_BASE) as usize;
            let store = load_teams(host);
            let invites = store.pending_invites_for(player.uuid());
            if let Some(team_name) = invites.get(idx) {
                handle_team_join(host, player, team_name);
            }
            open_book_menu(host, player, Some(TEAMS_VIEW_INDEX), None);
        }
    }
}

fn draw_quest_graph_view(
    draw: &mut dyn DrawContext,
    host: &dyn ClientHost,
    origin: [f32; 2],
    chapter_id: usize,
    snap: &GuiSnapshot,
    layout: &LayoutOverrides,
    mouse: [f32; 2],
) {
    let [ox, oy] = origin;
    let progress = &snap.progress;

    // Quest Canvas with subtle dotted FTB Quests grid
    draw_box(draw, [ox + CANVAS_X, oy + CANVAS_Y, CANVAS_W, CANVAS_H], COL_BORDER, COL_CANVAS);
    let mut gy = CANVAS_Y + 10.0;
    while gy < CANVAS_Y + CANVAS_H - 6.0 {
        let mut gx = CANVAS_X + 10.0;
        while gx < CANVAS_X + CANVAS_W - 6.0 {
            draw.fill([ox + gx, oy + gy, 1.0, 1.0], COL_CANVAS_DOT);
            gx += 14.0;
        }
        gy += 14.0;
    }

    // Subtle chapter title overlay inside canvas top-left
    if let Some(ch) = CHAPTERS.get(chapter_id) {
        draw.text(ch.title, [ox + CANVAS_X + 6.0, oy + CANVAS_Y + 5.0], ch.accent_argb, false);
    }

    // Pass 1: Draw dependency connector lines behind nodes
    for quest in chapter_quests(chapter_id) {
        let child_c = node_center(quest, layout);
        for &dep_id in quest.deps {
            let Some(parent) = quest_by_id(dep_id) else {
                continue;
            };
            if parent.chapter != chapter_id {
                continue;
            }
            let parent_c = node_center(parent, layout);
            let line_col = match progress.quest_status(parent.id) {
                QuestStatus::Completed => COL_EMERALD,
                QuestStatus::ReadyToClaim => COL_GOLD,
                QuestStatus::Available => 0xFF3E_5273,
                QuestStatus::Locked => 0xFF28_2F3D,
            };
            draw_line(
                draw,
                [ox + parent_c[0], oy + parent_c[1]],
                [ox + child_c[0], oy + child_c[1]],
                2.5,
                line_col,
            );
        }
    }

    // Pass 2: Draw quest nodes
    for quest in chapter_quests(chapter_id) {
        let rect = node_rect(quest, layout);
        let center = node_center(quest, layout);
        let status = progress.quest_status(quest.id);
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
                // Crisp chamfered oct-node for circular FTB Quests style
                draw_box(draw, [ox + rect[0] + 1.0, oy + rect[1], rect[2] - 2.0, rect[3]], border, fill);
                draw_box(draw, [ox + rect[0], oy + rect[1] + 1.0, rect[2], rect[3] - 2.0], border, fill);
                draw.fill([ox + rect[0] + 2.0, oy + rect[1] + 2.0, rect[2] - 4.0, rect[3] - 4.0], fill);
            }
            NodeShape::Square => {
                draw_box(draw, [ox + rect[0], oy + rect[1], rect[2], rect[3]], border, fill);
            }
        }

        // Real MC item icon centered inside node
        draw_item_icon(draw, host, quest.icon_item, [ox + rect[0] + 5.0, oy + rect[1] + 5.0]);

        // Status corner badge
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
    let Some(spec) = quest_by_id(progress.selected_quest) else {
        draw.text("Select a quest", [ox + INSP_X + 18.0, oy + INSP_Y + 80.0], COL_TEXT_DIM, false);
        return;
    };

    let status = progress.quest_status(spec.id);
    let (badge_border, badge_fill, badge_text, badge_col) = draw_status_badge(status);

    // Inspector header with icon + title
    draw_item_icon(draw, host, spec.icon_item, [ox + INSP_X + 6.0, oy + INSP_Y + 6.0]);
    draw.text(spec.title, [ox + INSP_X + 26.0, oy + INSP_Y + 7.0], COL_TEXT, true);
    draw_box(
        draw,
        [ox + INSP_X + 26.0, oy + INSP_Y + 18.0, 56.0, 10.0],
        badge_border,
        badge_fill,
    );
    draw.text(badge_text, [ox + INSP_X + 30.0, oy + INSP_Y + 19.0], badge_col, false);

    draw.fill([ox + INSP_X + 6.0, oy + INSP_Y + 32.0, INSP_W - 12.0, 1.0], COL_BORDER);

    // Description (wrapped cleanly)
    let mut y = oy + INSP_Y + 37.0;
    for line in wrap_text(spec.description, 20).into_iter().take(3) {
        draw.text(&line, [ox + INSP_X + 7.0, y], COL_TEXT_MUTED, false);
        y += 10.0;
    }

    // Tasks section with progress bar
    y = oy + INSP_Y + 72.0;
    draw.text("TASK", [ox + INSP_X + 7.0, y], COL_TEXT_DIM, false);
    y += 10.0;
    draw.text(spec.task_label, [ox + INSP_X + 7.0, y], COL_TEXT, false);
    y += 11.0;
    let pct = snap.task_percents.get(spec.id as usize).copied().unwrap_or(0);
    let pbar_w = INSP_W - 16.0;
    draw_box(draw, [ox + INSP_X + 7.0, y, pbar_w, 7.0], COL_BORDER, 0xFF10_141C);
    let pfill_w = ((pct as f32 / 100.0) * (pbar_w - 2.0)).clamp(0.0, pbar_w - 2.0);
    if pfill_w > 0.0 {
        let pcol = if pct >= 100 { COL_EMERALD } else { COL_BLUE };
        draw.fill([ox + INSP_X + 8.0, y + 1.0, pfill_w, 5.0], pcol);
    }
    let pct_str = format!("{pct}%");
    draw.text(&pct_str, [ox + INSP_X + INSP_W - 28.0, y - 20.0], COL_CYAN, false);

    // Rewards section
    y = oy + INSP_Y + 106.0;
    draw.text("REWARDS", [ox + INSP_X + 7.0, y], COL_TEXT_DIM, false);
    y += 10.0;
    draw.text(spec.reward_hint, [ox + INSP_X + 7.0, y], COL_TEXT_MUTED, false);
    y += 10.0;
    let pp_reward = format!("+{} Prestige Points", layout.quest_prestige_points(spec));
    draw.text(&pp_reward, [ox + INSP_X + 7.0, y], COL_GOLD, false);

    // Dependencies status
    y = oy + INSP_Y + 138.0;
    let dep_text = if spec.deps.is_empty() {
        "Deps: None".to_owned()
    } else if progress.deps_met(spec.id) {
        "Deps: Complete".to_owned()
    } else {
        "Deps: Locked".to_owned()
    };
    let dep_col = if progress.deps_met(spec.id) {
        COL_EMERALD
    } else {
        COL_RED
    };
    draw.text(&dep_text, [ox + INSP_X + 7.0, y], dep_col, false);

    // Claim button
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
    draw.text(btn_label, [ox + bx + 18.0, oy + by + 5.0], btn_fg, status == QuestStatus::ReadyToClaim);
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
    draw.text("Prestige Perks Shop", [ox + 114.0, oy + 31.0], COL_GOLD, true);
    let bal = format!("Pool: {} PP", progress.prestige_points);
    draw.text(&bal, [ox + 344.0, oy + 31.0], COL_TEXT_MUTED, false);

    for perk in &PERKS {
        let idx = perk.index as usize;
        let rect = perk_rect(idx);
        draw_box(draw, [ox + rect[0], oy + rect[1], rect[2], rect[3]], COL_BORDER, COL_CARD);

        let icon = match perk.kind {
            PerkKind::ToggleEffect { bit: 0, .. } => "minecraft:golden_pickaxe",
            PerkKind::ToggleEffect { bit: 1, .. } => "minecraft:sugar",
            PerkKind::ToggleEffect { .. } => "minecraft:golden_carrot",
            PerkKind::Bundle { .. } => "minecraft:chest",
        };
        draw_item_icon(draw, host, icon, [ox + rect[0] + 6.0, oy + rect[1] + 6.0]);
        draw.text(perk.name, [ox + rect[0] + 25.0, oy + rect[1] + 7.0], COL_TEXT, true);
        draw.text(perk.summary, [ox + rect[0] + 6.0, oy + rect[1] + 24.0], COL_TEXT_MUTED, false);
        let cost = format!("{} PP", perk.cost);
        draw.text(&cost, [ox + rect[0] + 6.0, oy + rect[1] + 35.0], COL_GOLD, false);

        let btn = perk_btn_rect(idx);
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
        draw.text(label, [ox + btn[0] + 10.0, oy + btn[1] + 4.0], COL_TEXT, false);
    }
}

fn draw_teams_view(
    draw: &mut dyn DrawContext,
    ox: f32,
    oy: f32,
    snap: &GuiSnapshot,
    mouse: [f32; 2],
) {
    // Current Team Card
    draw_box(draw, [ox + 112.0, oy + 30.0, 302.0, 52.0], COL_BORDER, COL_CARD);
    if snap.team_name.is_empty() {
        draw.text("Solo Player", [ox + 122.0, oy + 40.0], COL_TEXT, true);
        draw.text(
            "Create or join a team to sync quests & share Prestige Points.",
            [ox + 122.0, oy + 54.0],
            COL_TEXT_MUTED,
            false,
        );
        draw.text(
            "Tip: /qteam create <name>",
            [ox + 122.0, oy + 66.0],
            COL_CYAN,
            false,
        );
    } else {
        draw.text(
            &format!("Team: {}", snap.team_name),
            [ox + 122.0, oy + 39.0],
            COL_CYAN,
            true,
        );
        let stats = format!(
            "Shared Pool: {} PP  |  Quests: {}/{}",
            snap.progress.prestige_points,
            snap.progress.claimed_count(),
            QUEST_COUNT
        );
        draw.text(&stats, [ox + 122.0, oy + 53.0], COL_GOLD, false);
        let members_line = if snap.team_members.is_empty() {
            "Members: —".to_owned()
        } else {
            format!("Members: {}", snap.team_members.join(", "))
        };
        draw.text(&members_line, [ox + 122.0, oy + 66.0], COL_TEXT_MUTED, false);

        // Leave Team button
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

    // Pending Invites Card
    draw_box(draw, [ox + 112.0, oy + 88.0, 302.0, 56.0], COL_BORDER, COL_CARD);
    draw.text("PENDING INVITES", [ox + 122.0, oy + 93.0], COL_TEXT_DIM, false);
    if snap.pending_invites.is_empty() {
        draw.text("No pending team invites.", [ox + 122.0, oy + 110.0], COL_TEXT_MUTED, false);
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

    // Command Reference Card
    draw_box(draw, [ox + 112.0, oy + 150.0, 302.0, 58.0], COL_BORDER, COL_CARD);
    draw.text("TEAM COMMANDS  (/qteam or /pbteam)", [ox + 122.0, oy + 156.0], COL_TEXT_DIM, false);
    draw.text("/qteam create <name>   - Start a team", [ox + 122.0, oy + 168.0], COL_TEXT_MUTED, false);
    draw.text("/qteam invite <player> - Invite teammate", [ox + 122.0, oy + 179.0], COL_TEXT_MUTED, false);
    draw.text("/qteam join <name>     - Accept invite", [ox + 122.0, oy + 190.0], COL_TEXT_MUTED, false);
    draw.text("/qteam leave | info", [ox + 286.0, oy + 190.0], COL_TEXT_MUTED, false);
}

// --- Mod Entrypoint ---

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
        // Prestige commands (unchanged)
        event.commands.push(Command::new("prestige"));
        event.commands.push(Command::new("prestige points"));
        event.commands.push(Command::new("prestige open"));
        event.commands.push(Command::new("prestige perks"));

        // Team commands — use /qteam and /pbteam to avoid colliding with vanilla scoreboard /team.
        event.commands.push(Command::new("qteam").alias("pbteam"));
        event
            .commands
            .push(Command::new("qteam create <name:word>").alias("pbteam"));
        event
            .commands
            .push(Command::new("qteam invite <player:player>").alias("pbteam"));
        event
            .commands
            .push(Command::new("qteam join <name:word>").alias("pbteam"));
        event
            .commands
            .push(Command::new("qteam leave").alias("pbteam"));
        event
            .commands
            .push(Command::new("qteam info").alias("pbteam"));
    }

    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        let Some(root) = event.command.literals.first().map(String::as_str) else {
            return Flow::Continue;
        };

        if root == "prestige" {
            let Some(player) = event.command.player() else {
                return Flow::Cancel;
            };
            let sub = event.command.literals.get(1).map(String::as_str);
            match sub {
                Some("open") => open_book_menu(host, player, Some(0), None),
                Some("perks") => open_book_menu(host, player, Some(PERKS_VIEW_INDEX), None),
                _ => {
                    let (progress, _, _) = scan_player_progress(host, player);
                    let _ = player.tell(
                        host,
                        Text::literal(format!(
                            "[Prestige] Balance: {} PP | Claimed: {}/{} | Ready: {} (use /prestige open or /prestige perks)",
                            progress.prestige_points,
                            progress.claimed_count(),
                            QUESTS.len(),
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
                        let _ = player.tell(
                            host,
                            Text::literal("[Teams] Usage: /qteam create <name>"),
                        );
                        return Flow::Cancel;
                    };
                    let mut store = load_teams(host);
                    let (progress, _, _) = scan_player_progress(host, player);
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
                        let _ = player.tell(
                            host,
                            Text::literal("[Teams] Usage: /qteam invite <player>"),
                        );
                        return Flow::Cancel;
                    };
                    let target = *target;
                    let target_name = player_display_name(host, target);
                    let mut store = load_teams(host);
                    match store.invite_player(player.uuid(), target.uuid(), &target_name) {
                        Ok(team_name) => {
                            save_teams(host, &store);
                            let _ = player.tell(
                                host,
                                Text::literal(format!(
                                    "[Teams] Invited {target_name} to '{team_name}'."
                                )),
                            );
                            let inviter = player_display_name(host, player);
                            let _ = target.tell(
                                host,
                                Text::literal(format!(
                                    "[Teams] {inviter} invited you to team '{team_name}'! Type /qteam join {team_name} or open your book."
                                )),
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
                        let _ = player.tell(
                            host,
                            Text::literal("[Teams] Usage: /qteam join <name>"),
                        );
                        return Flow::Cancel;
                    };
                    handle_team_join(host, player, name);
                }
                Some("leave") => {
                    handle_team_leave(host, player);
                }
                _ => {
                    let store = load_teams(host);
                    if let Some(team) = store.team_of(player.uuid()) {
                        let _ = player.tell(
                            host,
                            Text::literal(format!(
                                "[Teams] Team '{}' | Pool: {} PP | Quests: {}/{} | Members: {}",
                                team.name,
                                team.prestige_points,
                                team.claimed_mask.count_ones(),
                                QUEST_COUNT,
                                team.member_names().join(", ")
                            )),
                        );
                    } else {
                        let invites = store.pending_invites_for(player.uuid());
                        let inv_hint = if invites.is_empty() {
                            "No pending invites.".to_owned()
                        } else {
                            format!("Pending invites: {}", invites.join(", "))
                        };
                        let _ = player.tell(
                            host,
                            Text::literal(format!(
                                "[Teams] You are solo. Use /qteam create <name>. {inv_hint}"
                            )),
                        );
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
        let (mut progress, _, _) = scan_player_progress(host, player);
        if !progress.starter_given {
            progress.starter_given = true;
            save_progress(host, player, &progress);
            give_reward_items(
                host,
                player,
                &[RewardItem {
                    item_id: BOOK_ITEM_ID,
                    count: 1,
                }],
            );
            let _ = player.tell(
                host,
                Text::literal(
                    "[Progression Book] Welcome! Right-click your Progression Book to open FTB Quests.",
                ),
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
            let _ = scan_player_progress(host, player);
        }
    }

    fn item_picked_up_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut ItemPickedUpPostEvent<'_>,
    ) {
        if let Some(player) = host.player(event.player) {
            let _ = scan_player_progress(host, player);
        }
    }
}
