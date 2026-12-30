//! Persistent multiplayer Teams store for synchronized FTB Quests progress & Prestige Points.
//!
//! Supports 512-bit quest bitsets (`unlocked_hex` / `claimed_hex`) with automatic fallback
//! for legacy `0.1.0` `unlocked_mask` / `claimed_mask` fields.

use crate::state::{Bitset512, PlayerProgress};

pub const TEAMS_DATA_PATH: &str = "teams.toml";
pub const MAX_TEAM_NAME_LEN: usize = 20;
pub const MAX_TEAM_MEMBERS: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamMember {
    pub uuid: u128,
    pub name: String,
}

impl TeamMember {
    pub fn format_entry(&self) -> String {
        format!("{:032x}:{}", self.uuid, sanitize_field(&self.name))
    }

    pub fn parse_entry(raw: &str) -> Option<Self> {
        let (hex, name) = raw.split_once(':')?;
        let uuid = u128::from_str_radix(hex.trim(), 16).ok()?;
        let clean = name.trim();
        if clean.is_empty() {
            return None;
        }
        Some(Self {
            uuid,
            name: clean.to_owned(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamRecord {
    pub name: String,
    pub leader_uuid: u128,
    pub members: Vec<TeamMember>,
    pub invites: Vec<TeamMember>,
    pub unlocked: Bitset512,
    pub claimed: Bitset512,
    pub prestige_points: u32,
}

impl TeamRecord {
    pub fn has_member(&self, uuid: u128) -> bool {
        self.members.iter().any(|m| m.uuid == uuid)
    }

    pub fn has_invite(&self, uuid: u128) -> bool {
        self.invites.iter().any(|i| i.uuid == uuid)
    }

    pub fn member_names(&self) -> Vec<String> {
        self.members.iter().map(|m| m.name.clone()).collect()
    }

    pub fn sync_from_progress(&mut self, p: &PlayerProgress) {
        self.unlocked.or_with(&p.unlocked);
        self.claimed.or_with(&p.claimed);
        self.prestige_points = p.prestige_points;
    }

    pub fn apply_to_progress(&self, p: &mut PlayerProgress) {
        p.unlocked = self.unlocked;
        p.claimed = self.claimed;
        p.prestige_points = self.prestige_points;
    }

    pub fn merge_joining_progress(&mut self, p: &PlayerProgress) {
        self.unlocked.or_with(&p.unlocked);
        self.claimed.or_with(&p.claimed);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TeamStore {
    pub teams: Vec<TeamRecord>,
}

fn sanitize_field(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '"' | '\\' | '\n' | '\r'))
        .take(32)
        .collect()
}

pub fn validate_team_name(name: &str) -> Result<String, &'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Team name cannot be empty.");
    }
    if trimmed.len() > MAX_TEAM_NAME_LEN {
        return Err("Team name must be 20 characters or fewer.");
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err("Team name may only use letters, numbers, '_' and '-'.");
    }
    Ok(trimmed.to_owned())
}

impl TeamStore {
    pub fn team_of(&self, uuid: u128) -> Option<&TeamRecord> {
        self.teams.iter().find(|t| t.has_member(uuid))
    }

    pub fn team_of_mut(&mut self, uuid: u128) -> Option<&mut TeamRecord> {
        self.teams.iter_mut().find(|t| t.has_member(uuid))
    }

    pub fn find_by_name(&self, name: &str) -> Option<&TeamRecord> {
        self.teams
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name.trim()))
    }

    pub fn find_by_name_mut(&mut self, name: &str) -> Option<&mut TeamRecord> {
        let needle = name.trim();
        self.teams
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(needle))
    }

    pub fn pending_invites_for(&self, uuid: u128) -> Vec<String> {
        self.teams
            .iter()
            .filter(|t| t.has_invite(uuid) && !t.has_member(uuid))
            .map(|t| t.name.clone())
            .collect()
    }

    pub fn create_team(
        &mut self,
        leader_uuid: u128,
        leader_name: &str,
        raw_name: &str,
        initial: &PlayerProgress,
    ) -> Result<String, &'static str> {
        if self.team_of(leader_uuid).is_some() {
            return Err("You are already in a team. Use /qteam leave first.");
        }
        let name = validate_team_name(raw_name)?;
        if self.find_by_name(&name).is_some() {
            return Err("A team with that name already exists.");
        }
        self.teams.push(TeamRecord {
            name: name.clone(),
            leader_uuid,
            members: vec![TeamMember {
                uuid: leader_uuid,
                name: sanitize_field(leader_name),
            }],
            invites: Vec::new(),
            unlocked: initial.unlocked,
            claimed: initial.claimed,
            prestige_points: initial.prestige_points,
        });
        Ok(name)
    }

    pub fn invite_player(
        &mut self,
        inviter_uuid: u128,
        target_uuid: u128,
        target_name: &str,
    ) -> Result<String, &'static str> {
        if self.team_of(target_uuid).is_some() {
            return Err("That player is already in a team.");
        }
        let team = self
            .team_of_mut(inviter_uuid)
            .ok_or("Create a team first with /qteam create <name>.")?;
        if team.members.len() >= MAX_TEAM_MEMBERS {
            return Err("Your team is full.");
        }
        if team.has_invite(target_uuid) {
            return Err("That player already has a pending invite.");
        }
        team.invites.push(TeamMember {
            uuid: target_uuid,
            name: sanitize_field(target_name),
        });
        Ok(team.name.clone())
    }

    pub fn join_team(
        &mut self,
        player_uuid: u128,
        player_name: &str,
        team_name: &str,
        player_progress: &PlayerProgress,
    ) -> Result<String, &'static str> {
        if self.team_of(player_uuid).is_some() {
            return Err("You are already in a team. Use /qteam leave first.");
        }
        let team = self
            .find_by_name_mut(team_name)
            .ok_or("Team not found.")?;
        if !team.has_invite(player_uuid) {
            return Err("You do not have an invite to that team.");
        }
        if team.members.len() >= MAX_TEAM_MEMBERS {
            return Err("That team is full.");
        }
        team.invites.retain(|i| i.uuid != player_uuid);
        team.members.push(TeamMember {
            uuid: player_uuid,
            name: sanitize_field(player_name),
        });
        team.merge_joining_progress(player_progress);
        let canonical = team.name.clone();
        for t in &mut self.teams {
            t.invites.retain(|i| i.uuid != player_uuid);
        }
        Ok(canonical)
    }

    pub fn leave_team(&mut self, player_uuid: u128) -> Result<(String, bool), &'static str> {
        let Some(idx) = self.teams.iter().position(|t| t.has_member(player_uuid)) else {
            return Err("You are not in a team.");
        };
        let team = &mut self.teams[idx];
        let name = team.name.clone();
        team.members.retain(|m| m.uuid != player_uuid);
        if team.members.is_empty() {
            self.teams.remove(idx);
            Ok((name, true))
        } else {
            if team.leader_uuid == player_uuid {
                team.leader_uuid = team.members[0].uuid;
            }
            Ok((name, false))
        }
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::from("version = 2\n");
        for team in &self.teams {
            out.push_str("\n[[team]]\n");
            out.push_str(&format!("name = \"{}\"\n", sanitize_field(&team.name)));
            out.push_str(&format!("leader = \"{:032x}\"\n", team.leader_uuid));
            out.push_str("members = [");
            for (i, m) in team.members.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push('"');
                out.push_str(&m.format_entry());
                out.push('"');
            }
            out.push_str("]\n");
            out.push_str("invites = [");
            for (i, inv) in team.invites.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push('"');
                out.push_str(&inv.format_entry());
                out.push('"');
            }
            out.push_str("]\n");
            out.push_str(&format!("unlocked_hex = \"{}\"\n", team.unlocked.to_hex()));
            out.push_str(&format!("claimed_hex = \"{}\"\n", team.claimed.to_hex()));
            out.push_str(&format!("prestige_points = {}\n", team.prestige_points));
        }
        out
    }

    pub fn from_toml(src: &str) -> Self {
        let mut store = Self::default();
        let mut cur: Option<TeamRecord> = None;

        for raw_line in src.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line == "[[team]]" {
                if let Some(t) = cur.take()
                    && !t.name.is_empty()
                    && !t.members.is_empty()
                {
                    store.teams.push(t);
                }
                cur = Some(TeamRecord {
                    name: String::new(),
                    leader_uuid: 0,
                    members: Vec::new(),
                    invites: Vec::new(),
                    unlocked: Bitset512::default(),
                    claimed: Bitset512::default(),
                    prestige_points: 0,
                });
                continue;
            }
            let Some(team) = cur.as_mut() else {
                continue;
            };
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "name" => team.name = unquote(val).to_owned(),
                "leader" => {
                    if let Ok(u) = u128::from_str_radix(unquote(val), 16) {
                        team.leader_uuid = u;
                    }
                }
                "members" => team.members = parse_member_array(val),
                "invites" => team.invites = parse_member_array(val),
                "unlocked_hex" => team.unlocked = Bitset512::from_hex(unquote(val)),
                "claimed_hex" => team.claimed = Bitset512::from_hex(unquote(val)),
                "unlocked_mask" => {
                    team.unlocked = Bitset512::from_u32_legacy(val.parse().unwrap_or(0));
                }
                "claimed_mask" => {
                    team.claimed = Bitset512::from_u32_legacy(val.parse().unwrap_or(0));
                }
                "prestige_points" => team.prestige_points = val.parse().unwrap_or(0),
                _ => {}
            }
        }
        if let Some(t) = cur
            && !t.name.is_empty()
            && !t.members.is_empty()
        {
            store.teams.push(t);
        }
        store
    }
}

fn unquote(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(s)
}

fn parse_member_array(val: &str) -> Vec<TeamMember> {
    let Some(inner) = val.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    inner
        .split(',')
        .map(|item| unquote(item.trim()))
        .filter_map(TeamMember::parse_entry)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_lifecycle_with_512_bit_quests() {
        let mut store = TeamStore::default();
        let alice = 0x1111u128;
        let bob = 0x2222u128;

        let mut alice_prog = PlayerProgress {
            prestige_points: 10,
            ..Default::default()
        };
        alice_prog.unlock(0);
        alice_prog.unlock(250);
        alice_prog.claimed.set(0);

        let mut bob_prog = PlayerProgress::default();
        bob_prog.unlock(180);

        store
            .create_team(alice, "Alice", "SkyForgeCrew", &alice_prog)
            .expect("create");
        store.invite_player(alice, bob, "Bob").expect("invite");

        let toml = store.to_toml();
        let mut loaded = TeamStore::from_toml(&toml);
        assert_eq!(loaded, store);

        loaded
            .join_team(bob, "Bob", "skyforgecrew", &bob_prog)
            .expect("join");
        let team = loaded.team_of(bob).unwrap();
        assert!(team.unlocked.get(0));
        assert!(team.unlocked.get(180));
        assert!(team.unlocked.get(250));
        assert!(team.claimed.get(0));
        assert_eq!(team.prestige_points, 10);
    }
}
