//! 奖品预设库：按「学习特权 / 荣誉展示 / 趣味体验 / 小惊喜」四类提供带图标与说明的奖品，
//! 管理后台可一键按分类导入（同名奖品自动跳过），也可继续添加自定义奖品。

use rusqlite::{params, Connection};
use std::collections::HashSet;

pub struct RewardPreset {
    pub key: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub category: &'static str,
    pub cost: i32,
    pub stock: i32,
    pub valid_days: i32,
    pub desc: &'static str,
}

pub const PRESETS: &[RewardPreset] = &[
    // ---------- 学习特权 ----------
    RewardPreset { key: "free_homework", name: "免作业卡", icon: "📝", category: "学习特权", cost: 20, stock: 5, valid_days: 7, desc: "凭券可免写一次指定作业（需老师签字确认）" },
    RewardPreset { key: "homework_delay", name: "作业延期卡", icon: "⏰", category: "学习特权", cost: 12, stock: -1, valid_days: 7, desc: "可申请延期一天提交作业" },
    RewardPreset { key: "seat_priority", name: "优先选座卡", icon: "🪑", category: "学习特权", cost: 10, stock: -1, valid_days: 7, desc: "下次调整座位时优先选择座位" },
    RewardPreset { key: "desk_mate", name: "自选同桌一周", icon: "👯", category: "学习特权", cost: 30, stock: 3, valid_days: 14, desc: "可自选同桌一周（需老师同意）" },
    RewardPreset { key: "little_teacher", name: "当一天小老师", icon: "🧑‍🏫", category: "学习特权", cost: 25, stock: 2, valid_days: 14, desc: "协助老师领读或上一节复习课" },
    RewardPreset { key: "book_priority", name: "图书优先借阅", icon: "📚", category: "学习特权", cost: 8, stock: -1, valid_days: 14, desc: "班级图书角新书优先借阅" },
    RewardPreset { key: "no_correction", name: "错题免订正卡", icon: "✏️", category: "学习特权", cost: 15, stock: 3, valid_days: 7, desc: "可免订正一次课堂错题" },
    RewardPreset { key: "music_request", name: "课堂点歌权", icon: "🎵", category: "学习特权", cost: 12, stock: -1, valid_days: 7, desc: "课间或活动课点一首喜欢的歌" },
    // ---------- 荣誉展示 ----------
    RewardPreset { key: "star_cert", name: "班级小明星奖状", icon: "🏅", category: "荣誉展示", cost: 15, stock: -1, valid_days: 30, desc: "颁发班级小明星奖状并在荣誉墙展示" },
    RewardPreset { key: "progress_cert", name: "进步之星奖状", icon: "🌟", category: "荣誉展示", cost: 15, stock: -1, valid_days: 30, desc: "颁发进步之星奖状并在荣誉墙展示" },
    RewardPreset { key: "photo_teacher", name: "与老师合影", icon: "📷", category: "荣誉展示", cost: 10, stock: -1, valid_days: 30, desc: "和喜欢的老师拍一张合影" },
    RewardPreset { key: "honor_wall", name: "荣誉墙展示位", icon: "🖼️", category: "荣誉展示", cost: 20, stock: -1, valid_days: 30, desc: "个人作品或照片在班级荣誉墙展示一周" },
    // ---------- 趣味体验 ----------
    RewardPreset { key: "movie_ticket", name: "班级电影票", icon: "🎬", category: "趣味体验", cost: 15, stock: 10, valid_days: 7, desc: "兑换班级观影活动座位" },
    RewardPreset { key: "game_leader", name: "课间游戏主导权", icon: "🎮", category: "趣味体验", cost: 12, stock: 5, valid_days: 7, desc: "决定下一个小游戏玩什么" },
    RewardPreset { key: "story_time", name: "午间故事分享", icon: "🎤", category: "趣味体验", cost: 8, stock: -1, valid_days: 7, desc: "午读时间给大家分享一个故事" },
    RewardPreset { key: "lunch_skip", name: "午餐免排队", icon: "🍱", category: "趣味体验", cost: 5, stock: -1, valid_days: 7, desc: "午餐时优先打饭" },
    RewardPreset { key: "free_activity", name: "课间自由活动卡", icon: "🏃", category: "趣味体验", cost: 10, stock: 5, valid_days: 7, desc: "课间可在指定区域自由活动一次" },
    RewardPreset { key: "class_helper", name: "班级小助手", icon: "⭐", category: "趣味体验", cost: 10, stock: 3, valid_days: 7, desc: "担任一天班级小助手，协助管理纪律" },
    // ---------- 小惊喜 ----------
    RewardPreset { key: "bookmark", name: "精美书签", icon: "🔖", category: "小惊喜", cost: 10, stock: -1, valid_days: 14, desc: "兑换一枚精美书签" },
    RewardPreset { key: "stationery", name: "文具小礼包", icon: "🎒", category: "小惊喜", cost: 25, stock: 5, valid_days: 14, desc: "铅笔、橡皮、便签等小文具一份" },
    RewardPreset { key: "lollipop", name: "棒棒糖一根", icon: "🍭", category: "小惊喜", cost: 3, stock: -1, valid_days: 14, desc: "兑换一根棒棒糖" },
    RewardPreset { key: "snack", name: "小零食一份", icon: "🍪", category: "小惊喜", cost: 8, stock: 10, valid_days: 14, desc: "兑换一份小零食" },
    RewardPreset { key: "sticker", name: "贴纸一张", icon: "🌈", category: "小惊喜", cost: 5, stock: -1, valid_days: 14, desc: "兑换一张可爱贴纸" },
    RewardPreset { key: "lunch_friend", name: "与好友共进午餐", icon: "🍽️", category: "小惊喜", cost: 18, stock: 3, valid_days: 14, desc: "邀请一位好友一起共进午餐" },
];

/// 新安装时自动写入的起始奖品（其余可在「奖品预设库」按需导入）
pub const STARTER_KEYS: &[&str] = &[
    "free_homework", "seat_priority", "desk_mate", "movie_ticket", "lunch_skip",
    "little_teacher", "star_cert", "bookmark", "lollipop", "sticker",
];

pub fn by_key(key: &str) -> Option<&'static RewardPreset> {
    PRESETS.iter().find(|p| p.key == key)
}

/// 按名称匹配预设（升级时为旧奖品补全图标与说明）
pub fn by_name(name: &str) -> Option<&'static RewardPreset> {
    PRESETS.iter().find(|p| p.name == name)
}

/// 返回给管理后台弹窗的目录：分类 + 每条奖品 + 是否已存在
pub fn catalog_json(conn: &Connection) -> serde_json::Value {
    let existing = existing_names(conn);
    let mut cats: Vec<&'static str> = Vec::new();
    let mut items: Vec<serde_json::Value> = Vec::new();
    for p in PRESETS {
        if !cats.contains(&p.category) {
            cats.push(p.category);
        }
        items.push(serde_json::json!({
            "key": p.key,
            "name": p.name,
            "icon": p.icon,
            "category": p.category,
            "cost": p.cost,
            "stock": p.stock,
            "valid_days": p.valid_days,
            "desc": p.desc,
            "exists": existing.contains(p.name),
        }));
    }
    let categories: Vec<serde_json::Value> = cats
        .iter()
        .map(|c| {
            let list: Vec<&RewardPreset> = PRESETS.iter().filter(|p| p.category == *c).collect();
            serde_json::json!({
                "name": c,
                "count": list.len(),
                "rewards": list.iter().map(|p| serde_json::json!({
                    "key": p.key,
                    "name": p.name,
                    "icon": p.icon,
                    "category": p.category,
                    "cost": p.cost,
                    "stock": p.stock,
                    "valid_days": p.valid_days,
                    "desc": p.desc,
                    "exists": existing.contains(p.name),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({
        "categories": categories,
        "items": items,
        "total": PRESETS.len(),
    })
}

fn existing_names(conn: &Connection) -> HashSet<String> {
    let mut set = HashSet::new();
    if let Ok(mut stmt) = conn.prepare("SELECT name FROM rewards") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            for n in rows.flatten() {
                set.insert(n);
            }
        }
    }
    set
}

/// 按分类导入预设奖品：同名自动跳过，可重复调用。返回 (新增, 跳过, 未知分类)
pub fn import_missing(conn: &Connection, filter: Option<&[String]>) -> (usize, usize, Vec<String>) {
    let existing = existing_names(conn);
    let mut unknown: Vec<String> = Vec::new();
    if let Some(cats) = filter {
        for c in cats {
            if !PRESETS.iter().any(|p| p.category == c) {
                unknown.push(c.clone());
            }
        }
    }
    let mut added = 0usize;
    let mut skipped = 0usize;
    for p in PRESETS {
        if let Some(cats) = filter {
            if !cats.iter().any(|c| c == p.category) {
                continue;
            }
        }
        if existing.contains(p.name) {
            skipped += 1;
            continue;
        }
        let ok = conn.execute(
            "INSERT INTO rewards (name, cost, stock, valid_days, icon, description) VALUES (?1,?2,?3,?4,?5,?6)",
            params![p.name, p.cost, p.stock, p.valid_days, p.icon, p.desc],
        );
        if ok.is_ok() {
            added += 1;
        }
    }
    (added, skipped, unknown)
}
