//! Configurable chapters, branching quest graph, ordering, and Prestige perks.
//!
//! All defaults live here and can be overridden at runtime by placing a TOML file at
//! `config/progression_book-quests.toml` in the game/server config directory.

pub const MOD_ID: &str = "progression_book";
pub const BOOK_ITEM_ID: &str = "progression_book:guide_book";
pub const MENU_ID: &str = "progression_book:guide_book";
pub const QUEST_CONFIG_PATH: &str = "progression_book-quests.toml";

/// Number of quest chapters.
pub const CHAPTER_COUNT: usize = 4;
/// View index for the Prestige Perks shop.
pub const PERKS_VIEW_INDEX: usize = CHAPTER_COUNT;
/// View index for the Multiplayer Teams panel.
pub const TEAMS_VIEW_INDEX: usize = CHAPTER_COUNT + 1;
/// Total selectable sidebar views (4 chapters + Prestige + Teams).
pub const VIEW_COUNT: usize = CHAPTER_COUNT + 2;
/// Quests per chapter in the default Skyblock layout.
pub const QUESTS_PER_CHAPTER: usize = 4;
/// Total quests across all chapters.
pub const QUEST_COUNT: usize = CHAPTER_COUNT * QUESTS_PER_CHAPTER;

/// Visual shape hint for a quest node (matching classic FTB Quests shapes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeShape {
    Square,
    Circle,
    Diamond,
}

/// Item grant included in a quest reward or repeatable prestige bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RewardItem {
    pub item_id: &'static str,
    pub count: u32,
}

/// Completion requirement for a quest task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestGoal {
    /// Player (or team member) must hold at least `count` total items matching any of `items`.
    AnyItem {
        items: &'static [&'static str],
        count: u32,
    },
    /// Player/team must have unlocked at least `required` other quests.
    CompletedQuests { required: u32 },
}

/// Static definition of a quest chapter.
#[derive(Clone, Copy, Debug)]
pub struct ChapterSpec {
    pub id: u8,
    pub slug: &'static str,
    pub order: i32,
    pub title: &'static str,
    pub short_tab: &'static str,
    pub accent_argb: u32,
    pub icon_item: &'static str,
}

/// Static definition of a single quest node in the graph.
#[derive(Clone, Copy, Debug)]
pub struct QuestSpec {
    /// Bit index in `unlocked_mask` / `claimed_mask` (`0..16`).
    pub id: u8,
    /// Chapter index (`0..4`).
    pub chapter: usize,
    /// Sort order within the chapter (for custom ordering & inspector listing).
    pub order: i32,
    /// Node top-left offset `(x, y)` inside the quest canvas area.
    pub x: f32,
    pub y: f32,
    /// Parent quest IDs that must be unlocked before this quest becomes Available.
    pub deps: &'static [u8],
    /// Visual frame shape on the node graph.
    pub shape: NodeShape,
    /// Item icon identifier drawn inside the node.
    pub icon_item: &'static str,
    /// Short title shown in the inspector and tooltip.
    pub title: &'static str,
    /// Short description shown in the inspector.
    pub description: &'static str,
    /// Concise task requirement summary.
    pub task_label: &'static str,
    /// Completion condition checked on inventory scans / crafting / pickups.
    pub goal: QuestGoal,
    /// Item rewards granted when claimed.
    pub rewards: &'static [RewardItem],
    /// Prestige Points awarded when claimed.
    pub prestige_points: u32,
    /// Human-readable reward label for tooltips and inspector.
    pub reward_hint: &'static str,
}

/// Kind of perk offered in the Prestige Shop view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerkKind {
    /// One-time unlock that toggles an infinite ambient status effect on/off.
    ToggleEffect {
        bit: u8,
        effect_id: &'static str,
        amplifier: i32,
    },
    /// Repeatable item bundle purchased with Prestige Points.
    Bundle { items: &'static [RewardItem] },
}

/// Static definition of a Prestige Shop entry.
#[derive(Clone, Copy, Debug)]
pub struct PerkSpec {
    pub index: u8,
    pub name: &'static str,
    pub summary: &'static str,
    pub cost: u32,
    pub kind: PerkKind,
}

pub const CHAPTERS: [ChapterSpec; CHAPTER_COUNT] = [
    ChapterSpec {
        id: 0,
        slug: "getting_started",
        order: 0,
        title: "Getting Started",
        short_tab: "Start",
        accent_argb: 0xFF4A_DE80,
        icon_item: "minecraft:oak_sapling",
    },
    ChapterSpec {
        id: 1,
        slug: "automation",
        order: 1,
        title: "Automation",
        short_tab: "Auto",
        accent_argb: 0xFF38_BDF8,
        icon_item: "minecraft:hopper",
    },
    ChapterSpec {
        id: 2,
        slug: "farming_mobs",
        order: 2,
        title: "Farming & Mobs",
        short_tab: "Farm",
        accent_argb: 0xFFF5_9E0B,
        icon_item: "minecraft:wheat",
    },
    ChapterSpec {
        id: 3,
        slug: "end_game",
        order: 3,
        title: "End Game & Prestige",
        short_tab: "End Game",
        accent_argb: 0xFFC0_84FC,
        icon_item: "minecraft:nether_star",
    },
];

/// Branching FTB Quests node layout inside the 178x180 quest canvas.
/// Node boxes are 26x26, positioned cleanly with space for connector lines.
pub const QUESTS: [QuestSpec; QUEST_COUNT] = [
    // --- Chapter 0: Getting Started ---
    QuestSpec {
        id: 0,
        chapter: 0,
        order: 0,
        x: 16.0,
        y: 72.0,
        deps: &[],
        shape: NodeShape::Square,
        icon_item: "minecraft:oak_log",
        title: "Gather Wood",
        description: "Punch your first tree and collect timber to start Skyblock.",
        task_label: "Hold 4 logs (any type)",
        goal: QuestGoal::AnyItem {
            items: &[
                "minecraft:oak_log",
                "minecraft:spruce_log",
                "minecraft:birch_log",
                "minecraft:jungle_log",
                "minecraft:acacia_log",
                "minecraft:dark_oak_log",
                "minecraft:mangrove_log",
                "minecraft:cherry_log",
            ],
            count: 4,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:oak_sapling",
                count: 4,
            },
            RewardItem {
                item_id: "minecraft:apple",
                count: 2,
            },
        ],
        prestige_points: 1,
        reward_hint: "4x Sapling, 2x Apple",
    },
    QuestSpec {
        id: 1,
        chapter: 0,
        order: 1,
        x: 74.0,
        y: 34.0,
        deps: &[0],
        shape: NodeShape::Square,
        icon_item: "minecraft:crafting_table",
        title: "Crafting Table",
        description: "Turn planks into a workbench to unlock proper crafting.",
        task_label: "Hold 1 Crafting Table",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:crafting_table"],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:oak_planks",
                count: 16,
            },
            RewardItem {
                item_id: "minecraft:stick",
                count: 8,
            },
        ],
        prestige_points: 1,
        reward_hint: "16x Planks, 8x Stick",
    },
    QuestSpec {
        id: 2,
        chapter: 0,
        order: 3,
        x: 132.0,
        y: 72.0,
        deps: &[1, 3],
        shape: NodeShape::Square,
        icon_item: "minecraft:cobblestone",
        title: "First Cobblestone",
        description: "Mine your first batch of stone to leave the wooden age.",
        task_label: "Gather 8 Cobblestone",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:cobblestone"],
            count: 8,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:stone_pickaxe",
                count: 1,
            },
            RewardItem {
                item_id: "minecraft:torch",
                count: 16,
            },
        ],
        prestige_points: 1,
        reward_hint: "1x Stone Pick, 16x Torch",
    },
    QuestSpec {
        id: 3,
        chapter: 0,
        order: 2,
        x: 74.0,
        y: 110.0,
        deps: &[0],
        shape: NodeShape::Circle,
        icon_item: "minecraft:oak_sapling",
        title: "Sapling & Dirt",
        description: "Secure saplings and dirt to keep your island sustainable.",
        task_label: "Hold 1 Sapling or Dirt",
        goal: QuestGoal::AnyItem {
            items: &[
                "minecraft:oak_sapling",
                "minecraft:spruce_sapling",
                "minecraft:birch_sapling",
                "minecraft:dirt",
            ],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:bone_meal",
                count: 8,
            },
            RewardItem {
                item_id: "minecraft:dirt",
                count: 4,
            },
        ],
        prestige_points: 1,
        reward_hint: "8x Bone Meal, 4x Dirt",
    },
    // --- Chapter 1: Automation ---
    QuestSpec {
        id: 4,
        chapter: 1,
        order: 0,
        x: 16.0,
        y: 72.0,
        deps: &[],
        shape: NodeShape::Square,
        icon_item: "minecraft:furnace",
        title: "Cobble Gen",
        description: "Set up passive stone generation or a trusty furnace.",
        task_label: "Cobble Gen or 1 Furnace",
        goal: QuestGoal::AnyItem {
            items: &[
                "cobblegen:tier_1",
                "cobblegen:tier_2",
                "cobblegen:tier_3",
                "cobblegen:tier_4",
                "cobblegen:tier_5",
                "minecraft:furnace",
            ],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:coal",
                count: 8,
            },
            RewardItem {
                item_id: "minecraft:iron_pickaxe",
                count: 1,
            },
        ],
        prestige_points: 2,
        reward_hint: "8x Coal, 1x Iron Pick",
    },
    QuestSpec {
        id: 5,
        chapter: 1,
        order: 1,
        x: 74.0,
        y: 34.0,
        deps: &[4],
        shape: NodeShape::Square,
        icon_item: "minecraft:raw_iron",
        title: "Sieve or Furnace",
        description: "Process gravel or smelt raw ores for metals.",
        task_label: "1 Furnace or Oak Sieve",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:furnace", "exdeorum:oak_sieve"],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:coal",
                count: 16,
            },
            RewardItem {
                item_id: "minecraft:raw_iron",
                count: 4,
            },
        ],
        prestige_points: 2,
        reward_hint: "16x Coal, 4x Raw Iron",
    },
    QuestSpec {
        id: 6,
        chapter: 1,
        order: 2,
        x: 74.0,
        y: 110.0,
        deps: &[4],
        shape: NodeShape::Circle,
        icon_item: "minecraft:chest",
        title: "Storage Chest",
        description: "Organize your growing Skyblock resource stash.",
        task_label: "Craft or hold 1 Chest",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:chest"],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:chest",
                count: 2,
            },
            RewardItem {
                item_id: "minecraft:oak_planks",
                count: 8,
            },
        ],
        prestige_points: 1,
        reward_hint: "2x Chest, 8x Planks",
    },
    QuestSpec {
        id: 7,
        chapter: 1,
        order: 3,
        x: 132.0,
        y: 72.0,
        deps: &[5, 6],
        shape: NodeShape::Square,
        icon_item: "minecraft:hopper",
        title: "Trash Can / Hopper",
        description: "Automate item transfer or void unwanted drops.",
        task_label: "1 Hopper or Trash Can",
        goal: QuestGoal::AnyItem {
            items: &[
                "minecraft:hopper",
                "trashcans:item_trash_can",
                "trashcans:liquid_trash_can",
                "trashcans:energy_trash_can",
            ],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:hopper",
                count: 1,
            },
            RewardItem {
                item_id: "minecraft:redstone",
                count: 4,
            },
        ],
        prestige_points: 2,
        reward_hint: "1x Hopper, 4x Redstone",
    },
    // --- Chapter 2: Farming & Mobs ---
    QuestSpec {
        id: 8,
        chapter: 2,
        order: 0,
        x: 16.0,
        y: 34.0,
        deps: &[],
        shape: NodeShape::Circle,
        icon_item: "minecraft:wheat",
        title: "Wheat / Sugar Cane",
        description: "Start a reliable crop farm to stay well-fed.",
        task_label: "4 Wheat or Sugar Cane",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:wheat", "minecraft:sugar_cane"],
            count: 4,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:bread",
                count: 8,
            },
            RewardItem {
                item_id: "minecraft:wheat_seeds",
                count: 8,
            },
        ],
        prestige_points: 2,
        reward_hint: "8x Bread, 8x Seeds",
    },
    QuestSpec {
        id: 9,
        chapter: 2,
        order: 1,
        x: 16.0,
        y: 110.0,
        deps: &[],
        shape: NodeShape::Circle,
        icon_item: "minecraft:bone_meal",
        title: "Bone Meal",
        description: "Accelerate saplings and crops with bone meal.",
        task_label: "Gather 4 Bone Meal",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:bone_meal"],
            count: 4,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:bone_meal",
                count: 16,
            },
            RewardItem {
                item_id: "minecraft:oak_sapling",
                count: 4,
            },
        ],
        prestige_points: 1,
        reward_hint: "16x Bone Meal, 4x Sapling",
    },
    QuestSpec {
        id: 10,
        chapter: 2,
        order: 2,
        x: 74.0,
        y: 72.0,
        deps: &[8, 9],
        shape: NodeShape::Square,
        icon_item: "minecraft:bone",
        title: "Mob Drops / Bag",
        description: "Slay hostile mobs or open a Skyblock loot bag.",
        task_label: "Mob drop or Loot Bag",
        goal: QuestGoal::AnyItem {
            items: &[
                "minecraft:rotten_flesh",
                "minecraft:bone",
                "minecraft:string",
                "minecraft:gunpowder",
                "minecraft:ender_pearl",
                "lootbags:common_bag",
                "lootbags:uncommon_bag",
                "lootbags:rare_bag",
            ],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:golden_carrot",
                count: 4,
            },
            RewardItem {
                item_id: "minecraft:emerald",
                count: 1,
            },
        ],
        prestige_points: 2,
        reward_hint: "4x Gold Carrot, 1x Emerald",
    },
    QuestSpec {
        id: 11,
        chapter: 2,
        order: 3,
        x: 132.0,
        y: 72.0,
        deps: &[10],
        shape: NodeShape::Square,
        icon_item: "minecraft:iron_ingot",
        title: "Iron Ingot",
        description: "Smelt enough iron for buckets, tools, and automation.",
        task_label: "Gather 4 Iron Ingots",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:iron_ingot"],
            count: 4,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:iron_ingot",
                count: 4,
            },
            RewardItem {
                item_id: "minecraft:bucket",
                count: 1,
            },
        ],
        prestige_points: 3,
        reward_hint: "4x Iron, 1x Bucket",
    },
    // --- Chapter 3: End Game & Prestige ---
    QuestSpec {
        id: 12,
        chapter: 3,
        order: 0,
        x: 16.0,
        y: 34.0,
        deps: &[],
        shape: NodeShape::Diamond,
        icon_item: "minecraft:diamond",
        title: "Diamond",
        description: "Acquire a gleaming diamond to enter the late game.",
        task_label: "Obtain 1 Diamond",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:diamond"],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:diamond",
                count: 2,
            },
            RewardItem {
                item_id: "minecraft:experience_bottle",
                count: 16,
            },
        ],
        prestige_points: 4,
        reward_hint: "2x Diamond, 16x XP Bottle",
    },
    QuestSpec {
        id: 13,
        chapter: 3,
        order: 1,
        x: 16.0,
        y: 110.0,
        deps: &[],
        shape: NodeShape::Square,
        icon_item: "minecraft:obsidian",
        title: "Nether Portal",
        description: "Cast or mine obsidian to reach the Nether.",
        task_label: "Gather 4 Obsidian",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:obsidian"],
            count: 4,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:flint_and_steel",
                count: 1,
            },
            RewardItem {
                item_id: "minecraft:obsidian",
                count: 4,
            },
        ],
        prestige_points: 4,
        reward_hint: "1x Flint&Steel, 4x Obs.",
    },
    QuestSpec {
        id: 14,
        chapter: 3,
        order: 2,
        x: 74.0,
        y: 72.0,
        deps: &[12, 13],
        shape: NodeShape::Square,
        icon_item: "minecraft:gold_block",
        title: "Gold Block",
        description: "Compact nine gold ingots into a solid block of wealth.",
        task_label: "Hold 1 Gold Block",
        goal: QuestGoal::AnyItem {
            items: &["minecraft:gold_block"],
            count: 1,
        },
        rewards: &[
            RewardItem {
                item_id: "minecraft:golden_apple",
                count: 4,
            },
            RewardItem {
                item_id: "minecraft:emerald",
                count: 2,
            },
        ],
        prestige_points: 5,
        reward_hint: "4x Gold Apple, 2x Emerald",
    },
    QuestSpec {
        id: 15,
        chapter: 3,
        order: 3,
        x: 132.0,
        y: 72.0,
        deps: &[14],
        shape: NodeShape::Diamond,
        icon_item: "minecraft:nether_star",
        title: "Unlock Prestige",
        description: "Master Skyblock by completing 8 other quests.",
        task_label: "Complete 8 other quests",
        goal: QuestGoal::CompletedQuests { required: 8 },
        rewards: &[
            RewardItem {
                item_id: "minecraft:nether_star",
                count: 1,
            },
            RewardItem {
                item_id: "minecraft:diamond",
                count: 4,
            },
        ],
        prestige_points: 10,
        reward_hint: "1x Nether Star, 4x Diamond",
    },
];

pub const PERKS: [PerkSpec; 6] = [
    PerkSpec {
        index: 0,
        name: "Haste I",
        summary: "Permanent mining speed",
        cost: 3,
        kind: PerkKind::ToggleEffect {
            bit: 0,
            effect_id: "minecraft:haste",
            amplifier: 0,
        },
    },
    PerkSpec {
        index: 1,
        name: "Swiftness I",
        summary: "Permanent move speed",
        cost: 3,
        kind: PerkKind::ToggleEffect {
            bit: 1,
            effect_id: "minecraft:speed",
            amplifier: 0,
        },
    },
    PerkSpec {
        index: 2,
        name: "Night Vision",
        summary: "Permanent dark sight",
        cost: 2,
        kind: PerkKind::ToggleEffect {
            bit: 2,
            effect_id: "minecraft:night_vision",
            amplifier: 0,
        },
    },
    PerkSpec {
        index: 3,
        name: "Starter Bundle",
        summary: "Planks, Cobble, Coal, Steak",
        cost: 2,
        kind: PerkKind::Bundle {
            items: &[
                RewardItem {
                    item_id: "minecraft:oak_planks",
                    count: 16,
                },
                RewardItem {
                    item_id: "minecraft:cobblestone",
                    count: 16,
                },
                RewardItem {
                    item_id: "minecraft:coal",
                    count: 8,
                },
                RewardItem {
                    item_id: "minecraft:cooked_beef",
                    count: 4,
                },
            ],
        },
    },
    PerkSpec {
        index: 4,
        name: "Ore Cache",
        summary: "Iron, Gold, Diamond, Redstone",
        cost: 4,
        kind: PerkKind::Bundle {
            items: &[
                RewardItem {
                    item_id: "minecraft:iron_ingot",
                    count: 8,
                },
                RewardItem {
                    item_id: "minecraft:gold_ingot",
                    count: 4,
                },
                RewardItem {
                    item_id: "minecraft:diamond",
                    count: 2,
                },
                RewardItem {
                    item_id: "minecraft:redstone",
                    count: 16,
                },
            ],
        },
    },
    PerkSpec {
        index: 5,
        name: "Skyblock Boost",
        summary: "Bone Meal, Torch, Bucket, Obs.",
        cost: 3,
        kind: PerkKind::Bundle {
            items: &[
                RewardItem {
                    item_id: "minecraft:bone_meal",
                    count: 32,
                },
                RewardItem {
                    item_id: "minecraft:torch",
                    count: 16,
                },
                RewardItem {
                    item_id: "minecraft:bucket",
                    count: 2,
                },
                RewardItem {
                    item_id: "minecraft:obsidian",
                    count: 4,
                },
            ],
        },
    },
];

/// Runtime-customizable ordering & position overrides loaded from `config/progression_book-quests.toml`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutOverrides {
    pub chapter_order: [Option<i32>; CHAPTER_COUNT],
    pub quest_order: [Option<i32>; QUEST_COUNT],
    pub quest_pos: [Option<[f32; 2]>; QUEST_COUNT],
    pub quest_pp: [Option<u32>; QUEST_COUNT],
}

impl LayoutOverrides {
    /// Parses a minimal TOML override file supporting `[[chapter]]` and `[[quest]]` tables.
    pub fn parse_toml(src: &str) -> Self {
        let mut out = Self::default();
        enum Section {
            None,
            Chapter {
                id: Option<usize>,
                order: Option<i32>,
            },
            Quest {
                id: Option<usize>,
                order: Option<i32>,
                x: Option<f32>,
                y: Option<f32>,
                pp: Option<u32>,
            },
        }
        let commit = |out: &mut Self, sec: Section| match sec {
            Section::Chapter {
                id: Some(id),
                order,
            } if id < CHAPTER_COUNT => {
                if order.is_some() {
                    out.chapter_order[id] = order;
                }
            }
            Section::Quest {
                id: Some(id),
                order,
                x,
                y,
                pp,
            } if id < QUEST_COUNT => {
                if order.is_some() {
                    out.quest_order[id] = order;
                }
                if let (Some(px), Some(py)) = (x, y) {
                    out.quest_pos[id] = Some([px.clamp(0.0, 150.0), py.clamp(0.0, 140.0)]);
                }
                if pp.is_some() {
                    out.quest_pp[id] = pp;
                }
            }
            _ => {}
        };

        let mut cur = Section::None;
        for raw_line in src.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line == "[[chapter]]" {
                commit(&mut out, cur);
                cur = Section::Chapter {
                    id: None,
                    order: None,
                };
                continue;
            }
            if line == "[[quest]]" {
                commit(&mut out, cur);
                cur = Section::Quest {
                    id: None,
                    order: None,
                    x: None,
                    y: None,
                    pp: None,
                };
                continue;
            }
            if line.starts_with('[') {
                commit(&mut out, cur);
                cur = Section::None;
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match &mut cur {
                Section::Chapter { id, order } => match key {
                    "id" => *id = val.parse::<usize>().ok(),
                    "order" => *order = val.parse::<i32>().ok(),
                    _ => {}
                },
                Section::Quest {
                    id,
                    order,
                    x,
                    y,
                    pp,
                } => match key {
                    "id" => *id = val.parse::<usize>().ok(),
                    "order" => *order = val.parse::<i32>().ok(),
                    "x" => *x = val.parse::<f32>().ok(),
                    "y" => *y = val.parse::<f32>().ok(),
                    "prestige_points" => *pp = val.parse::<u32>().ok(),
                    _ => {}
                },
                Section::None => {}
            }
        }
        commit(&mut out, cur);
        out
    }

    pub fn chapter_sort_key(&self, chapter_id: usize) -> i32 {
        self.chapter_order
            .get(chapter_id)
            .copied()
            .flatten()
            .unwrap_or_else(|| CHAPTERS[chapter_id].order)
    }

    pub fn quest_sort_key(&self, quest_id: usize) -> i32 {
        self.quest_order
            .get(quest_id)
            .copied()
            .flatten()
            .unwrap_or_else(|| QUESTS[quest_id].order)
    }

    pub fn quest_pos(&self, quest: &QuestSpec) -> [f32; 2] {
        self.quest_pos
            .get(quest.id as usize)
            .copied()
            .flatten()
            .unwrap_or([quest.x, quest.y])
    }

    pub fn quest_prestige_points(&self, quest: &QuestSpec) -> u32 {
        self.quest_pp
            .get(quest.id as usize)
            .copied()
            .flatten()
            .unwrap_or(quest.prestige_points)
    }

    /// Returns chapter indices sorted by configured `order`.
    pub fn ordered_chapters(&self) -> Vec<usize> {
        let mut ids: Vec<usize> = (0..CHAPTER_COUNT).collect();
        ids.sort_by_key(|&id| (self.chapter_sort_key(id), id));
        ids
    }
}

/// Returns all quests belonging to `chapter` (`0..4`).
pub fn chapter_quests(chapter: usize) -> impl Iterator<Item = &'static QuestSpec> {
    QUESTS.iter().filter(move |q| q.chapter == chapter)
}

/// Finds a quest by its ID (`0..16`).
pub fn quest_by_id(id: u8) -> Option<&'static QuestSpec> {
    QUESTS.iter().find(|q| q.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quests_chapters_and_deps_are_valid() {
        assert_eq!(QUESTS.len(), QUEST_COUNT);
        for (idx, q) in QUESTS.iter().enumerate() {
            assert_eq!(q.id as usize, idx);
            assert!(q.chapter < CHAPTER_COUNT);
            assert!(!q.rewards.is_empty());
            assert!(q.prestige_points > 0);
            for &dep in q.deps {
                assert!((dep as usize) < QUEST_COUNT, "invalid dep {dep} on quest {}", q.id);
                assert_ne!(dep, q.id, "self-dep on quest {}", q.id);
            }
        }
        for ch in 0..CHAPTER_COUNT {
            assert_eq!(chapter_quests(ch).count(), QUESTS_PER_CHAPTER);
        }
    }

    #[test]
    fn perk_indices_and_toggle_bits_are_unique() {
        let mut toggle_bits = 0u32;
        for (idx, perk) in PERKS.iter().enumerate() {
            assert_eq!(perk.index as usize, idx);
            assert!(perk.cost > 0);
            if let PerkKind::ToggleEffect { bit, .. } = perk.kind {
                let mask = 1u32 << bit;
                assert_eq!(toggle_bits & mask, 0, "duplicate toggle bit {bit}");
                toggle_bits |= mask;
            }
        }
    }

    #[test]
    fn toml_layout_overrides_reorder_and_reposition() {
        let sample = r#"
# Custom chapter ordering
[[chapter]]
id = 3
order = -1

[[quest]]
id = 0
order = 10
x = 40.5
y = 90.0
prestige_points = 5
"#;
        let ov = LayoutOverrides::parse_toml(sample);
        assert_eq!(ov.ordered_chapters()[0], 3);
        assert_eq!(ov.quest_pos(&QUESTS[0]), [40.5, 90.0]);
        assert_eq!(ov.quest_sort_key(0), 10);
        assert_eq!(ov.quest_prestige_points(&QUESTS[0]), 5);
        assert_eq!(ov.quest_prestige_points(&QUESTS[1]), QUESTS[1].prestige_points);
    }
}
