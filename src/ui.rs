//! FTB Quests-inspired widescreen UI with collapsible chapter sidebar, pannable/draggable
//! node-graph canvas (supporting 512+ quests), Claim All rewards modal, paginated Prestige
//! shop, and hit-testing.

use mod_api::DrawContext;

use crate::config::{PERKS, QuestBook, QuestSpec, VIEW_PERKS, VIEW_TEAMS};
use crate::state::GuiSnapshot;

// Widescreen FTB Quests panel dimensions.
pub const PANEL_W: f32 = 436.0;
pub const PANEL_H: f32 = 242.0;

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
pub const CLAIM_ALL_RECT: [f32; 4] = [312.0, 5.0, 72.0, 14.0];
pub const REFRESH_RECT: [f32; 4] = [388.0, 5.0, 42.0, 14.0];

// Left scrollable vertical chapter sidebar (expanded & collapsed rail)
pub const SIDEBAR_W: f32 = 104.0;
pub const SIDEBAR_COLLAPSED_W: f32 = 22.0;
pub const SIDEBAR_VISIBLE_CHAPTERS: usize = 4;
pub const SIDEBAR_SCROLL_UP: [f32; 4] = [54.0, 26.0, 14.0, 10.0];
pub const SIDEBAR_SCROLL_DN: [f32; 4] = [70.0, 26.0, 14.0, 10.0];
pub const SIDEBAR_TOGGLE_EXPANDED: [f32; 4] = [86.0, 26.0, 14.0, 10.0];
pub const SIDEBAR_TOGGLE_COLLAPSED: [f32; 4] = [4.0, 28.0, 14.0, 18.0];
pub const SIDEBAR_ITEM_X: f32 = 6.0;
pub const SIDEBAR_ITEM_W: f32 = 92.0;
pub const SIDEBAR_ITEM_H: f32 = 28.0;
pub const SIDEBAR_CHAPTER_Y: f32 = 39.0;
pub const SIDEBAR_CHAPTER_GAP: f32 = 3.0;
pub const SIDEBAR_UTIL_Y: f32 = 176.0;
pub const SIDEBAR_UTIL_H: f32 = 22.0;

// Pannable quest node-graph canvas (middle column, dynamically widens when sidebar collapses)
pub const CANVAS_X: f32 = 108.0;
pub const CANVAS_X_COLLAPSED: f32 = 26.0;
pub const CANVAS_Y: f32 = 28.0;
pub const CANVAS_W: f32 = 188.0;
pub const CANVAS_W_COLLAPSED: f32 = 270.0;
pub const CANVAS_H: f32 = 194.0;
pub const NODE_SIZE: f32 = 24.0;
pub const PAN_STEP: i16 = 56;
pub const PAN_MIN: i16 = -900;
pub const PAN_MAX: i16 = 300;
pub const DRAG_THRESHOLD_PX: f32 = 4.0;
pub const WHEEL_PAN_STEP: f32 = 28.0;

// Right quest detail inspector
pub const INSP_X: f32 = 300.0;
pub const INSP_Y: f32 = 28.0;
pub const INSP_W: f32 = 130.0;
pub const INSP_H: f32 = 194.0;
pub const CLAIM_BTN_RECT: [f32; 4] = [INSP_X + 8.0, INSP_Y + INSP_H - 25.0, INSP_W - 16.0, 18.0];

// Claim All rewards summary modal
pub const MODAL_MAX_ITEMS: usize = 10;
pub const CLAIM_MODAL_RECT: [f32; 4] = [88.0, 38.0, 260.0, 166.0];
pub const CLAIM_MODAL_OK_RECT: [f32; 4] = [183.0, 180.0, 70.0, 16.0];

// Prestige Perks grid (2 cols x 3 rows = 6 perks per page, 2 pages = 12 perks)
pub const PERKS_PER_PAGE: usize = 6;
pub const PERK_AREA_Y: f32 = 48.0;
pub const PERK_H: f32 = 50.0;
pub const PERK_COL_GAP: f32 = 6.0;
pub const PERK_ROW_GAP: f32 = 5.0;
pub const PERK_BTN_W: f32 = 56.0;
pub const PERK_BTN_H: f32 = 16.0;
pub const PERK_PREV_RECT: [f32; 4] = [278.0, 29.0, 34.0, 14.0];
pub const PERK_NEXT_RECT: [f32; 4] = [316.0, 29.0, 34.0, 14.0];

// Teams panel actions
pub const TEAM_LEAVE_BTN: [f32; 4] = [348.0, 38.0, 74.0, 16.0];
pub const TEAM_INVITE_JOIN_X: f32 = 368.0;
pub const TEAM_INVITE_JOIN_W: f32 = 54.0;
pub const TEAM_INVITE_ROW_H: f32 = 18.0;
pub const TEAM_INVITE_START_Y: f32 = 104.0;

// Partitioned button IDs (safe for 512 quests + 64 chapters)
pub const BTN_SELECT_QUEST_BASE: i32 = 1000; // 1000..=1511
pub const BTN_CLAIM_QUEST_BASE: i32 = 2000; // 2000..=2511
pub const BTN_CHAPTER_BASE: i32 = 3000; // 3000..=3063
pub const BTN_VIEW_PERKS: i32 = 3100;
pub const BTN_VIEW_TEAMS: i32 = 3101;
pub const BTN_SIDEBAR_UP: i32 = 3110;
pub const BTN_SIDEBAR_DOWN: i32 = 3111;
pub const BTN_TOGGLE_SIDEBAR: i32 = 3112;
pub const BTN_PAN_LEFT: i32 = 3120;
pub const BTN_PAN_RIGHT: i32 = 3121;
pub const BTN_PAN_UP: i32 = 3122;
pub const BTN_PAN_DOWN: i32 = 3123;
pub const BTN_PAN_RESET: i32 = 3124;
pub const BTN_PERK_BASE: i32 = 3200; // 3200..=3231
pub const BTN_PERKS_PAGE_PREV: i32 = 3290;
pub const BTN_PERKS_PAGE_NEXT: i32 = 3291;
pub const BTN_REFRESH: i32 = 3300;
pub const BTN_CLAIM_ALL: i32 = 3301;
pub const BTN_CLOSE_MODAL: i32 = 3302;
pub const BTN_TEAM_LEAVE: i32 = 3400;
pub const BTN_TEAM_JOIN_INVITE_BASE: i32 = 3410; // 3410..=3419
pub const BTN_TASK_ITEM_BASE: i32 = 3500; // 3500..=3504

pub fn sidebar_width(collapsed: bool) -> f32 {
    if collapsed {
        SIDEBAR_COLLAPSED_W
    } else {
        SIDEBAR_W
    }
}

pub fn sidebar_toggle_rect(collapsed: bool) -> [f32; 4] {
    if collapsed {
        SIDEBAR_TOGGLE_COLLAPSED
    } else {
        SIDEBAR_TOGGLE_EXPANDED
    }
}

pub fn canvas_rect(collapsed: bool) -> [f32; 4] {
    if collapsed {
        [CANVAS_X_COLLAPSED, CANVAS_Y, CANVAS_W_COLLAPSED, CANVAS_H]
    } else {
        [CANVAS_X, CANVAS_Y, CANVAS_W, CANVAS_H]
    }
}

pub fn content_area_x(collapsed: bool) -> f32 {
    if collapsed { 28.0 } else { 112.0 }
}

pub fn content_area_w(collapsed: bool) -> f32 {
    if collapsed { 400.0 } else { 316.0 }
}

pub fn pan_button_rects(collapsed: bool) -> [([f32; 4], i32, &'static str); 5] {
    let [cx, cy, cw, _] = canvas_rect(collapsed);
    [
        ([cx + cw - 68.0, cy + 3.0, 12.0, 12.0], BTN_PAN_LEFT, "<"),
        ([cx + cw - 55.0, cy + 3.0, 12.0, 12.0], BTN_PAN_UP, "^"),
        ([cx + cw - 42.0, cy + 3.0, 12.0, 12.0], BTN_PAN_RESET, "o"),
        ([cx + cw - 29.0, cy + 3.0, 12.0, 12.0], BTN_PAN_DOWN, "v"),
        ([cx + cw - 16.0, cy + 3.0, 12.0, 12.0], BTN_PAN_RIGHT, ">"),
    ]
}

pub fn sidebar_chapter_rect(visible_slot: usize) -> [f32; 4] {
    [
        SIDEBAR_ITEM_X,
        SIDEBAR_CHAPTER_Y + (visible_slot as f32) * (SIDEBAR_ITEM_H + SIDEBAR_CHAPTER_GAP),
        SIDEBAR_ITEM_W,
        SIDEBAR_ITEM_H,
    ]
}

pub fn sidebar_perks_rect(collapsed: bool) -> [f32; 4] {
    if collapsed {
        [2.0, SIDEBAR_UTIL_Y, SIDEBAR_COLLAPSED_W - 4.0, SIDEBAR_UTIL_H]
    } else {
        [SIDEBAR_ITEM_X, SIDEBAR_UTIL_Y, SIDEBAR_ITEM_W, SIDEBAR_UTIL_H]
    }
}

pub fn sidebar_teams_rect(collapsed: bool) -> [f32; 4] {
    if collapsed {
        [
            2.0,
            SIDEBAR_UTIL_Y + SIDEBAR_UTIL_H + 4.0,
            SIDEBAR_COLLAPSED_W - 4.0,
            SIDEBAR_UTIL_H,
        ]
    } else {
        [
            SIDEBAR_ITEM_X,
            SIDEBAR_UTIL_Y + SIDEBAR_UTIL_H + 4.0,
            SIDEBAR_ITEM_W,
            SIDEBAR_UTIL_H,
        ]
    }
}

pub fn modal_item_rect(slot: usize) -> [f32; 4] {
    let [mx, my, mw, _] = CLAIM_MODAL_RECT;
    let col = (slot % 2) as f32;
    let row = (slot / 2) as f32;
    let cell_w = (mw - 24.0) * 0.5;
    let cell_h = 20.0;
    [
        mx + 10.0 + col * (cell_w + 4.0),
        my + 36.0 + row * (cell_h + 2.0),
        cell_w,
        cell_h,
    ]
}

pub fn node_rect(quest: &QuestSpec, pan_x: f32, pan_y: f32, collapsed: bool) -> [f32; 4] {
    let [cx, cy, _, _] = canvas_rect(collapsed);
    [cx + quest.x + pan_x, cy + quest.y + pan_y, NODE_SIZE, NODE_SIZE]
}

pub fn node_center(quest: &QuestSpec, pan_x: f32, pan_y: f32, collapsed: bool) -> [f32; 2] {
    let [nx, ny, nw, nh] = node_rect(quest, pan_x, pan_y, collapsed);
    [nx + nw * 0.5, ny + nh * 0.5]
}

pub fn canvas_viewport_rect(collapsed: bool) -> [f32; 4] {
    let [cx, cy, cw, ch] = canvas_rect(collapsed);
    [cx + 2.0, cy + 16.0, cw - 4.0, ch - 18.0]
}

pub fn is_node_visible(rect: [f32; 4], collapsed: bool) -> bool {
    let [x, y, w, h] = rect;
    let [vx, vy, vw, vh] = canvas_viewport_rect(collapsed);
    x + w > vx && x < vx + vw && y + h > vy && y < vy + vh
}

pub fn is_point_in_canvas(pt: [f32; 2], collapsed: bool) -> bool {
    point_in(canvas_viewport_rect(collapsed), pt)
}

/// Clips a segment `(a, b)` against the active canvas viewport rectangle using Liang-Barsky.
pub fn clip_segment_to_canvas(
    a: [f32; 2],
    b: [f32; 2],
    collapsed: bool,
) -> Option<([f32; 2], [f32; 2])> {
    let [vx, vy, vw, vh] = canvas_viewport_rect(collapsed);
    let xmin = vx;
    let xmax = vx + vw;
    let ymin = vy;
    let ymax = vy + vh;

    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;

    let checks = [
        (-dx, a[0] - xmin),
        (dx, xmax - a[0]),
        (-dy, a[1] - ymin),
        (dy, ymax - a[1]),
    ];
    for (p, q) in checks {
        if p.abs() < 1e-6 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    Some((
        [a[0] + t0 * dx, a[1] + t0 * dy],
        [a[0] + t1 * dx, a[1] + t1 * dy],
    ))
}

pub fn perk_rect(slot: usize, collapsed: bool) -> [f32; 4] {
    let area_x = content_area_x(collapsed);
    let area_w = content_area_w(collapsed);
    let perk_w = (area_w - PERK_COL_GAP) * 0.5;
    let col = (slot % 2) as f32;
    let row = (slot / 2) as f32;
    [
        area_x + col * (perk_w + PERK_COL_GAP),
        PERK_AREA_Y + row * (PERK_H + PERK_ROW_GAP),
        perk_w,
        PERK_H,
    ]
}

pub fn perk_btn_rect(slot: usize, collapsed: bool) -> [f32; 4] {
    let [px, py, pw, ph] = perk_rect(slot, collapsed);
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

pub fn draw_box(draw: &mut dyn DrawContext, rect: [f32; 4], border: u32, fill: u32) {
    let [x, y, w, h] = rect;
    draw.fill([x, y, w, h], border);
    if w > 2.0 && h > 2.0 {
        draw.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], fill);
    }
}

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

pub fn hit_test(
    snapshot: &GuiSnapshot,
    book: &QuestBook,
    at: [f32; 2],
    pan_override: Option<(f32, f32)>,
) -> Option<i32> {
    // When the Claim All rewards summary modal is visible, capture all clicks for dismissal.
    if snapshot.claim_summary.is_some() {
        if point_in(CLAIM_MODAL_OK_RECT, at) || !point_in(CLAIM_MODAL_RECT, at) {
            return Some(BTN_CLOSE_MODAL);
        }
        return None;
    }

    if point_in(CLAIM_ALL_RECT, at) {
        return Some(BTN_CLAIM_ALL);
    }
    if point_in(REFRESH_RECT, at) {
        return Some(BTN_REFRESH);
    }

    let collapsed = snapshot.progress.sidebar_collapsed;
    if point_in(sidebar_toggle_rect(collapsed), at) {
        return Some(BTN_TOGGLE_SIDEBAR);
    }

    if !collapsed {
        let ordered = book.ordered_chapters();
        if ordered.len() > SIDEBAR_VISIBLE_CHAPTERS {
            if point_in(SIDEBAR_SCROLL_UP, at) {
                return Some(BTN_SIDEBAR_UP);
            }
            if point_in(SIDEBAR_SCROLL_DN, at) {
                return Some(BTN_SIDEBAR_DOWN);
            }
        }

        let max_scroll = ordered.len().saturating_sub(SIDEBAR_VISIBLE_CHAPTERS);
        let scroll = (snapshot.progress.sidebar_scroll as usize).min(max_scroll);
        for (slot, ch) in ordered
            .iter()
            .skip(scroll)
            .take(SIDEBAR_VISIBLE_CHAPTERS)
            .enumerate()
        {
            if point_in(sidebar_chapter_rect(slot), at) {
                return Some(BTN_CHAPTER_BASE + i32::from(ch.id));
            }
        }
    }

    if point_in(sidebar_perks_rect(collapsed), at) {
        return Some(BTN_VIEW_PERKS);
    }
    if point_in(sidebar_teams_rect(collapsed), at) {
        return Some(BTN_VIEW_TEAMS);
    }

    let view = snapshot.progress.current_view;
    if view == VIEW_PERKS {
        if point_in(PERK_PREV_RECT, at) {
            return Some(BTN_PERKS_PAGE_PREV);
        }
        if point_in(PERK_NEXT_RECT, at) {
            return Some(BTN_PERKS_PAGE_NEXT);
        }
        let page = snapshot.progress.perks_page as usize;
        let start = page * PERKS_PER_PAGE;
        for (slot, perk) in PERKS.iter().skip(start).take(PERKS_PER_PAGE).enumerate() {
            if point_in(perk_btn_rect(slot, collapsed), at) {
                return Some(BTN_PERK_BASE + i32::from(perk.index));
            }
        }
        return None;
    }

    if view == VIEW_TEAMS {
        if !snapshot.team_name.is_empty() && point_in(TEAM_LEAVE_BTN, at) {
            return Some(BTN_TEAM_LEAVE);
        }
        for i in 0..snapshot.pending_invites.len().min(3) {
            if point_in(team_invite_join_rect(i), at) {
                return Some(BTN_TEAM_JOIN_INVITE_BASE + i as i32);
            }
        }
        return None;
    }

    // Pan controls inside canvas top-right
    for (rect, btn_id, _) in pan_button_rects(collapsed) {
        if point_in(rect, at) {
            return Some(btn_id);
        }
    }

    // Quest canvas node clicks (only visible nodes inside viewport)
    let (pan_x, pan_y) =
        pan_override.unwrap_or((f32::from(snapshot.progress.pan_x), f32::from(snapshot.progress.pan_y)));
    if is_point_in_canvas(at, collapsed) {
        for quest in book.chapter_quests(view) {
            let rect = node_rect(quest, pan_x, pan_y, collapsed);
            if is_node_visible(rect, collapsed) && point_in(rect, at) {
                return Some(BTN_SELECT_QUEST_BASE + i32::from(quest.id));
            }
        }
    }

    // Inspector Claim button
    let selected = snapshot.progress.selected_quest;
    if book.quest_by_id(selected).is_some() && point_in(CLAIM_BTN_RECT, at) {
        return Some(BTN_CLAIM_QUEST_BASE + i32::from(selected));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ClaimSummary;

    #[test]
    fn clip_segment_keeps_interior_and_drops_outside() {
        let inside_a = [CANVAS_X + 20.0, CANVAS_Y + 40.0];
        let inside_b = [CANVAS_X + 80.0, CANVAS_Y + 60.0];
        assert_eq!(
            clip_segment_to_canvas(inside_a, inside_b, false),
            Some((inside_a, inside_b))
        );

        let outside_a = [CANVAS_X - 80.0, CANVAS_Y + 40.0];
        let outside_b = [CANVAS_X - 20.0, CANVAS_Y + 40.0];
        assert_eq!(clip_segment_to_canvas(outside_a, outside_b, false), None);
    }

    #[test]
    fn collapsed_sidebar_expands_canvas_width() {
        let expanded = canvas_rect(false);
        let collapsed = canvas_rect(true);
        assert!(collapsed[0] < expanded[0]);
        assert!(collapsed[2] > expanded[2]);
        assert_eq!(collapsed[0] + collapsed[2], expanded[0] + expanded[2]);
    }

    #[test]
    fn hit_test_handles_toggle_claim_all_and_modal() {
        let book = QuestBook::default_skyblock();
        let mut snap = GuiSnapshot::default();
        snap.progress.current_view = 0;
        snap.progress.selected_quest = 2;

        let [tx, ty, tw, th] = sidebar_toggle_rect(false);
        assert_eq!(
            hit_test(&snap, &book, [tx + tw * 0.5, ty + th * 0.5], None),
            Some(BTN_TOGGLE_SIDEBAR)
        );
        let [ax, ay, aw, ah] = CLAIM_ALL_RECT;
        assert_eq!(
            hit_test(&snap, &book, [ax + aw * 0.5, ay + ah * 0.5], None),
            Some(BTN_CLAIM_ALL)
        );

        // When modal is open, only modal OK or backdrop close clicks match.
        snap.claim_summary = Some(ClaimSummary {
            quests_claimed: 2,
            total_pp: 3,
            items: vec![("minecraft:apple".into(), 4)],
        });
        assert_eq!(
            hit_test(&snap, &book, [ax + aw * 0.5, ay + ah * 0.5], None),
            Some(BTN_CLOSE_MODAL)
        );
        let [ox, oy, ow, oh] = CLAIM_MODAL_OK_RECT;
        assert_eq!(
            hit_test(&snap, &book, [ox + ow * 0.5, oy + oh * 0.5], None),
            Some(BTN_CLOSE_MODAL)
        );
        let [mx, my, _, _] = CLAIM_MODAL_RECT;
        assert_eq!(hit_test(&snap, &book, [mx + 12.0, my + 12.0], None), None);
    }

    #[test]
    fn hit_test_handles_dynamic_pan_and_sidebar() {
        let book = QuestBook::default_skyblock();
        let mut snap = GuiSnapshot::default();
        snap.progress.current_view = 0;
        snap.progress.selected_quest = 2;

        let (pr, id, _) = pan_button_rects(false)[4];
        assert_eq!(id, BTN_PAN_RIGHT);
        assert_eq!(
            hit_test(&snap, &book, [pr[0] + pr[2] * 0.5, pr[1] + pr[3] * 0.5], None),
            Some(BTN_PAN_RIGHT)
        );
        let [cx, cy, cw, ch] = CLAIM_BTN_RECT;
        assert_eq!(
            hit_test(&snap, &book, [cx + cw * 0.5, cy + ch * 0.5], None),
            Some(BTN_CLAIM_QUEST_BASE + 2)
        );
    }
}
