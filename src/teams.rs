//! Persistent multiplayer Teams store for synchronized FTB Quests progress & Prestige Points.
//!
//! Stored in `<world>/horizon-mod-data/progression_book/teams.toml` via
//! `ServerHost::world_data_files()` so backups, copies, and world resets carry team state.

use crate::state::PlayerProgress;

pub const TEAMS_DATA_PATH: &str = "teams.toml";
pub const MAX_TEAM_NAME_LEN: usize = 20;
pub const MAX_TEAM_MEMBERS: usize = 16;

/// A single member or invited player entry inside a team.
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

/// Persistent record for a multiplayer quest team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamRecord {
    pub name: String,
    pub leader_uuid: u128,
    pub members: Vec<TeamMember>,
    pub invites: Vec<TeamMember>,
    /// Shared quest completion bitmask (no duplicate claims across teammates).
    pub unlocked_mask: u32,
    pub claimed_mask: u32,
    /// Shared Prestige Points pool.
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
        self.unlocked_mask |= p.unlocked_mask;
        self.claimed_mask |= p.claimed_mask;
        self.prestige_points = p.prestige_points;
    }

    pub fn apply_to_progress(&self, p: &mut PlayerProgress) {
        p.unlocked_mask = self.unlocked_mask;
        p.claimed_mask = self.claimed_mask;
        p.prestige_points = self.prestige_points;
    }

    /// Merges a joining player's unlocked progress into the team without risking duplicate claims.
    pub fn merge_joining_progress(&mut self, p: &PlayerProgress) {
        self.unlocked_mask |= p.unlocked_mask;
        // Do not overwrite claimed_mask or add PP blindly to avoid dupe exploits.
        self.claimed_mask |= p.claimed_mask;
    }
}

/// Collection of all teams in the current world save.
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
            unlocked_mask: initial.unlocked_mask,
            claimed_mask: initial.claimed_mask,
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
        // Clear any other pending invites for this player so they don't stay stale.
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

    /// Serializes the team store into clean, human-readable TOML.
    pub fn to_toml(&self) -> String {
        let mut out = String::from("version = 1\n");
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
            out.push_str(&format!("unlocked_mask = {}\n", team.unlocked_mask));
            out.push_str(&format!("claimed_mask = {}\n", team.claimed_mask));
            out.push_str(&format!("prestige_points = {}\n", team.prestige_points));
        }
        out
    }

    /// Parses a `teams.toml` written by [`Self::to_toml`].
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
                    unlocked_mask: 0,
                    claimed_mask: 0,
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
                "unlocked_mask" => team.unlocked_mask = val.parse().unwrap_or(0),
                "claimed_mask" => team.claimed_mask = val.parse().unwrap_or(0),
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
    fn team_lifecycle_invite_join_sync_and_toml_roundtrip() {
        let mut store = TeamStore::default();
        let alice = 0x1111u128;
        let bob = 0x2222u128;

        let alice_prog = PlayerProgress {
            unlocked_mask: 0b0011,
            claimed_mask: 0b0001,
            prestige_points: 4,
            ..Default::default()
        };
        let bob_prog = PlayerProgress {
            unlocked_mask: 0b0100,
            claimed_mask: 0,
            prestige_points: 0,
            ..Default::default()
        };

        let name = store
            .create_team(alice, "Alice", "SkyBuilders", &alice_prog)
            .expect("create team");
        assert_eq!(name, "SkyBuilders");
        assert!(store.create_team(alice, "Alice", "Dup", &alice_prog).is_err());

        store
            .invite_player(alice, bob, "Bob")
            .expect("invite bob");
        assert_eq!(store.pending_invites_for(bob), vec!["SkyBuilders"]);

        // Roundtrip through TOML
        let toml = store.to_toml();
        let mut loaded = TeamStore::from_toml(&toml);
        assert_eq!(loaded, store);

        loaded
            .join_team(bob, "Bob", "skybuilders", &bob_prog)
            .expect("bob joins");
        assert!(loaded.pending_invites_for(bob).is_empty());

        let team = loaded.team_of(bob).expect("bob in team");
        assert_eq!(team.members.len(), 2);
        // Bob's unlocked quest merged into team, claimed & PP stayed safe.
        assert_eq!(team.unlocked_mask, 0b0111);
        assert_eq!(team.claimed_mask, 0b0001);
        assert_eq!(team.prestige_points, 4);

        // Alice leaves -> Bob becomes leader.
        let (left_name, disbanded) = loaded.leave_team(alice).expect("alice leaves");
        assert_eq!(left_name, "SkyBuilders");
        assert!(!disbanded);
        assert_eq!(loaded.team_of(bob).unwrap().leader_uuid, bob);

        // Bob leaves -> team disbands.
        let (_, disbanded2) = loaded.leave_team(bob).expect("bob leaves");
        assert!(disbanded2);
        assert!(loaded.teams.is_empty());
    }
}
