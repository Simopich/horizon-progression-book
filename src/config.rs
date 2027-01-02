//! Dynamic quest chapters, branching node graph, TOML loader, and Prestige perks.
//!
//! By default, `progression_book` loads a full custom quest book from
//! `config/progression_book-quests.toml` when present. If absent, it falls back
//! to the built-in 16-quest Skyblock starter book.

pub const MOD_ID: &str = "progression_book";
pub const BOOK_ITEM_ID: &str = "progression_book:guide_book";
pub const MENU_ID: &str = "progression_book:guide_book";
pub const QUEST_CONFIG_PATH: &str = "progression_book-quests.toml";

/// Maximum number of quests tracked by the 512-bit progression bitset (`0..512`).
pub const MAX_QUESTS: usize = 512;
/// Maximum number of custom chapters supported.
pub const MAX_CHAPTERS: usize = 64;

/// Sentinel view IDs stored in `PlayerProgress::current_view`.
pub const VIEW_PERKS: u16 = 0xFFFE;
pub const VIEW_TEAMS: u16 = 0xFFFF;

/// Visual shape hint for a quest node (classic FTB Quests shapes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeShape {
    Square,
    Circle,
    Diamond,
}

impl NodeShape {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "circle" | "c" => Self::Circle,
            "diamond" | "d" | "hexagon" => Self::Diamond,
            _ => Self::Square,
        }
    }
}

/// Item count pair used in rewards and `AllItems` goals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemAmount {
    pub item_id: String,
    pub count: u32,
}

/// Completion requirement for a quest task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuestGoal {
    /// Player must hold at least `count` total items matching any of `items` (OR).
    AnyItem { items: Vec<String>, count: u32 },
    /// Player must hold every `(item_id, count)` requirement simultaneously (AND).
    AllItems { items: Vec<ItemAmount> },
    /// Player/team must have unlocked at least `required` other quests.
    CompletedQuests { required: u32 },
}

/// Definition of a quest chapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterSpec {
    pub id: u16,
    pub slug: String,
    pub order: i32,
    pub title: String,
    pub short_tab: String,
    pub accent_argb: u32,
    pub icon_item: String,
}

/// Definition of a single quest node in a chapter's branching graph.
#[derive(Clone, Debug, PartialEq)]
pub struct QuestSpec {
    /// Unique bit index in `[u64; 8]` (`0..MAX_QUESTS`).
    pub id: u16,
    /// Owning chapter ID.
    pub chapter: u16,
    /// Sort order within the chapter.
    pub order: i32,
    /// Node top-left offset `(x, y)` in virtual canvas coordinates.
    pub x: f32,
    pub y: f32,
    /// Parent quest IDs that must be unlocked/claimed before this quest becomes Available.
    pub deps: Vec<u16>,
    /// Visual frame shape on the node graph.
    pub shape: NodeShape,
    /// Item icon identifier drawn inside the node.
    pub icon_item: String,
    /// Short title shown in the inspector and tooltip.
    pub title: String,
    /// Short description shown in the inspector.
    pub description: String,
    /// Concise task requirement summary.
    pub task_label: String,
    /// Completion condition checked on inventory scans / crafting / pickups.
    pub goal: QuestGoal,
    /// Item rewards granted when claimed.
    pub rewards: Vec<ItemAmount>,
    /// Prestige Points awarded when claimed.
    pub prestige_points: u32,
    /// Human-readable reward summary for tooltips and inspector.
    pub reward_hint: String,
}

/// Loaded quest book (full custom TOML, legacy override book, or explicit load error).
#[derive(Clone, Debug)]
pub struct QuestBook {
    pub title: String,
    pub chapters: Vec<ChapterSpec>,
    pub quests: Vec<QuestSpec>,
    /// Present when no valid custom quest book could be loaded.
    pub load_error: Option<String>,
}

impl QuestBook {
    /// Returns an empty quest book carrying a human-readable load error for the UI.
    pub fn error_book(message: impl Into<String>) -> Self {
        Self {
            title: "Quest Load Error".to_owned(),
            chapters: Vec::new(),
            quests: Vec::new(),
            load_error: Some(message.into()),
        }
    }

    pub fn total_quests(&self) -> usize {
        self.quests.len()
    }

    pub fn chapter_by_id(&self, id: u16) -> Option<&ChapterSpec> {
        self.chapters.iter().find(|c| c.id == id)
    }

    pub fn quest_by_id(&self, id: u16) -> Option<&QuestSpec> {
        self.quests.iter().find(|q| q.id == id)
    }

    /// Chapters sorted ascending by `(order, id)`.
    pub fn ordered_chapters(&self) -> Vec<&ChapterSpec> {
        let mut out: Vec<&ChapterSpec> = self.chapters.iter().collect();
        out.sort_by_key(|c| (c.order, c.id));
        out
    }

    /// Quests in `chapter_id`, sorted ascending by `(order, id)`.
    pub fn chapter_quests(&self, chapter_id: u16) -> Vec<&QuestSpec> {
        let mut out: Vec<&QuestSpec> = self
            .quests
            .iter()
            .filter(|q| q.chapter == chapter_id)
            .collect();
        out.sort_by_key(|q| (q.order, q.id));
        out
    }

    pub fn first_chapter_id(&self) -> u16 {
        self.ordered_chapters()
            .first()
            .map(|c| c.id)
            .unwrap_or(0)
    }

    pub fn first_quest_in_chapter(&self, chapter_id: u16) -> Option<u16> {
        self.chapter_quests(chapter_id).first().map(|q| q.id)
    }

    /// Parses a `progression_book-quests.toml` file.
    ///
    /// - If `[[chapter]]` / `[[quest]]` entries carry full definitions (with `title`),
    ///   they replace the built-in book completely (supporting up to 64 chapters and 512 quests).
    /// - If entries only specify overrides (`id`, `order`, `x`, `y`, `prestige_points`),
    ///   they patch the built-in default book for backwards compatibility with `0.1.0`.
    pub fn from_toml(src: &str) -> Self {
        let mut title: Option<String> = None;
        let mut raw_chapters: Vec<RawChapter> = Vec::new();
        let mut raw_quests: Vec<RawQuest> = Vec::new();

        enum Sec {
            Root,
            Chapter(usize),
            Quest(usize),
        }
        let mut sec = Sec::Root;

        for raw_line in src.lines() {
            let line = strip_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line == "[[chapter]]" {
                if raw_chapters.len() < MAX_CHAPTERS {
                    let idx = raw_chapters.len();
                    raw_chapters.push(RawChapter::default());
                    sec = Sec::Chapter(idx);
                } else {
                    sec = Sec::Root;
                }
                continue;
            }
            if line == "[[quest]]" {
                if raw_quests.len() < MAX_QUESTS {
                    let idx = raw_quests.len();
                    raw_quests.push(RawQuest::default());
                    sec = Sec::Quest(idx);
                } else {
                    sec = Sec::Root;
                }
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match sec {
                Sec::Root => {
                    if key == "title" {
                        title = Some(unquote(val));
                    }
                }
                Sec::Chapter(idx) => {
                    let ch = &mut raw_chapters[idx];
                    match key {
                        "id" => ch.id = val.parse().ok(),
                        "slug" => ch.slug = Some(unquote(val)),
                        "order" => ch.order = val.parse().ok(),
                        "title" => ch.title = Some(unquote(val)),
                        "short_tab" => ch.short_tab = Some(unquote(val)),
                        "icon" | "icon_item" => ch.icon_item = Some(unquote(val)),
                        "accent" | "accent_argb" => ch.accent_argb = parse_color(val),
                        _ => {}
                    }
                }
                Sec::Quest(idx) => {
                    let q = &mut raw_quests[idx];
                    match key {
                        "id" => q.id = val.parse().ok(),
                        "chapter" => q.chapter = val.parse().ok(),
                        "order" => q.order = val.parse().ok(),
                        "x" => q.x = val.parse().ok(),
                        "y" => q.y = val.parse().ok(),
                        "deps" => q.deps = Some(parse_u16_array(val)),
                        "shape" => q.shape = Some(NodeShape::parse(&unquote(val))),
                        "icon" | "icon_item" => q.icon_item = Some(unquote(val)),
                        "title" => q.title = Some(unquote(val)),
                        "description" | "desc" => q.description = Some(unquote(val)),
                        "task_label" | "task" => q.task_label = Some(unquote(val)),
                        "goal_type" => q.goal_type = Some(unquote(val)),
                        "goal_items" | "items" => q.goal_items = Some(parse_string_array(val)),
                        "goal_count" | "count" => q.goal_count = val.parse().ok(),
                        "goal_required" | "required" => q.goal_required = val.parse().ok(),
                        "rewards" => q.rewards = Some(parse_item_amount_array(val)),
                        "reward_hint" => q.reward_hint = Some(unquote(val)),
                        "prestige_points" | "pp" => q.prestige_points = val.parse().ok(),
                        _ => {}
                    }
                }
            }
        }

        let is_full_definition = raw_quests.iter().any(|q| q.title.is_some())
            || raw_chapters.iter().any(|c| c.title.is_some());

        if !is_full_definition {
            if raw_chapters.is_empty() && raw_quests.is_empty() {
                return Self::error_book(
                    "Quest file contains no [[chapter]] or [[quest]] definitions.",
                );
            }
            let mut book = Self::default_skyblock();
            if let Some(t) = title {
                book.title = t;
            }
            for rc in raw_chapters {
                if let Some(id) = rc.id
                    && let Some(ch) = book.chapters.iter_mut().find(|c| c.id == id)
                    && let Some(ord) = rc.order
                {
                    ch.order = ord;
                }
            }
            for rq in raw_quests {
                if let Some(id) = rq.id
                    && let Some(q) = book.quests.iter_mut().find(|q| q.id == id)
                {
                    if let Some(ord) = rq.order {
                        q.order = ord;
                    }
                    if let Some(x) = rq.x {
                        q.x = x;
                    }
                    if let Some(y) = rq.y {
                        q.y = y;
                    }
                    if let Some(pp) = rq.prestige_points {
                        q.prestige_points = pp;
                    }
                }
            }
            return book;
        }

        let mut chapters = Vec::new();
        for (idx, rc) in raw_chapters.into_iter().enumerate() {
            let id = rc.id.unwrap_or(idx as u16);
            let ch_title = rc.title.unwrap_or_else(|| format!("Chapter {}", id + 1));
            let short_tab = rc
                .short_tab
                .unwrap_or_else(|| ch_title.chars().take(10).collect());
            chapters.push(ChapterSpec {
                id,
                slug: rc.slug.unwrap_or_else(|| format!("chapter_{id}")),
                order: rc.order.unwrap_or(idx as i32),
                title: ch_title,
                short_tab,
                accent_argb: rc.accent_argb.unwrap_or(0xFF4A_DE80),
                icon_item: rc
                    .icon_item
                    .unwrap_or_else(|| "minecraft:book".to_owned()),
            });
        }

        let mut quests = Vec::new();
        for (idx, rq) in raw_quests.into_iter().enumerate() {
            let id = rq.id.unwrap_or(idx as u16);
            if (id as usize) >= MAX_QUESTS {
                continue;
            }
            let goal_type = rq
                .goal_type
                .unwrap_or_else(|| "any_item".to_owned())
                .to_ascii_lowercase();
            let raw_items = rq.goal_items.unwrap_or_default();
            let goal = match goal_type.as_str() {
                "completed_quests" | "quests" => QuestGoal::CompletedQuests {
                    required: rq.goal_required.unwrap_or(rq.goal_count.unwrap_or(1)).max(1),
                },
                "all_items" | "all" => {
                    let parsed = raw_items
                        .into_iter()
                        .map(|entry| parse_single_item_amount(&entry))
                        .collect();
                    QuestGoal::AllItems { items: parsed }
                }
                _ => QuestGoal::AnyItem {
                    items: raw_items,
                    count: rq.goal_count.unwrap_or(1).max(1),
                },
            };
            let rewards = rq.rewards.unwrap_or_default();
            let reward_hint = rq.reward_hint.unwrap_or_else(|| {
                if rewards.is_empty() {
                    "Prestige only".to_owned()
                } else {
                    rewards
                        .iter()
                        .take(3)
                        .map(|r| {
                            let short = r.item_id.split(':').next_back().unwrap_or(&r.item_id);
                            format!("{}x {short}", r.count)
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            });
            let icon_item = rq.icon_item.unwrap_or_else(|| match &goal {
                QuestGoal::AnyItem { items, .. } => items
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "minecraft:book".to_owned()),
                QuestGoal::AllItems { items } => items
                    .first()
                    .map(|i| i.item_id.clone())
                    .unwrap_or_else(|| "minecraft:book".to_owned()),
                QuestGoal::CompletedQuests { .. } => "minecraft:nether_star".to_owned(),
            });
            let q_title = rq.title.unwrap_or_else(|| format!("Quest {id}"));
            let task_label = rq.task_label.unwrap_or_else(|| match &goal {
                QuestGoal::CompletedQuests { required } => format!("Complete {required} quests"),
                QuestGoal::AnyItem { count, .. } => format!("Gather {count} matching item(s)"),
                QuestGoal::AllItems { items } => format!("Hold {} required items", items.len()),
            });
            quests.push(QuestSpec {
                id,
                chapter: rq.chapter.unwrap_or(0),
                order: rq.order.unwrap_or(idx as i32),
                x: rq.x.unwrap_or(16.0),
                y: rq.y.unwrap_or(72.0),
                deps: rq.deps.unwrap_or_default(),
                shape: rq.shape.unwrap_or(NodeShape::Square),
                icon_item,
                title: q_title,
                description: rq.description.unwrap_or_default(),
                task_label,
                goal,
                rewards,
                prestige_points: rq.prestige_points.unwrap_or(1),
                reward_hint,
            });
        }

        if chapters.is_empty() || quests.is_empty() {
            return Self::error_book(format!(
                "Quest file has {} chapter(s) and {} quest(s); expected at least 1 of each.",
                chapters.len(),
                quests.len()
            ));
        }

        Self {
            title: title.unwrap_or_else(|| "Progression Quests".to_owned()),
            chapters,
            quests,
            load_error: None,
        }
    }

    /// Built-in 4-chapter, 16-quest Skyblock starter book (used when no custom TOML is installed).
    pub fn default_skyblock() -> Self {
        let chapters = vec![
            ChapterSpec {
                id: 0,
                slug: "getting_started".into(),
                order: 0,
                title: "Getting Started".into(),
                short_tab: "Start".into(),
                accent_argb: 0xFF4A_DE80,
                icon_item: "minecraft:oak_sapling".into(),
            },
            ChapterSpec {
                id: 1,
                slug: "automation".into(),
                order: 1,
                title: "Automation".into(),
                short_tab: "Auto".into(),
                accent_argb: 0xFF38_BDF8,
                icon_item: "minecraft:hopper".into(),
            },
            ChapterSpec {
                id: 2,
                slug: "farming_mobs".into(),
                order: 2,
                title: "Farming & Mobs".into(),
                short_tab: "Farm".into(),
                accent_argb: 0xFFF5_9E0B,
                icon_item: "minecraft:wheat".into(),
            },
            ChapterSpec {
                id: 3,
                slug: "end_game".into(),
                order: 3,
                title: "End Game & Prestige".into(),
                short_tab: "End Game".into(),
                accent_argb: 0xFFC0_84FC,
                icon_item: "minecraft:nether_star".into(),
            },
        ];

        let mk_r = |id: &str, count: u32| ItemAmount {
            item_id: id.into(),
            count,
        };
        let mk_any = |items: &[&str], count: u32| QuestGoal::AnyItem {
            items: items.iter().map(|s| (*s).to_owned()).collect(),
            count,
        };

        let quests = vec![
            QuestSpec {
                id: 0,
                chapter: 0,
                order: 0,
                x: 16.0,
                y: 72.0,
                deps: vec![],
                shape: NodeShape::Square,
                icon_item: "minecraft:oak_log".into(),
                title: "Gather Wood".into(),
                description: "Punch your first tree and collect timber to start Skyblock.".into(),
                task_label: "Hold 4 logs (any type)".into(),
                goal: mk_any(
                    &[
                        "minecraft:oak_log",
                        "minecraft:spruce_log",
                        "minecraft:birch_log",
                        "minecraft:jungle_log",
                        "minecraft:acacia_log",
                        "minecraft:dark_oak_log",
                        "minecraft:mangrove_log",
                        "minecraft:cherry_log",
                    ],
                    4,
                ),
                rewards: vec![mk_r("minecraft:oak_sapling", 4), mk_r("minecraft:apple", 2)],
                prestige_points: 1,
                reward_hint: "4x Sapling, 2x Apple".into(),
            },
            QuestSpec {
                id: 1,
                chapter: 0,
                order: 1,
                x: 74.0,
                y: 34.0,
                deps: vec![0],
                shape: NodeShape::Square,
                icon_item: "minecraft:crafting_table".into(),
                title: "Crafting Table".into(),
                description: "Turn planks into a workbench to unlock proper crafting.".into(),
                task_label: "Hold 1 Crafting Table".into(),
                goal: mk_any(&["minecraft:crafting_table"], 1),
                rewards: vec![mk_r("minecraft:oak_planks", 16), mk_r("minecraft:stick", 8)],
                prestige_points: 1,
                reward_hint: "16x Planks, 8x Stick".into(),
            },
            QuestSpec {
                id: 2,
                chapter: 0,
                order: 3,
                x: 132.0,
                y: 72.0,
                deps: vec![1, 3],
                shape: NodeShape::Square,
                icon_item: "minecraft:cobblestone".into(),
                title: "First Cobblestone".into(),
                description: "Mine your first batch of stone to leave the wooden age.".into(),
                task_label: "Gather 8 Cobblestone".into(),
                goal: mk_any(&["minecraft:cobblestone"], 8),
                rewards: vec![
                    mk_r("minecraft:stone_pickaxe", 1),
                    mk_r("minecraft:torch", 16),
                ],
                prestige_points: 1,
                reward_hint: "1x Stone Pick, 16x Torch".into(),
            },
            QuestSpec {
                id: 3,
                chapter: 0,
                order: 2,
                x: 74.0,
                y: 110.0,
                deps: vec![0],
                shape: NodeShape::Circle,
                icon_item: "minecraft:oak_sapling".into(),
                title: "Sapling & Dirt".into(),
                description: "Secure saplings and dirt to keep your island sustainable.".into(),
                task_label: "Hold 1 Sapling or Dirt".into(),
                goal: mk_any(
                    &[
                        "minecraft:oak_sapling",
                        "minecraft:spruce_sapling",
                        "minecraft:birch_sapling",
                        "minecraft:dirt",
                    ],
                    1,
                ),
                rewards: vec![mk_r("minecraft:bone_meal", 8), mk_r("minecraft:dirt", 4)],
                prestige_points: 1,
                reward_hint: "8x Bone Meal, 4x Dirt".into(),
            },
            QuestSpec {
                id: 4,
                chapter: 1,
                order: 0,
                x: 16.0,
                y: 72.0,
                deps: vec![],
                shape: NodeShape::Square,
                icon_item: "minecraft:furnace".into(),
                title: "Cobble Gen".into(),
                description: "Set up passive stone generation or a trusty furnace.".into(),
                task_label: "Cobble Gen or 1 Furnace".into(),
                goal: mk_any(
                    &[
                        "cobblegen:tier_1",
                        "cobblegen:tier_2",
                        "cobblegen:tier_3",
                        "cobblegen:tier_4",
                        "cobblegen:tier_5",
                        "minecraft:furnace",
                    ],
                    1,
                ),
                rewards: vec![mk_r("minecraft:coal", 8), mk_r("minecraft:iron_pickaxe", 1)],
                prestige_points: 2,
                reward_hint: "8x Coal, 1x Iron Pick".into(),
            },
            QuestSpec {
                id: 5,
                chapter: 1,
                order: 1,
                x: 74.0,
                y: 34.0,
                deps: vec![4],
                shape: NodeShape::Square,
                icon_item: "minecraft:raw_iron".into(),
                title: "Sieve or Furnace".into(),
                description: "Process gravel or smelt raw ores for metals.".into(),
                task_label: "1 Furnace or Oak Sieve".into(),
                goal: mk_any(&["minecraft:furnace", "exdeorum:oak_sieve"], 1),
                rewards: vec![mk_r("minecraft:coal", 16), mk_r("minecraft:raw_iron", 4)],
                prestige_points: 2,
                reward_hint: "16x Coal, 4x Raw Iron".into(),
            },
            QuestSpec {
                id: 6,
                chapter: 1,
                order: 2,
                x: 74.0,
                y: 110.0,
                deps: vec![4],
                shape: NodeShape::Circle,
                icon_item: "minecraft:chest".into(),
                title: "Storage Chest".into(),
                description: "Organize your growing Skyblock resource stash.".into(),
                task_label: "Craft or hold 1 Chest".into(),
                goal: mk_any(&["minecraft:chest"], 1),
                rewards: vec![mk_r("minecraft:chest", 2), mk_r("minecraft:oak_planks", 8)],
                prestige_points: 1,
                reward_hint: "2x Chest, 8x Planks".into(),
            },
            QuestSpec {
                id: 7,
                chapter: 1,
                order: 3,
                x: 132.0,
                y: 72.0,
                deps: vec![5, 6],
                shape: NodeShape::Square,
                icon_item: "minecraft:hopper".into(),
                title: "Trash Can / Hopper".into(),
                description: "Automate item transfer or void unwanted drops.".into(),
                task_label: "1 Hopper or Trash Can".into(),
                goal: mk_any(
                    &[
                        "minecraft:hopper",
                        "trashcans:item_trash_can",
                        "trashcans:liquid_trash_can",
                        "trashcans:energy_trash_can",
                    ],
                    1,
                ),
                rewards: vec![mk_r("minecraft:hopper", 1), mk_r("minecraft:redstone", 4)],
                prestige_points: 2,
                reward_hint: "1x Hopper, 4x Redstone".into(),
            },
            QuestSpec {
                id: 8,
                chapter: 2,
                order: 0,
                x: 16.0,
                y: 34.0,
                deps: vec![],
                shape: NodeShape::Circle,
                icon_item: "minecraft:wheat".into(),
                title: "Wheat / Sugar Cane".into(),
                description: "Start a reliable crop farm to stay well-fed.".into(),
                task_label: "4 Wheat or Sugar Cane".into(),
                goal: mk_any(&["minecraft:wheat", "minecraft:sugar_cane"], 4),
                rewards: vec![mk_r("minecraft:bread", 8), mk_r("minecraft:wheat_seeds", 8)],
                prestige_points: 2,
                reward_hint: "8x Bread, 8x Seeds".into(),
            },
            QuestSpec {
                id: 9,
                chapter: 2,
                order: 1,
                x: 16.0,
                y: 110.0,
                deps: vec![],
                shape: NodeShape::Circle,
                icon_item: "minecraft:bone_meal".into(),
                title: "Bone Meal".into(),
                description: "Accelerate saplings and crops with bone meal.".into(),
                task_label: "Gather 4 Bone Meal".into(),
                goal: mk_any(&["minecraft:bone_meal"], 4),
                rewards: vec![
                    mk_r("minecraft:bone_meal", 16),
                    mk_r("minecraft:oak_sapling", 4),
                ],
                prestige_points: 1,
                reward_hint: "16x Bone Meal, 4x Sapling".into(),
            },
            QuestSpec {
                id: 10,
                chapter: 2,
                order: 2,
                x: 74.0,
                y: 72.0,
                deps: vec![8, 9],
                shape: NodeShape::Square,
                icon_item: "minecraft:bone".into(),
                title: "Mob Drops / Bag".into(),
                description: "Slay hostile mobs or open a Skyblock loot bag.".into(),
                task_label: "Mob drop or Loot Bag".into(),
                goal: mk_any(
                    &[
                        "minecraft:rotten_flesh",
                        "minecraft:bone",
                        "minecraft:string",
                        "minecraft:gunpowder",
                        "minecraft:ender_pearl",
                        "lootbags:common_bag",
                        "lootbags:uncommon_bag",
                        "lootbags:rare_bag",
                    ],
                    1,
                ),
                rewards: vec![
                    mk_r("minecraft:golden_carrot", 4),
                    mk_r("minecraft:emerald", 1),
                ],
                prestige_points: 2,
                reward_hint: "4x Gold Carrot, 1x Emerald".into(),
            },
            QuestSpec {
                id: 11,
                chapter: 2,
                order: 3,
                x: 132.0,
                y: 72.0,
                deps: vec![10],
                shape: NodeShape::Square,
                icon_item: "minecraft:iron_ingot".into(),
                title: "Iron Ingot".into(),
                description: "Smelt enough iron for buckets, tools, and automation.".into(),
                task_label: "Gather 4 Iron Ingots".into(),
                goal: mk_any(&["minecraft:iron_ingot"], 4),
                rewards: vec![mk_r("minecraft:iron_ingot", 4), mk_r("minecraft:bucket", 1)],
                prestige_points: 3,
                reward_hint: "4x Iron, 1x Bucket".into(),
            },
            QuestSpec {
                id: 12,
                chapter: 3,
                order: 0,
                x: 16.0,
                y: 34.0,
                deps: vec![],
                shape: NodeShape::Diamond,
                icon_item: "minecraft:diamond".into(),
                title: "Diamond".into(),
                description: "Acquire a gleaming diamond to enter the late game.".into(),
                task_label: "Obtain 1 Diamond".into(),
                goal: mk_any(&["minecraft:diamond"], 1),
                rewards: vec![
                    mk_r("minecraft:diamond", 2),
                    mk_r("minecraft:experience_bottle", 16),
                ],
                prestige_points: 4,
                reward_hint: "2x Diamond, 16x XP Bottle".into(),
            },
            QuestSpec {
                id: 13,
                chapter: 3,
                order: 1,
                x: 16.0,
                y: 110.0,
                deps: vec![],
                shape: NodeShape::Square,
                icon_item: "minecraft:obsidian".into(),
                title: "Nether Portal".into(),
                description: "Cast or mine obsidian to reach the Nether.".into(),
                task_label: "Gather 4 Obsidian".into(),
                goal: mk_any(&["minecraft:obsidian"], 4),
                rewards: vec![
                    mk_r("minecraft:flint_and_steel", 1),
                    mk_r("minecraft:obsidian", 4),
                ],
                prestige_points: 4,
                reward_hint: "1x Flint&Steel, 4x Obs.".into(),
            },
            QuestSpec {
                id: 14,
                chapter: 3,
                order: 2,
                x: 74.0,
                y: 72.0,
                deps: vec![12, 13],
                shape: NodeShape::Square,
                icon_item: "minecraft:gold_block".into(),
                title: "Gold Block".into(),
                description: "Compact nine gold ingots into a solid block of wealth.".into(),
                task_label: "Hold 1 Gold Block".into(),
                goal: mk_any(&["minecraft:gold_block"], 1),
                rewards: vec![
                    mk_r("minecraft:golden_apple", 4),
                    mk_r("minecraft:emerald", 2),
                ],
                prestige_points: 5,
                reward_hint: "4x Gold Apple, 2x Emerald".into(),
            },
            QuestSpec {
                id: 15,
                chapter: 3,
                order: 3,
                x: 132.0,
                y: 72.0,
                deps: vec![14],
                shape: NodeShape::Diamond,
                icon_item: "minecraft:nether_star".into(),
                title: "Unlock Prestige".into(),
                description: "Master Skyblock by completing 8 other quests.".into(),
                task_label: "Complete 8 other quests".into(),
                goal: QuestGoal::CompletedQuests { required: 8 },
                rewards: vec![
                    mk_r("minecraft:nether_star", 1),
                    mk_r("minecraft:diamond", 4),
                ],
                prestige_points: 10,
                reward_hint: "1x Nether Star, 4x Diamond".into(),
            },
        ];

        Self {
            title: "Progression Quests".to_owned(),
            chapters,
            quests,
            load_error: None,
        }
    }
}

/// Kind of perk offered in the Prestige Shop view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerkKind {
    ToggleEffect {
        bit: u8,
        effect_id: &'static str,
        amplifier: i32,
    },
    Bundle {
        items: &'static [(&'static str, u32)],
    },
}

/// Static definition of a Prestige Shop entry.
#[derive(Clone, Copy, Debug)]
pub struct PerkSpec {
    pub index: u8,
    pub name: &'static str,
    pub summary: &'static str,
    pub icon_item: &'static str,
    pub cost: u32,
    pub kind: PerkKind,
}

/// Expanded 12-perk Prestige Shop (7 permanent endgame toggles + 5 repeatable bundles).
pub const PERKS: [PerkSpec; 12] = [
    PerkSpec {
        index: 0,
        name: "Night Vision",
        summary: "Permanent dark sight",
        icon_item: "minecraft:golden_carrot",
        cost: 15,
        kind: PerkKind::ToggleEffect {
            bit: 2,
            effect_id: "minecraft:night_vision",
            amplifier: 0,
        },
    },
    PerkSpec {
        index: 1,
        name: "Swiftness II",
        summary: "Permanent fast movement",
        icon_item: "minecraft:sugar",
        cost: 30,
        kind: PerkKind::ToggleEffect {
            bit: 1,
            effect_id: "minecraft:speed",
            amplifier: 1,
        },
    },
    PerkSpec {
        index: 2,
        name: "Haste II",
        summary: "Massive mining speed",
        icon_item: "minecraft:golden_pickaxe",
        cost: 35,
        kind: PerkKind::ToggleEffect {
            bit: 0,
            effect_id: "minecraft:haste",
            amplifier: 1,
        },
    },
    PerkSpec {
        index: 3,
        name: "Fire Immunity",
        summary: "Immune to lava & fire",
        icon_item: "minecraft:magma_cream",
        cost: 40,
        kind: PerkKind::ToggleEffect {
            bit: 3,
            effect_id: "minecraft:fire_resistance",
            amplifier: 0,
        },
    },
    PerkSpec {
        index: 4,
        name: "Resistance I",
        summary: "Permanent -20% damage",
        icon_item: "minecraft:shield",
        cost: 50,
        kind: PerkKind::ToggleEffect {
            bit: 4,
            effect_id: "minecraft:resistance",
            amplifier: 0,
        },
    },
    PerkSpec {
        index: 5,
        name: "Strength II",
        summary: "Massive melee power",
        icon_item: "minecraft:blaze_powder",
        cost: 60,
        kind: PerkKind::ToggleEffect {
            bit: 5,
            effect_id: "minecraft:strength",
            amplifier: 1,
        },
    },
    PerkSpec {
        index: 6,
        name: "Creative Flight",
        summary: "Fly freely in Survival",
        icon_item: "minecraft:elytra",
        cost: 150,
        kind: PerkKind::ToggleEffect {
            bit: 6,
            effect_id: "horizon:flight",
            amplifier: 0,
        },
    },
    PerkSpec {
        index: 7,
        name: "Starter Bundle",
        summary: "Planks, Cobble, Coal, Steak",
        icon_item: "minecraft:chest",
        cost: 15,
        kind: PerkKind::Bundle {
            items: &[
                ("minecraft:oak_planks", 32),
                ("minecraft:cobblestone", 32),
                ("minecraft:coal", 16),
                ("minecraft:cooked_beef", 8),
            ],
        },
    },
    PerkSpec {
        index: 8,
        name: "Skyblock Boost",
        summary: "Bone Meal, Torch, Obsidian",
        icon_item: "minecraft:bone_meal",
        cost: 25,
        kind: PerkKind::Bundle {
            items: &[
                ("minecraft:bone_meal", 64),
                ("minecraft:torch", 32),
                ("minecraft:bucket", 2),
                ("minecraft:obsidian", 8),
            ],
        },
    },
    PerkSpec {
        index: 9,
        name: "Loot Bag Crate",
        summary: "2 Rare + 1 Epic Bag",
        icon_item: "minecraft:emerald",
        cost: 35,
        kind: PerkKind::Bundle {
            items: &[
                ("lootbags:rare_bag", 2),
                ("lootbags:epic_bag", 1),
            ],
        },
    },
    PerkSpec {
        index: 10,
        name: "Ore Cache",
        summary: "Iron, Gold, Diamond, Redstone",
        icon_item: "minecraft:diamond",
        cost: 45,
        kind: PerkKind::Bundle {
            items: &[
                ("minecraft:iron_ingot", 16),
                ("minecraft:gold_ingot", 8),
                ("minecraft:diamond", 4),
                ("minecraft:redstone", 32),
            ],
        },
    },
    PerkSpec {
        index: 11,
        name: "Netherite Stash",
        summary: "2x Netherite + 1x Beacon",
        icon_item: "minecraft:netherite_ingot",
        cost: 120,
        kind: PerkKind::Bundle {
            items: &[
                ("minecraft:netherite_ingot", 2),
                ("minecraft:beacon", 1),
            ],
        },
    },
];

// --- Minimal Zero-Dependency TOML Parsing Helpers ---

#[derive(Default)]
struct RawChapter {
    id: Option<u16>,
    slug: Option<String>,
    order: Option<i32>,
    title: Option<String>,
    short_tab: Option<String>,
    accent_argb: Option<u32>,
    icon_item: Option<String>,
}

#[derive(Default)]
struct RawQuest {
    id: Option<u16>,
    chapter: Option<u16>,
    order: Option<i32>,
    x: Option<f32>,
    y: Option<f32>,
    deps: Option<Vec<u16>>,
    shape: Option<NodeShape>,
    icon_item: Option<String>,
    title: Option<String>,
    description: Option<String>,
    task_label: Option<String>,
    goal_type: Option<String>,
    goal_items: Option<Vec<String>>,
    goal_count: Option<u32>,
    goal_required: Option<u32>,
    rewards: Option<Vec<ItemAmount>>,
    reward_hint: Option<String>,
    prestige_points: Option<u32>,
}

fn strip_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn unquote(val: &str) -> String {
    let t = val.trim();
    if let Some(inner) = t.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push(' '),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => out.push(other),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        t.to_owned()
    }
}

fn parse_color(val: &str) -> Option<u32> {
    let raw = unquote(val);
    let clean = raw
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X")
        .trim_start_matches('#')
        .replace('_', "");
    let v = u32::from_str_radix(&clean, 16).ok()?;
    Some(if clean.len() == 6 { 0xFF00_0000 | v } else { v })
}

fn parse_u16_array(val: &str) -> Vec<u16> {
    let Some(inner) = val.trim().strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    inner
        .split(',')
        .filter_map(|p| p.trim().parse::<u16>().ok())
        .collect()
}

fn parse_string_array(val: &str) -> Vec<String> {
    let Some(inner) = val.trim().strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    if inner.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => {
                cur.push(ch);
                escaped = true;
            }
            '"' => {
                cur.push(ch);
                in_quotes = !in_quotes;
            }
            ',' if !in_quotes => {
                let s = unquote(&cur);
                if !s.is_empty() {
                    out.push(s);
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let s = unquote(&cur);
    if !s.is_empty() {
        out.push(s);
    }
    out
}

/// Parses `"namespace:item*count"` (or `"namespace:item"` defaulting to count `1`).
fn parse_single_item_amount(raw: &str) -> ItemAmount {
    if let Some((id, cnt)) = raw.rsplit_once('*') {
        ItemAmount {
            item_id: id.trim().to_owned(),
            count: cnt.trim().parse::<u32>().unwrap_or(1).max(1),
        }
    } else {
        ItemAmount {
            item_id: raw.trim().to_owned(),
            count: 1,
        }
    }
}

fn parse_item_amount_array(val: &str) -> Vec<ItemAmount> {
    parse_string_array(val)
        .into_iter()
        .map(|s| parse_single_item_amount(&s))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_custom_book_and_overrides() {
        let custom = r#"
title = "SkyForge: Horizon"

[[chapter]]
id = 0
slug = "age1"
order = 0
title = "Age 1: Start"
short_tab = "Age 1"
accent = "0xFF4ADE80"
icon = "minecraft:oak_sapling"

[[quest]]
id = 0
chapter = 0
order = 0
x = 16.0
y = 40.0
deps = []
shape = "square"
icon = "minecraft:oak_log"
title = "First Log"
description = "Break your starter tree."
task_label = "Hold 2 oak logs"
goal_type = "any_item"
goal_items = ["minecraft:oak_log"]
goal_count = 2
rewards = ["minecraft:apple*4", "minecraft:oak_sapling*2"]
prestige_points = 3

[[quest]]
id = 200
chapter = 0
order = 1
x = 64.0
y = 40.0
deps = [0]
shape = "diamond"
icon = "minecraft:nether_star"
title = "Combo Goal"
goal_type = "all_items"
goal_items = ["minecraft:dirt*2", "minecraft:cobblestone*4"]
prestige_points = 10
"#;
        let book = QuestBook::from_toml(custom);
        assert_eq!(book.title, "SkyForge: Horizon");
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.quests.len(), 2);
        assert_eq!(book.quest_by_id(0).unwrap().rewards.len(), 2);
        assert_eq!(book.quest_by_id(200).unwrap().id, 200);
        assert!(matches!(
            book.quest_by_id(200).unwrap().goal,
            QuestGoal::AllItems { ref items } if items.len() == 2 && items[1].count == 4
        ));
    }

    #[test]
    fn parses_legacy_override_toml_on_default_book() {
        let ov = r#"
[[chapter]]
id = 2
order = -1

[[quest]]
id = 0
x = 30.0
y = 80.0
prestige_points = 5
"#;
        let book = QuestBook::from_toml(ov);
        assert!(book.load_error.is_none());
        assert_eq!(book.quests.len(), 16);
        assert_eq!(book.ordered_chapters()[0].id, 2);
        assert_eq!(book.quest_by_id(0).unwrap().prestige_points, 5);
        assert_eq!(book.quest_by_id(0).unwrap().x, 30.0);
    }

    #[test]
    fn empty_or_incomplete_toml_returns_error_book() {
        let empty = QuestBook::from_toml("# nothing here\n");
        assert!(empty.load_error.is_some());
        assert!(empty.quests.is_empty());

        let no_quests = QuestBook::from_toml(
            r#"
[[chapter]]
id = 0
title = "Only Chapter"
"#,
        );
        assert!(no_quests.load_error.is_some());
        assert!(no_quests.quests.is_empty());
    }
}
