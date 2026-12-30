//! Per-player persistent progression state, NBT serialization, and client GUI snapshot codec.

use mod_api::{Compound, Tag};

use crate::config::{
    CHAPTER_COUNT, LayoutOverrides, PERKS, PerkKind, QUEST_COUNT, QUESTS, QuestGoal, VIEW_COUNT,
    chapter_quests, quest_by_id,
};

pub const NBT_ROOT_KEY: &str = "progression_book";
const SNAPSHOT_MAGIC: [u8; 4] = *b"PGB2";
pub const NO_QUEST_SELECTED: u8 = 255;

/// Classic FTB Quests 4-state visual status for a quest node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestStatus {
    /// Parent dependency quest(s) not yet unlocked.
    Locked,
    /// Dependencies met; player can work on the task now.
    Available,
    /// Task completed; reward is ready to claim.
    ReadyToClaim,
    /// Reward claimed and Prestige Points awarded.
    Completed,
}

/// Persistent per-player progression and prestige state stored in `player_persistent_data`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerProgress {
    /// Bitmask of quests whose task requirements have been met (`bit = quest.id`).
    pub unlocked_mask: u32,
    /// Bitmask of quests whose rewards have been claimed (`bit = quest.id`).
    pub claimed_mask: u32,
    /// Current spendable Prestige Points balance (synced with team pool when in a team).
    pub prestige_points: u32,
    /// Bitmask of one-time toggle perks the player has purchased.
    pub unlocked_perks_mask: u32,
    /// Bitmask of toggle perks currently enabled.
    pub active_perks_mask: u32,
    /// Whether the starter book has already been granted on first join.
    pub starter_given: bool,
    /// Last opened sidebar view (`0..4` chapters, `4` = Prestige, `5` = Teams).
    pub current_view: u8,
    /// Currently inspected quest ID (`0..16`, or `NO_QUEST_SELECTED`).
    pub selected_quest: u8,
}

impl PlayerProgress {
    pub fn is_unlocked(&self, id: u8) -> bool {
        (self.unlocked_mask & (1u32 << id)) != 0
    }

    pub fn is_claimed(&self, id: u8) -> bool {
        (self.claimed_mask & (1u32 << id)) != 0
    }

    /// Returns `true` if all parent dependencies of `id` are unlocked or claimed.
    pub fn deps_met(&self, id: u8) -> bool {
        let Some(spec) = quest_by_id(id) else {
            return false;
        };
        spec.deps
            .iter()
            .all(|&dep| self.is_unlocked(dep) || self.is_claimed(dep))
    }

    /// Resolves the 4-state FTB Quests status of a single quest node.
    pub fn quest_status(&self, id: u8) -> QuestStatus {
        if self.is_claimed(id) {
            QuestStatus::Completed
        } else if self.is_unlocked(id) {
            QuestStatus::ReadyToClaim
        } else if self.deps_met(id) {
            QuestStatus::Available
        } else {
            QuestStatus::Locked
        }
    }

    pub fn unlock(&mut self, id: u8) -> bool {
        let bit = 1u32 << id;
        if (self.unlocked_mask & bit) == 0 {
            self.unlocked_mask |= bit;
            true
        } else {
            false
        }
    }

    pub fn claim(&mut self, id: u8, prestige_override: Option<u32>) -> Option<u32> {
        if self.quest_status(id) != QuestStatus::ReadyToClaim {
            return None;
        }
        let spec = quest_by_id(id)?;
        let points = prestige_override.unwrap_or(spec.prestige_points);
        self.claimed_mask |= 1u32 << id;
        self.prestige_points = self.prestige_points.saturating_add(points);
        Some(points)
    }

    pub fn claimed_count(&self) -> u32 {
        self.claimed_mask.count_ones()
    }

    pub fn ready_count(&self) -> u32 {
        (self.unlocked_mask & !self.claimed_mask).count_ones()
    }

    pub fn chapter_completed_count(&self, chapter: usize) -> u32 {
        chapter_quests(chapter)
            .filter(|q| self.is_claimed(q.id))
            .count() as u32
    }

    pub fn chapter_ready_count(&self, chapter: usize) -> u32 {
        chapter_quests(chapter)
            .filter(|q| self.quest_status(q.id) == QuestStatus::ReadyToClaim)
            .count() as u32
    }

    pub fn has_perk_unlocked(&self, bit: u8) -> bool {
        (self.unlocked_perks_mask & (1u32 << bit)) != 0
    }

    pub fn is_perk_active(&self, bit: u8) -> bool {
        (self.active_perks_mask & (1u32 << bit)) != 0
    }

    /// Evaluates every quest against item counts `count_of(item_id)` and meta-goals.
    /// Returns `(newly_unlocked_count, progress_percents[0..16])`.
    pub fn evaluate_with<F>(&mut self, mut count_of: F) -> (u32, [u8; QUEST_COUNT])
    where
        F: FnMut(&str) -> u32,
    {
        let mut newly_unlocked = 0u32;
        let mut percents = [0u8; QUEST_COUNT];

        for spec in &QUESTS {
            let idx = spec.id as usize;
            if self.is_unlocked(spec.id) || self.is_claimed(spec.id) {
                percents[idx] = 100;
                continue;
            }
            if let QuestGoal::AnyItem { items, count } = spec.goal {
                let total: u32 = items
                    .iter()
                    .map(|id| count_of(id))
                    .fold(0u32, u32::saturating_add);
                percents[idx] = ((total.min(count) * 100) / count.max(1)) as u8;
                if total >= count && self.unlock(spec.id) {
                    newly_unlocked += 1;
                    percents[idx] = 100;
                }
            }
        }

        // Second pass for meta-quests (e.g., Unlock Prestige).
        for spec in &QUESTS {
            let idx = spec.id as usize;
            if self.is_unlocked(spec.id) || self.is_claimed(spec.id) {
                percents[idx] = 100;
                continue;
            }
            if let QuestGoal::CompletedQuests { required } = spec.goal {
                let others = (self.unlocked_mask & !(1u32 << spec.id)).count_ones();
                percents[idx] = ((others.min(required) * 100) / required.max(1)) as u8;
                if others >= required && self.unlock(spec.id) {
                    newly_unlocked += 1;
                    percents[idx] = 100;
                }
            }
        }

        (newly_unlocked, percents)
    }

    /// Purchases or toggles a perk by index.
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

    /// Picks the default selected quest when switching to a chapter view.
    pub fn default_quest_for_chapter(chapter: usize) -> u8 {
        chapter_quests(chapter).next().map_or(NO_QUEST_SELECTED, |q| q.id)
    }

    /// Loads `PlayerProgress` from a player's `persistent_data` root compound.
    pub fn from_root_nbt(root: &Compound) -> Self {
        let Some(Tag::Compound(sub)) = root.get(&NBT_ROOT_KEY.into()) else {
            return Self::default();
        };
        let get_u32 = |k: &str| match sub.get(&k.into()) {
            Some(Tag::Int(v)) => (*v).max(0) as u32,
            _ => 0,
        };
        let get_bool = |k: &str| matches!(sub.get(&k.into()), Some(Tag::Byte(1)));
        let raw_view = get_u32("tab") as usize;
        let selected_raw = get_u32("selected") as u8;
        let selected_quest = if (selected_raw as usize) < QUEST_COUNT || selected_raw == NO_QUEST_SELECTED {
            selected_raw
        } else {
            0
        };
        Self {
            unlocked_mask: get_u32("unlocked"),
            claimed_mask: get_u32("claimed"),
            prestige_points: get_u32("prestige"),
            unlocked_perks_mask: get_u32("perks_unlocked"),
            active_perks_mask: get_u32("perks_active"),
            starter_given: get_bool("starter_given"),
            current_view: raw_view.min(VIEW_COUNT - 1) as u8,
            selected_quest,
        }
    }

    /// Writes `PlayerProgress` into a player's `persistent_data` root compound.
    pub fn write_to_root_nbt(&self, root: &mut Compound) {
        let mut sub = Compound::new();
        sub.insert("unlocked".into(), Tag::Int(self.unlocked_mask as i32));
        sub.insert("claimed".into(), Tag::Int(self.claimed_mask as i32));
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
        root.insert(NBT_ROOT_KEY.into(), Tag::Compound(sub));
    }
}

/// Complete client GUI snapshot sent via `player.open_mod_menu(..., extra, ...)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiSnapshot {
    pub progress: PlayerProgress,
    pub task_percents: [u8; QUEST_COUNT],
    pub chapter_order: [u8; CHAPTER_COUNT],
    pub team_name: String,
    pub team_members: Vec<String>,
    pub pending_invites: Vec<String>,
}

impl Default for GuiSnapshot {
    fn default() -> Self {
        Self {
            progress: PlayerProgress::default(),
            task_percents: [0u8; QUEST_COUNT],
            chapter_order: [0, 1, 2, 3],
            team_name: String::new(),
            team_members: Vec::new(),
            pending_invites: Vec::new(),
        }
    }
}

impl GuiSnapshot {
    pub fn from_parts(
        progress: PlayerProgress,
        task_percents: [u8; QUEST_COUNT],
        layout: &LayoutOverrides,
        team_name: String,
        team_members: Vec<String>,
        pending_invites: Vec<String>,
    ) -> Self {
        let ordered = layout.ordered_chapters();
        let mut chapter_order = [0u8, 1, 2, 3];
        for (i, ch) in ordered.into_iter().take(CHAPTER_COUNT).enumerate() {
            chapter_order[i] = ch as u8;
        }
        Self {
            progress,
            task_percents,
            chapter_order,
            team_name,
            team_members,
            pending_invites,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(96);
        out.extend_from_slice(&SNAPSHOT_MAGIC);
        out.extend_from_slice(&self.progress.unlocked_mask.to_le_bytes());
        out.extend_from_slice(&self.progress.claimed_mask.to_le_bytes());
        let pp = self.progress.prestige_points.min(u16::MAX as u32) as u16;
        out.extend_from_slice(&pp.to_le_bytes());
        let packed_perks = (self.progress.unlocked_perks_mask as u8 & 0x0F)
            | ((self.progress.active_perks_mask as u8 & 0x0F) << 4);
        out.push(packed_perks);
        out.push(self.progress.current_view.min((VIEW_COUNT - 1) as u8));
        out.push(self.progress.selected_quest);
        out.extend_from_slice(&self.chapter_order);
        out.extend_from_slice(&self.task_percents);

        write_short_str(&mut out, &self.team_name);
        let member_count = self.team_members.len().min(8);
        out.push(member_count as u8);
        for name in self.team_members.iter().take(member_count) {
            write_short_str(&mut out, name);
        }
        let invite_count = self.pending_invites.len().min(6);
        out.push(invite_count as u8);
        for inv in self.pending_invites.iter().take(invite_count) {
            write_short_str(&mut out, inv);
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 37 || bytes[0..4] != SNAPSHOT_MAGIC {
            return None;
        }
        let unlocked_mask = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
        let claimed_mask = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
        let prestige_points = u16::from_le_bytes(bytes[12..14].try_into().ok()?) as u32;
        let packed_perks = bytes[14];
        let current_view = (bytes[15] as usize).min(VIEW_COUNT - 1) as u8;
        let selected_quest = bytes[16];

        let mut chapter_order = [0u8; CHAPTER_COUNT];
        chapter_order.copy_from_slice(&bytes[17..21]);
        let mut task_percents = [0u8; QUEST_COUNT];
        task_percents.copy_from_slice(&bytes[21..37]);

        let mut cur = 37usize;
        let team_name = read_short_str(bytes, &mut cur).unwrap_or_default();
        let member_count = bytes.get(cur).copied().unwrap_or(0) as usize;
        cur = cur.saturating_add(1);
        let mut team_members = Vec::with_capacity(member_count.min(8));
        for _ in 0..member_count.min(8) {
            if let Some(m) = read_short_str(bytes, &mut cur) {
                team_members.push(m);
            }
        }
        let invite_count = bytes.get(cur).copied().unwrap_or(0) as usize;
        cur = cur.saturating_add(1);
        let mut pending_invites = Vec::with_capacity(invite_count.min(6));
        for _ in 0..invite_count.min(6) {
            if let Some(inv) = read_short_str(bytes, &mut cur) {
                pending_invites.push(inv);
            }
        }

        Some(Self {
            progress: PlayerProgress {
                unlocked_mask,
                claimed_mask,
                prestige_points,
                unlocked_perks_mask: (packed_perks & 0x0F) as u32,
                active_perks_mask: ((packed_perks >> 4) & 0x0F) as u32,
                starter_given: true,
                current_view,
                selected_quest,
            },
            task_percents,
            chapter_order,
            team_name,
            team_members,
            pending_invites,
        })
    }
}

fn write_short_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(32);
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

/// Outcome of activating a perk in the Prestige Shop.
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
        items: &'static [crate::config::RewardItem],
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nbt_and_gui_snapshot_roundtrip() {
        let progress = PlayerProgress {
            unlocked_mask: 0b1011,
            claimed_mask: 0b0010,
            prestige_points: 17,
            unlocked_perks_mask: 0b0101,
            active_perks_mask: 0b0001,
            starter_given: true,
            current_view: 2,
            selected_quest: 3,
        };
        let mut root = Compound::new();
        progress.write_to_root_nbt(&mut root);
        let loaded = PlayerProgress::from_root_nbt(&root);
        assert_eq!(loaded, progress);

        let mut percents = [0u8; QUEST_COUNT];
        percents[2] = 50;
        let snap = GuiSnapshot {
            progress: progress.clone(),
            task_percents: percents,
            chapter_order: [3, 0, 1, 2],
            team_name: "SkyBuilders".to_owned(),
            team_members: vec!["Alice".to_owned(), "Bob".to_owned()],
            pending_invites: vec!["Crew".to_owned()],
        };
        let encoded = snap.encode();
        let decoded = GuiSnapshot::decode(&encoded).expect("decode snapshot");
        assert_eq!(decoded, snap);
    }

    #[test]
    fn four_state_dependency_flow() {
        let mut progress = PlayerProgress::default();
        assert_eq!(progress.quest_status(0), QuestStatus::Available);
        assert_eq!(progress.quest_status(1), QuestStatus::Locked);

        let (unlocked, pcts) = progress.evaluate_with(|id| match id {
            "minecraft:oak_log" => 4,
            "minecraft:cobblestone" => 4,
            _ => 0,
        });
        assert_eq!(unlocked, 1);
        assert_eq!(pcts[0], 100);
        assert_eq!(pcts[2], 50);
        assert_eq!(progress.quest_status(0), QuestStatus::ReadyToClaim);
        // Quest 1 depends on 0, which is unlocked now -> Available!
        assert_eq!(progress.quest_status(1), QuestStatus::Available);
        // Quest 2 depends on 1 & 3 -> still Locked!
        assert_eq!(progress.quest_status(2), QuestStatus::Locked);

        assert_eq!(progress.claim(0, None), Some(1));
        assert_eq!(progress.quest_status(0), QuestStatus::Completed);
        assert_eq!(progress.claim(0, None), None);
    }
}
