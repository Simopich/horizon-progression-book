//! Persistent progression state (512-bit quest bitset), NBT codec, and client GUI snapshot.

use std::collections::BTreeMap;

use mod_api::{Compound, Tag};

use crate::config::{MAX_QUESTS, PERKS, PerkKind, QuestBook, QuestGoal, VIEW_PERKS, VIEW_TEAMS};

pub const NBT_ROOT_KEY: &str = "progression_book";
const SNAPSHOT_MAGIC: [u8; 4] = *b"PGB4";
const SNAPSHOT_MAGIC_V3: [u8; 4] = *b"PGB3";
pub const NO_QUEST_SELECTED: u16 = u16::MAX;

/// Compact 512-bit bitset supporting up to `MAX_QUESTS = 512` quests seamlessly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bitset512(pub [u64; 8]);

impl Bitset512 {
    pub fn get(&self, id: u16) -> bool {
        let idx = id as usize;
        if idx >= MAX_QUESTS {
            return false;
        }
        (self.0[idx / 64] & (1u64 << (idx % 64))) != 0
    }

    /// Sets bit `id`, returning `true` if it transitioned from `0` to `1`.
    pub fn set(&mut self, id: u16) -> bool {
        let idx = id as usize;
        if idx >= MAX_QUESTS {
            return false;
        }
        let word = &mut self.0[idx / 64];
        let mask = 1u64 << (idx % 64);
        if (*word & mask) == 0 {
            *word |= mask;
            true
        } else {
            false
        }
    }

    pub fn or_with(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(other.0.iter()) {
            *a |= *b;
        }
    }

    pub fn count_ones(&self) -> u32 {
        self.0.iter().map(|w| w.count_ones()).sum()
    }

    pub fn ready_count(&self, claimed: &Self) -> u32 {
        self.0
            .iter()
            .zip(claimed.0.iter())
            .map(|(u, c)| (u & !c).count_ones())
            .sum()
    }

    pub fn from_u32_legacy(v: u32) -> Self {
        let mut out = Self::default();
        out.0[0] = v as u64;
        out
    }

    pub fn to_bytes(&self) -> [u8; 64] {
        let mut out = [0u8; 64];
        for (i, w) in self.0.iter().enumerate() {
            out[i * 8..i * 8 + 8].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 64 {
            return None;
        }
        let mut words = [0u64; 8];
        for (i, w) in words.iter_mut().enumerate() {
            *w = u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().ok()?);
        }
        Some(Self(words))
    }

    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(128);
        for w in &self.0 {
            out.push_str(&format!("{w:016x}"));
        }
        out
    }

    pub fn from_hex(s: &str) -> Self {
        let clean = s.trim();
        let mut words = [0u64; 8];
        for (i, w) in words.iter_mut().enumerate() {
            let start = i * 16;
            if let Some(slice) = clean.get(start..start + 16)
                && let Ok(parsed) = u64::from_str_radix(slice, 16)
            {
                *w = parsed;
            }
        }
        Self(words)
    }
}

/// Classic FTB Quests 4-state visual status for a quest node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestStatus {
    Locked,
    Available,
    ReadyToClaim,
    Completed,
}

/// Persistent per-player progression, Prestige, and GUI viewport state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerProgress {
    pub unlocked: Bitset512,
    pub claimed: Bitset512,
    pub prestige_points: u32,
    pub unlocked_perks_mask: u32,
    pub active_perks_mask: u32,
    pub starter_given: bool,
    /// Chapter ID, `VIEW_PERKS`, or `VIEW_TEAMS`.
    pub current_view: u16,
    /// Currently inspected quest ID (`NO_QUEST_SELECTED` if none).
    pub selected_quest: u16,
    /// Sidebar vertical scroll offset (chapter index).
    pub sidebar_scroll: u16,
    /// Quest graph canvas pan offset in pixels.
    pub pan_x: i16,
    pub pan_y: i16,
    /// Active page index in the Prestige Perks shop (`0` or `1`).
    pub perks_page: u8,
    /// Whether the left chapter sidebar is collapsed to a narrow rail.
    pub sidebar_collapsed: bool,
}

impl PlayerProgress {
    pub fn is_unlocked(&self, id: u16) -> bool {
        self.unlocked.get(id)
    }

    pub fn is_claimed(&self, id: u16) -> bool {
        self.claimed.get(id)
    }

    pub fn deps_met(&self, book: &QuestBook, id: u16) -> bool {
        let Some(spec) = book.quest_by_id(id) else {
            return false;
        };
        spec.deps
            .iter()
            .all(|&dep| self.is_unlocked(dep) || self.is_claimed(dep))
    }

    pub fn quest_status(&self, book: &QuestBook, id: u16) -> QuestStatus {
        if self.is_claimed(id) {
            QuestStatus::Completed
        } else if self.is_unlocked(id) {
            QuestStatus::ReadyToClaim
        } else if self.deps_met(book, id) {
            QuestStatus::Available
        } else {
            QuestStatus::Locked
        }
    }

    pub fn unlock(&mut self, id: u16) -> bool {
        self.unlocked.set(id)
    }

    pub fn claim(&mut self, book: &QuestBook, id: u16) -> Option<u32> {
        if self.quest_status(book, id) != QuestStatus::ReadyToClaim {
            return None;
        }
        let spec = book.quest_by_id(id)?;
        self.claimed.set(id);
        self.prestige_points = self.prestige_points.saturating_add(spec.prestige_points);
        Some(spec.prestige_points)
    }

    /// Claims every completed, unclaimed quest across ALL chapters and returns the aggregated summary.
    pub fn claim_all(&mut self, book: &QuestBook) -> ClaimSummary {
        let mut quest_ids: Vec<u16> = book.quests.iter().map(|q| q.id).collect();
        quest_ids.sort_unstable();
        let mut quests_claimed = 0u32;
        let mut total_pp = 0u32;
        let mut item_totals: BTreeMap<String, u32> = BTreeMap::new();

        for qid in quest_ids {
            if let Some(points) = self.claim(book, qid) {
                quests_claimed += 1;
                total_pp = total_pp.saturating_add(points);
                if let Some(spec) = book.quest_by_id(qid) {
                    for reward in &spec.rewards {
                        if reward.count == 0 {
                            continue;
                        }
                        let entry = item_totals.entry(reward.item_id.clone()).or_insert(0);
                        *entry = (*entry).saturating_add(reward.count);
                    }
                }
            }
        }

        ClaimSummary {
            quests_claimed,
            total_pp,
            items: item_totals.into_iter().collect(),
        }
    }

    pub fn claimed_count(&self) -> u32 {
        self.claimed.count_ones()
    }

    pub fn ready_count(&self) -> u32 {
        self.unlocked.ready_count(&self.claimed)
    }

    pub fn chapter_completed_count(&self, book: &QuestBook, chapter: u16) -> u32 {
        book.chapter_quests(chapter)
            .into_iter()
            .filter(|q| self.is_claimed(q.id))
            .count() as u32
    }

    pub fn chapter_ready_count(&self, book: &QuestBook, chapter: u16) -> u32 {
        book.chapter_quests(chapter)
            .into_iter()
            .filter(|q| self.quest_status(book, q.id) == QuestStatus::ReadyToClaim)
            .count() as u32
    }

    pub fn has_perk_unlocked(&self, bit: u8) -> bool {
        (self.unlocked_perks_mask & (1u32 << bit)) != 0
    }

    pub fn is_perk_active(&self, bit: u8) -> bool {
        (self.active_perks_mask & (1u32 << bit)) != 0
    }

    /// Evaluates every quest in `book` against inventory item counts `count_of(item_id)`.
    /// Returns `(newly_unlocked_count, percents_by_quest_id)`.
    pub fn evaluate_with<F>(&mut self, book: &QuestBook, mut count_of: F) -> (u32, Vec<(u16, u8)>)
    where
        F: FnMut(&str) -> u32,
    {
        let mut newly_unlocked = 0u32;
        let mut percents = Vec::with_capacity(book.quests.len());

        // Pass 1: Item goals (OR and AND).
        for spec in &book.quests {
            if self.is_unlocked(spec.id) || self.is_claimed(spec.id) {
                percents.push((spec.id, 100));
                continue;
            }
            match &spec.goal {
                QuestGoal::AnyItem { items, count } => {
                    let total: u32 = items
                        .iter()
                        .map(|id| count_of(id))
                        .fold(0u32, u32::saturating_add);
                    let pct = ((total.min(*count) * 100) / (*count).max(1)) as u8;
                    if total >= *count && self.unlock(spec.id) {
                        newly_unlocked += 1;
                        percents.push((spec.id, 100));
                    } else {
                        percents.push((spec.id, pct));
                    }
                }
                QuestGoal::AllItems { items } => {
                    if items.is_empty() {
                        percents.push((spec.id, 100));
                        continue;
                    }
                    let mut sum_pct = 0u32;
                    let mut all_met = true;
                    for req in items {
                        let have = count_of(&req.item_id);
                        if have < req.count {
                            all_met = false;
                        }
                        sum_pct += (have.min(req.count) * 100) / req.count.max(1);
                    }
                    let avg = (sum_pct / items.len() as u32) as u8;
                    if all_met && self.unlock(spec.id) {
                        newly_unlocked += 1;
                        percents.push((spec.id, 100));
                    } else {
                        percents.push((spec.id, avg));
                    }
                }
                QuestGoal::CompletedQuests { .. } => {}
            }
        }

        // Pass 2: Meta-quests counting other unlocked/claimed quests.
        let total_unlocked = self.unlocked.count_ones();
        for spec in &book.quests {
            if self.is_unlocked(spec.id) || self.is_claimed(spec.id) {
                continue;
            }
            if let QuestGoal::CompletedQuests { required } = &spec.goal {
                let others = if self.is_unlocked(spec.id) {
                    total_unlocked.saturating_sub(1)
                } else {
                    total_unlocked
                };
                let pct = ((others.min(*required) * 100) / (*required).max(1)) as u8;
                if others >= *required && self.unlock(spec.id) {
                    newly_unlocked += 1;
                    percents.push((spec.id, 100));
                } else {
                    percents.push((spec.id, pct));
                }
            }
        }

        (newly_unlocked, percents)
    }

    pub fn activate_perk(&mut self, index: u8) -> Result<PerkAction, &'static str> {
        let perk = PERKS
            .iter()
            .find(|p| p.index == index)
            .ok_or("Unknown perk.")?;

        match perk.kind {
            PerkKind::ToggleEffect {
                bit,
                effect_id,
                amplifier,
            } => {
                let mask = 1u32 << bit;
                if (self.unlocked_perks_mask & mask) == 0 {
                    if self.prestige_points < perk.cost {
                        return Err("Not enough Prestige Points.");
                    }
                    self.prestige_points -= perk.cost;
                    self.unlocked_perks_mask |= mask;
                    self.active_perks_mask |= mask;
                    Ok(PerkAction::Toggle {
                        name: perk.name,
                        effect_id,
                        amplifier,
                        enabled: true,
                        purchased: true,
                    })
                } else {
                    let now_enabled = (self.active_perks_mask & mask) == 0;
                    if now_enabled {
                        self.active_perks_mask |= mask;
                    } else {
                        self.active_perks_mask &= !mask;
                    }
                    Ok(PerkAction::Toggle {
                        name: perk.name,
                        effect_id,
                        amplifier,
                        enabled: now_enabled,
                        purchased: false,
                    })
                }
            }
            PerkKind::Bundle { items } => {
                if self.prestige_points < perk.cost {
                    return Err("Not enough Prestige Points.");
                }
                self.prestige_points -= perk.cost;
                Ok(PerkAction::Bundle {
                    name: perk.name,
                    items,
                })
            }
        }
    }

    /// Loads `PlayerProgress` from `persistent_data`, supporting both `0.2.0` hex bitsets and `0.1.0` u32 masks.
    pub fn from_root_nbt(root: &Compound) -> Self {
        let Some(Tag::Compound(sub)) = root.get(&NBT_ROOT_KEY.into()) else {
            return Self::default();
        };
        let get_u32 = |k: &str| match sub.get(&k.into()) {
            Some(Tag::Int(v)) => (*v).max(0) as u32,
            _ => 0,
        };
        let get_i32 = |k: &str| match sub.get(&k.into()) {
            Some(Tag::Int(v)) => *v,
            _ => 0,
        };
        let get_bool = |k: &str| matches!(sub.get(&k.into()), Some(Tag::Byte(1)));

        let unlocked = match sub.get(&"unlocked_hex".into()) {
            Some(Tag::String(s)) => Bitset512::from_hex(&s.to_string_lossy()),
            _ => Bitset512::from_u32_legacy(get_u32("unlocked")),
        };
        let claimed = match sub.get(&"claimed_hex".into()) {
            Some(Tag::String(s)) => Bitset512::from_hex(&s.to_string_lossy()),
            _ => Bitset512::from_u32_legacy(get_u32("claimed")),
        };

        let raw_view = get_u32("tab");
        let current_view = if raw_view == VIEW_PERKS as u32 || raw_view == VIEW_TEAMS as u32 {
            raw_view as u16
        } else {
            raw_view.min(63) as u16
        };
        let raw_sel = get_u32("selected");
        let selected_quest = if raw_sel < MAX_QUESTS as u32 {
            raw_sel as u16
        } else {
            NO_QUEST_SELECTED
        };

        Self {
            unlocked,
            claimed,
            prestige_points: get_u32("prestige"),
            unlocked_perks_mask: get_u32("perks_unlocked"),
            active_perks_mask: get_u32("perks_active"),
            starter_given: get_bool("starter_given"),
            current_view,
            selected_quest,
            sidebar_scroll: get_u32("sidebar_scroll") as u16,
            pan_x: get_i32("pan_x").clamp(-1000, 1000) as i16,
            pan_y: get_i32("pan_y").clamp(-1000, 1000) as i16,
            perks_page: get_u32("perks_page").min(1) as u8,
            sidebar_collapsed: get_bool("sidebar_collapsed"),
        }
    }

    pub fn write_to_root_nbt(&self, root: &mut Compound) {
        let mut sub = Compound::new();
        sub.insert(
            "unlocked_hex".into(),
            Tag::String(self.unlocked.to_hex().as_str().into()),
        );
        sub.insert(
            "claimed_hex".into(),
            Tag::String(self.claimed.to_hex().as_str().into()),
        );
        sub.insert("prestige".into(), Tag::Int(self.prestige_points as i32));
        sub.insert(
            "perks_unlocked".into(),
            Tag::Int(self.unlocked_perks_mask as i32),
        );
        sub.insert(
            "perks_active".into(),
            Tag::Int(self.active_perks_mask as i32),
        );
        sub.insert(
            "starter_given".into(),
            Tag::Byte(i8::from(self.starter_given)),
        );
        sub.insert("tab".into(), Tag::Int(i32::from(self.current_view)));
        sub.insert("selected".into(), Tag::Int(i32::from(self.selected_quest)));
        sub.insert(
            "sidebar_scroll".into(),
            Tag::Int(i32::from(self.sidebar_scroll)),
        );
        sub.insert("pan_x".into(), Tag::Int(i32::from(self.pan_x)));
        sub.insert("pan_y".into(), Tag::Int(i32::from(self.pan_y)));
        sub.insert("perks_page".into(), Tag::Int(i32::from(self.perks_page)));
        sub.insert(
            "sidebar_collapsed".into(),
            Tag::Byte(i8::from(self.sidebar_collapsed)),
        );
        root.insert(NBT_ROOT_KEY.into(), Tag::Compound(sub));
    }
}

/// Aggregated rewards summary shown in the Claim All modal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClaimSummary {
    pub quests_claimed: u32,
    pub total_pp: u32,
    pub items: Vec<(String, u32)>,
}

/// Complete client GUI snapshot sent via `player.open_mod_menu(..., extra, ...)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuiSnapshot {
    pub progress: PlayerProgress,
    /// Task progress percentage for the currently selected quest (`0..=100`).
    pub selected_percent: u8,
    pub team_name: String,
    pub team_members: Vec<String>,
    pub pending_invites: Vec<String>,
    /// Optional Claim All rewards modal to display on top of the GUI.
    pub claim_summary: Option<ClaimSummary>,
}

impl GuiSnapshot {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(240);
        out.extend_from_slice(&SNAPSHOT_MAGIC);
        out.extend_from_slice(&self.progress.unlocked.to_bytes());
        out.extend_from_slice(&self.progress.claimed.to_bytes());
        out.extend_from_slice(&self.progress.prestige_points.to_le_bytes());
        out.extend_from_slice(&self.progress.unlocked_perks_mask.to_le_bytes());
        out.extend_from_slice(&self.progress.active_perks_mask.to_le_bytes());
        out.extend_from_slice(&self.progress.current_view.to_le_bytes());
        out.extend_from_slice(&self.progress.selected_quest.to_le_bytes());
        out.extend_from_slice(&self.progress.sidebar_scroll.to_le_bytes());
        out.extend_from_slice(&self.progress.pan_x.to_le_bytes());
        out.extend_from_slice(&self.progress.pan_y.to_le_bytes());
        out.push(self.progress.perks_page);
        out.push(self.selected_percent);

        write_short_str(&mut out, &self.team_name);
        let mc = self.team_members.len().min(8);
        out.push(mc as u8);
        for m in self.team_members.iter().take(mc) {
            write_short_str(&mut out, m);
        }
        let ic = self.pending_invites.len().min(6);
        out.push(ic as u8);
        for inv in self.pending_invites.iter().take(ic) {
            write_short_str(&mut out, inv);
        }

        // v4 extension: flags byte + optional ClaimSummary
        let mut flags = 0u8;
        if self.progress.sidebar_collapsed {
            flags |= 0b01;
        }
        if self.claim_summary.is_some() {
            flags |= 0b10;
        }
        out.push(flags);
        if let Some(summary) = &self.claim_summary {
            out.extend_from_slice(&summary.quests_claimed.to_le_bytes());
            out.extend_from_slice(&summary.total_pp.to_le_bytes());
            let count = summary.items.len().min(64);
            out.push(count as u8);
            for (item_id, qty) in summary.items.iter().take(count) {
                write_short_str_max(&mut out, item_id, 64);
                out.extend_from_slice(&qty.to_le_bytes());
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 156 {
            return None;
        }
        let is_v4 = bytes[0..4] == SNAPSHOT_MAGIC;
        let is_v3 = bytes[0..4] == SNAPSHOT_MAGIC_V3;
        if !is_v4 && !is_v3 {
            return None;
        }
        let unlocked = Bitset512::from_bytes(&bytes[4..68])?;
        let claimed = Bitset512::from_bytes(&bytes[68..132])?;
        let prestige_points = u32::from_le_bytes(bytes[132..136].try_into().ok()?);
        let unlocked_perks_mask = u32::from_le_bytes(bytes[136..140].try_into().ok()?);
        let active_perks_mask = u32::from_le_bytes(bytes[140..144].try_into().ok()?);
        let current_view = u16::from_le_bytes(bytes[144..146].try_into().ok()?);
        let selected_quest = u16::from_le_bytes(bytes[146..148].try_into().ok()?);
        let sidebar_scroll = u16::from_le_bytes(bytes[148..150].try_into().ok()?);
        let pan_x = i16::from_le_bytes(bytes[150..152].try_into().ok()?);
        let pan_y = i16::from_le_bytes(bytes[152..154].try_into().ok()?);
        let perks_page = bytes[154];
        let selected_percent = bytes[155];

        let mut cur = 156usize;
        let team_name = read_short_str(bytes, &mut cur).unwrap_or_default();
        let mc = bytes.get(cur).copied().unwrap_or(0) as usize;
        cur = cur.saturating_add(1);
        let mut team_members = Vec::with_capacity(mc.min(8));
        for _ in 0..mc.min(8) {
            if let Some(m) = read_short_str(bytes, &mut cur) {
                team_members.push(m);
            }
        }
        let ic = bytes.get(cur).copied().unwrap_or(0) as usize;
        cur = cur.saturating_add(1);
        let mut pending_invites = Vec::with_capacity(ic.min(6));
        for _ in 0..ic.min(6) {
            if let Some(inv) = read_short_str(bytes, &mut cur) {
                pending_invites.push(inv);
            }
        }

        let mut sidebar_collapsed = false;
        let mut claim_summary = None;
        if is_v4 && let Some(&flags) = bytes.get(cur) {
            cur += 1;
            sidebar_collapsed = (flags & 0b01) != 0;
            if (flags & 0b10) != 0 && cur + 9 <= bytes.len() {
                let quests_claimed = u32::from_le_bytes(bytes[cur..cur + 4].try_into().ok()?);
                cur += 4;
                let total_pp = u32::from_le_bytes(bytes[cur..cur + 4].try_into().ok()?);
                cur += 4;
                let item_count = bytes[cur] as usize;
                cur += 1;
                let mut items = Vec::with_capacity(item_count.min(64));
                for _ in 0..item_count.min(64) {
                    let Some(item_id) = read_short_str(bytes, &mut cur) else {
                        break;
                    };
                    if cur + 4 > bytes.len() {
                        break;
                    }
                    let qty = u32::from_le_bytes(bytes[cur..cur + 4].try_into().ok()?);
                    cur += 4;
                    items.push((item_id, qty));
                }
                claim_summary = Some(ClaimSummary {
                    quests_claimed,
                    total_pp,
                    items,
                });
            }
        }

        Some(Self {
            progress: PlayerProgress {
                unlocked,
                claimed,
                prestige_points,
                unlocked_perks_mask,
                active_perks_mask,
                starter_given: true,
                current_view,
                selected_quest,
                sidebar_scroll,
                pan_x,
                pan_y,
                perks_page,
                sidebar_collapsed,
            },
            selected_percent,
            team_name,
            team_members,
            pending_invites,
            claim_summary,
        })
    }
}

fn write_short_str(out: &mut Vec<u8>, s: &str) {
    write_short_str_max(out, s, 32);
}

fn write_short_str_max(out: &mut Vec<u8>, s: &str, max_len: usize) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(max_len);
    out.push(len as u8);
    out.extend_from_slice(&bytes[..len]);
}

fn read_short_str(bytes: &[u8], cur: &mut usize) -> Option<String> {
    let len = *bytes.get(*cur)? as usize;
    *cur += 1;
    let end = (*cur).checked_add(len)?;
    let slice = bytes.get(*cur..end)?;
    *cur = end;
    Some(String::from_utf8_lossy(slice).into_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerkAction {
    Toggle {
        name: &'static str,
        effect_id: &'static str,
        amplifier: i32,
        enabled: bool,
        purchased: bool,
    },
    Bundle {
        name: &'static str,
        items: &'static [(&'static str, u32)],
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitset_512_handles_high_ids_and_hex_roundtrip() {
        let mut b = Bitset512::default();
        assert!(b.set(0));
        assert!(b.set(127));
        assert!(b.set(255));
        assert!(b.set(511));
        assert!(!b.set(255));
        assert_eq!(b.count_ones(), 4);
        assert!(b.get(255));
        assert!(b.get(511));
        assert!(!b.get(254));
        assert_eq!(Bitset512::from_hex(&b.to_hex()), b);
        assert_eq!(Bitset512::from_bytes(&b.to_bytes()), Some(b));
    }

    #[test]
    fn nbt_and_snapshot_roundtrip_with_pan_and_scroll() {
        let mut progress = PlayerProgress {
            prestige_points: 42,
            unlocked_perks_mask: 0b10101,
            active_perks_mask: 0b10001,
            starter_given: true,
            current_view: 5,
            selected_quest: 240,
            sidebar_scroll: 3,
            pan_x: -120,
            pan_y: 48,
            perks_page: 1,
            sidebar_collapsed: true,
            ..Default::default()
        };
        progress.unlock(240);
        progress.claimed.set(12);

        let mut root = Compound::new();
        progress.write_to_root_nbt(&mut root);
        assert_eq!(PlayerProgress::from_root_nbt(&root), progress);

        let snap = GuiSnapshot {
            progress,
            selected_percent: 75,
            team_name: "SkyForge".into(),
            team_members: vec!["Alice".into(), "Bob".into()],
            pending_invites: vec!["Crew".into()],
            claim_summary: Some(ClaimSummary {
                quests_claimed: 3,
                total_pp: 7,
                items: vec![
                    ("minecraft:oak_sapling".into(), 8),
                    ("minecraft:apple".into(), 2),
                ],
            }),
        };
        let encoded = snap.encode();
        assert_eq!(GuiSnapshot::decode(&encoded), Some(snap));
    }

    #[test]
    fn claim_all_aggregates_across_all_chapters() {
        let book = QuestBook::default_skyblock();
        let mut p = PlayerProgress::default();
        // Unlock quests from different chapters (0, 1, 2)
        p.unlock(0); // Ch 0: 4x oak_sapling, 2x apple, 1 PP
        p.unlock(3); // Ch 0: 8x bone_meal, 4x dirt, 1 PP
        p.unlock(9); // Ch 2: 16x bone_meal, 4x oak_sapling, 1 PP
        let summary = p.claim_all(&book);
        assert_eq!(summary.quests_claimed, 3);
        assert_eq!(summary.total_pp, 3);
        assert_eq!(p.prestige_points, 3);
        assert_eq!(p.ready_count(), 0);
        let map: BTreeMap<_, _> = summary.items.into_iter().collect();
        assert_eq!(map.get("minecraft:oak_sapling"), Some(&8));
        assert_eq!(map.get("minecraft:bone_meal"), Some(&24));
        assert_eq!(map.get("minecraft:apple"), Some(&2));
        assert_eq!(map.get("minecraft:dirt"), Some(&4));
    }

    #[test]
    fn evaluates_all_items_and_meta_goals() {
        let book = QuestBook::from_toml(
            r#"
[[chapter]]
id = 0
title = "Test"
[[quest]]
id = 0
chapter = 0
title = "Combo"
goal_type = "all_items"
goal_items = ["minecraft:dirt*2", "minecraft:oak_log*4"]
[[quest]]
id = 1
chapter = 0
title = "Meta"
deps = [0]
goal_type = "completed_quests"
goal_required = 1
"#,
        );
        let mut p = PlayerProgress::default();
        let (n, _) = p.evaluate_with(&book, |id| match id {
            "minecraft:dirt" => 2,
            "minecraft:oak_log" => 2,
            _ => 0,
        });
        assert_eq!(n, 0);
        let (n2, _) = p.evaluate_with(&book, |id| match id {
            "minecraft:dirt" => 2,
            "minecraft:oak_log" => 4,
            _ => 0,
        });
        assert_eq!(n2, 2);
        assert_eq!(p.quest_status(&book, 0), QuestStatus::ReadyToClaim);
        assert_eq!(p.quest_status(&book, 1), QuestStatus::ReadyToClaim);
    }
}
