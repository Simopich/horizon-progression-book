//! FTB Quests-inspired layout geometry, dark slate palette, drawing helpers, and hit-testing.

use mod_api::DrawContext;

use crate::config::{
    CHAPTER_COUNT, LayoutOverrides, PERKS, PERKS_VIEW_INDEX, QuestSpec, TEAMS_VIEW_INDEX,
    chapter_quests,
};
use crate::state::GuiSnapshot;

// Spacious widescreen FTB Quests panel dimensions.
pub const PANEL_W: f32 = 420.0;
pub const PANEL_H: f32 = 228.0;

// Modern FTB Quests dark slate-charcoal palette.
pub const COL_OUTER_SHADOW: u32 = 0xFF0B_0E14;
pub const COL_BORDER: u32 = 0xFF2E_3543;
pub const COL_BORDER_BRIGHT: u32 = 0xFF42_4D61;
pub const COL_BG: u32 = 0xFF1A_1E26;
pub const COL_SIDEBAR: u32 = 0xFF14_1820;
pub const COL_HEADER: u32 = 0xFF14_1820;
pub const COL_CANVAS: u32 = 0xFF16_1A22;
pub const COL_CANVAS_DOT: u32 = 0xFF23_2936;
pub const COL_INSPECTOR: u32 = 0xFF1B_202B;
pub const COL_CARD: u32 = 0xFF1E_2430;
pub const COL_CARD_HOVER: u32 = 0xFF25_2D3C;

pub const COL_TEXT: u32 = 0xFFE6_ECF5;
pub const COL_TEXT_MUTED: u32 = 0xFF8C_96A8;
pub const COL_TEXT_DIM: u32 = 0xFF5F_6878;
pub const COL_GOLD: u32 = 0xFFFB_BF24;
pub const COL_EMERALD: u32 = 0xFF34_D399;
pub const COL_BLUE: u32 = 0xFF60_A5FA;
pub const COL_CYAN: u32 = 0xFF38_BDF8;
pub const COL_RED: u32 = 0xFFF8_7171;

// Header bar
pub const HEADER_H: f32 = 24.0;
pub const REFRESH_RECT: [f32; 4] = [368.0, 5.0, 44.0, 14.0];

// Left vertical chapter sidebar
pub const SIDEBAR_W: f32 = 104.0;
pub const SIDEBAR_ITEM_X: f32 = 6.0;
pub const SIDEBAR_ITEM_W: f32 = 92.0;
pub const SIDEBAR_ITEM_H: f32 = 28.0;
pub const SIDEBAR_CHAPTER_Y: f32 = 34.0;
pub const SIDEBAR_CHAPTER_GAP: f32 = 3.0;
pub const SIDEBAR_UTIL_Y: f32 = 166.0;
pub const SIDEBAR_UTIL_H: f32 = 22.0;

// Quest node-graph canvas (middle column)
pub const CANVAS_X: f32 = 108.0;
pub const CANVAS_Y: f32 = 28.0;
pub const CANVAS_W: f32 = 176.0;
pub const CANVAS_H: f32 = 180.0;
pub const NODE_SIZE: f32 = 26.0;

// Right quest detail inspector
pub const INSP_X: f32 = 288.0;
pub const INSP_Y: f32 = 28.0;
pub const INSP_W: f32 = 126.0;
pub const INSP_H: f32 = 180.0;
pub const CLAIM_BTN_RECT: [f32; 4] = [INSP_X + 8.0, INSP_Y + INSP_H - 26.0, INSP_W - 16.0, 18.0];

// Prestige Perks grid (2 columns x 3 rows, fills canvas+inspector area)
pub const PERK_AREA_X: f32 = 112.0;
pub const PERK_AREA_Y: f32 = 46.0;
pub const PERK_W: f32 = 147.0;
pub const PERK_H: f32 = 48.0;
pub const PERK_COL_GAP: f32 = 6.0;
pub const PERK_ROW_GAP: f32 = 5.0;
pub const PERK_BTN_W: f32 = 58.0;
pub const PERK_BTN_H: f32 = 16.0;

// Teams panel actions
pub const TEAM_LEAVE_BTN: [f32; 4] = [332.0, 38.0, 74.0, 16.0];
pub const TEAM_INVITE_JOIN_X: f32 = 352.0;
pub const TEAM_INVITE_JOIN_W: f32 = 54.0;
pub const TEAM_INVITE_ROW_H: f32 = 18.0;
pub const TEAM_INVITE_START_Y: f32 = 104.0;

// Button IDs sent via ContainerButtonClick from client to server.
pub const BTN_SIDEBAR_VIEW_BASE: i32 = 100; // 100..=105 (0..3 chapters, 4 perks, 5 teams)
pub const BTN_SELECT_QUEST_BASE: i32 = 150; // 150..=165 (quest id 0..=15)
pub const BTN_CLAIM_QUEST_BASE: i32 = 200; // 200..=215 (quest id 0..=15)
pub const BTN_PERK_BASE: i32 = 300; // 300..=305 (perk index 0..=5)
pub const BTN_REFRESH: i32 = 400; // Rescan inventory
pub const BTN_TEAM_LEAVE: i32 = 410; // Leave current team
pub const BTN_TEAM_JOIN_INVITE_BASE: i32 = 420; // 420..=425 (index in pending_invites)

pub fn sidebar_chapter_rect(display_slot: usize) -> [f32; 4] {
    [
        SIDEBAR_ITEM_X,
        SIDEBAR_CHAPTER_Y + (display_slot as f32) * (SIDEBAR_ITEM_H + SIDEBAR_CHAPTER_GAP),
        SIDEBAR_ITEM_W,
        SIDEBAR_ITEM_H,
    ]
}

pub fn sidebar_perks_rect() -> [f32; 4] {
    [SIDEBAR_ITEM_X, SIDEBAR_UTIL_Y, SIDEBAR_ITEM_W, SIDEBAR_UTIL_H]
}

pub fn sidebar_teams_rect() -> [f32; 4] {
    [
        SIDEBAR_ITEM_X,
        SIDEBAR_UTIL_Y + SIDEBAR_UTIL_H + 4.0,
        SIDEBAR_ITEM_W,
        SIDEBAR_UTIL_H,
    ]
}

pub fn node_rect(quest: &QuestSpec, layout: &LayoutOverrides) -> [f32; 4] {
    let [qx, qy] = layout.quest_pos(quest);
    [CANVAS_X + qx, CANVAS_Y + qy, NODE_SIZE, NODE_SIZE]
}

pub fn node_center(quest: &QuestSpec, layout: &LayoutOverrides) -> [f32; 2] {
    let [nx, ny, nw, nh] = node_rect(quest, layout);
    [nx + nw * 0.5, ny + nh * 0.5]
}

pub fn perk_rect(index: usize) -> [f32; 4] {
    let col = (index % 2) as f32;
    let row = (index / 2) as f32;
    [
        PERK_AREA_X + col * (PERK_W + PERK_COL_GAP),
        PERK_AREA_Y + row * (PERK_H + PERK_ROW_GAP),
        PERK_W,
        PERK_H,
    ]
}

pub fn perk_btn_rect(index: usize) -> [f32; 4] {
    let [px, py, pw, ph] = perk_rect(index);
    [
        px + pw - PERK_BTN_W - 6.0,
        py + ph - PERK_BTN_H - 6.0,
        PERK_BTN_W,
        PERK_BTN_H,
    ]
}

pub fn team_invite_join_rect(index: usize) -> [f32; 4] {
    [
        TEAM_INVITE_JOIN_X,
        TEAM_INVITE_START_Y + (index as f32) * (TEAM_INVITE_ROW_H + 3.0),
        TEAM_INVITE_JOIN_W,
        15.0,
    ]
}

pub fn point_in(rect: [f32; 4], at: [f32; 2]) -> bool {
    let [x, y, w, h] = rect;
    let [mx, my] = at;
    mx >= x && mx <= x + w && my >= y && my <= y + h
}

/// Draws a crisp 1px-bordered filled rectangle.
pub fn draw_box(draw: &mut dyn DrawContext, rect: [f32; 4], border: u32, fill: u32) {
    let [x, y, w, h] = rect;
    draw.fill([x, y, w, h], border);
    if w > 2.0 && h > 2.0 {
        draw.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], fill);
    }
}

/// Draws a thick anti-clipped line segment between `a` and `b` using a quad.
pub fn draw_line(draw: &mut dyn DrawContext, a: [f32; 2], b: [f32; 2], thickness: f32, color: u32) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.5 {
        return;
    }
    let half = thickness * 0.5;
    let nx = -dy / len * half;
    let ny = dx / len * half;
    draw.quad(
        [
            [a[0] + nx, a[1] + ny],
            [b[0] + nx, b[1] + ny],
            [b[0] - nx, b[1] - ny],
            [a[0] - nx, a[1] - ny],
        ],
        color,
    );
}

/// Draws a diamond-shaped outline + fill for capstone FTB Quests nodes.
pub fn draw_diamond(draw: &mut dyn DrawContext, center: [f32; 2], radius: f32, border: u32, fill: u32) {
    let [cx, cy] = center;
    draw.quad(
        [
            [cx, cy - radius],
            [cx + radius, cy],
            [cx, cy + radius],
            [cx - radius, cy],
        ],
        border,
    );
    let r = (radius - 2.0).max(1.0);
    draw.quad(
        [
            [cx, cy - r],
            [cx + r, cy],
            [cx, cy + r],
            [cx - r, cy],
        ],
        fill,
    );
}

/// Simple character-count word wrapper for the compact right-hand quest inspector.
pub fn wrap_text(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let next_len = if cur.is_empty() {
            word.len()
        } else {
            cur.len() + 1 + word.len()
        };
        if next_len > max_chars && !cur.is_empty() {
            lines.push(cur);
            cur = word.to_owned();
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Resolves a panel-relative click coordinate `at` into a server button ID.
pub fn hit_test(snapshot: &GuiSnapshot, layout: &LayoutOverrides, at: [f32; 2]) -> Option<i32> {
    if point_in(REFRESH_RECT, at) {
        return Some(BTN_REFRESH);
    }

    // Sidebar chapters (in configured display order)
    for (slot, &ch_id) in snapshot.chapter_order.iter().enumerate().take(CHAPTER_COUNT) {
        if point_in(sidebar_chapter_rect(slot), at) {
            return Some(BTN_SIDEBAR_VIEW_BASE + ch_id as i32);
        }
    }
    if point_in(sidebar_perks_rect(), at) {
        return Some(BTN_SIDEBAR_VIEW_BASE + PERKS_VIEW_INDEX as i32);
    }
    if point_in(sidebar_teams_rect(), at) {
        return Some(BTN_SIDEBAR_VIEW_BASE + TEAMS_VIEW_INDEX as i32);
    }

    let view = snapshot.progress.current_view as usize;
    if view == PERKS_VIEW_INDEX {
        for perk in &PERKS {
            if point_in(perk_btn_rect(perk.index as usize), at) {
                return Some(BTN_PERK_BASE + i32::from(perk.index));
            }
        }
        return None;
    }

    if view == TEAMS_VIEW_INDEX {
        if !snapshot.team_name.is_empty() && point_in(TEAM_LEAVE_BTN, at) {
            return Some(BTN_TEAM_LEAVE);
        }
        for i in 0..snapshot.pending_invites.len().min(4) {
            if point_in(team_invite_join_rect(i), at) {
                return Some(BTN_TEAM_JOIN_INVITE_BASE + i as i32);
            }
        }
        return None;
    }

    // Quest canvas node clicks
    for quest in chapter_quests(view) {
        if point_in(node_rect(quest, layout), at) {
            return Some(BTN_SELECT_QUEST_BASE + i32::from(quest.id));
        }
    }

    // Inspector Claim button
    let selected = snapshot.progress.selected_quest;
    if (selected as usize) < 16 && point_in(CLAIM_BTN_RECT, at) {
        return Some(BTN_CLAIM_QUEST_BASE + i32::from(selected));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::QUESTS;

    #[test]
    fn hit_test_covers_sidebar_nodes_inspector_perks_and_teams() {
        let layout = LayoutOverrides::default();
        let mut snap = GuiSnapshot::default();
        snap.progress.current_view = 0;
        snap.progress.selected_quest = 1;

        assert_eq!(hit_test(&snap, &layout, [380.0, 10.0]), Some(BTN_REFRESH));

        let [sx, sy, sw, sh] = sidebar_chapter_rect(2);
        assert_eq!(
            hit_test(&snap, &layout, [sx + sw * 0.5, sy + sh * 0.5]),
            Some(BTN_SIDEBAR_VIEW_BASE + 2)
        );

        let [px, py, pw, ph] = sidebar_perks_rect();
        assert_eq!(
            hit_test(&snap, &layout, [px + pw * 0.5, py + ph * 0.5]),
            Some(BTN_SIDEBAR_VIEW_BASE + PERKS_VIEW_INDEX as i32)
        );

        let [nx, ny, nw, nh] = node_rect(&QUESTS[3], &layout);
        assert_eq!(
            hit_test(&snap, &layout, [nx + nw * 0.5, ny + nh * 0.5]),
            Some(BTN_SELECT_QUEST_BASE + 3)
        );

        let [cx, cy, cw, ch] = CLAIM_BTN_RECT;
        assert_eq!(
            hit_test(&snap, &layout, [cx + cw * 0.5, cy + ch * 0.5]),
            Some(BTN_CLAIM_QUEST_BASE + 1)
        );

        snap.progress.current_view = TEAMS_VIEW_INDEX as u8;
        snap.team_name = "Builders".to_owned();
        let [lx, ly, lw, lh] = TEAM_LEAVE_BTN;
        assert_eq!(
            hit_test(&snap, &layout, [lx + lw * 0.5, ly + lh * 0.5]),
            Some(BTN_TEAM_LEAVE)
        );
    }

    #[test]
    fn wrap_text_splits_long_lines() {
        let lines = wrap_text("Punch your first tree and collect timber to start Skyblock.", 20);
        assert!(lines.len() >= 3);
        assert!(lines.iter().all(|l| l.len() <= 20));
    }
}
