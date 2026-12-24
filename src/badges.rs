//! 荣誉徽章：按积分里程碑、兑换与宠物满级自动颁发，徽章一旦获得永久保留。
//! 宠物满级（毕业）按「当前宠物周期」计算：毕业后可重新领养新宠物开启新一轮成长，
//! 每完成一轮都会在 graduations 表记录一次毕业（可累计多次），并保留首枚毕业徽章。

use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};

pub struct BadgeDef {
    pub key: &'static str,
    pub name: &'static str,
    pub emoji: &'static str,
    pub desc: &'static str,
}

pub const BADGES: &[BadgeDef] = &[
    BadgeDef { key: "first_star", name: "初露锋芒", emoji: "🌟", desc: "积分达到 1 分" },
    BadgeDef { key: "rising", name: "小有成就", emoji: "✨", desc: "积分达到 50 分" },
    BadgeDef { key: "star100", name: "百星少年", emoji: "💯", desc: "积分达到 100 分" },
    BadgeDef { key: "star300", name: "闪耀之星", emoji: "⭐", desc: "积分达到 300 分" },
    BadgeDef { key: "star500", name: "超级明星", emoji: "🌠", desc: "积分达到 500 分" },
    BadgeDef { key: "star1000", name: "传奇之星", emoji: "👑", desc: "积分达到 1000 分" },
    BadgeDef { key: "redeemer", name: "心愿达成", emoji: "🎁", desc: "成功兑换过奖品" },
    BadgeDef { key: "graduate", name: "毕业徽章", emoji: "🎓", desc: "宠物成长到满级 Lv.8（可多次毕业）" },
];

pub fn def(key: &str) -> Option<&'static BadgeDef> {
    BADGES.iter().find(|b| b.key == key)
}

/// 某位学生的毕业统计
#[derive(Clone, Default)]
pub struct GradStat {
    pub count: i32,
    pub cycles: HashSet<i64>,
    pub last_at: String,
}

fn earned_keys(points: i32, cycle_graduated: bool, redeemed: i64) -> Vec<&'static str> {
    let mut keys = Vec::new();
    if points >= 1 { keys.push("first_star"); }
    if points >= 50 { keys.push("rising"); }
    if points >= 100 { keys.push("star100"); }
    if points >= 300 { keys.push("star300"); }
    if points >= 500 { keys.push("star500"); }
    if points >= 1000 { keys.push("star1000"); }
    if redeemed > 0 { keys.push("redeemer"); }
    if cycle_graduated { keys.push("graduate"); }
    keys
}

/// 为单个学生补发已达成但尚未记录的徽章，并在本条宠物首次满级时记录一次毕业
pub fn sync_student(conn: &Connection, student_id: i64) {
    let th = crate::level_thresholds(conn);
    let Ok((points, start_points, pet_cycle, pet_type, pet_name)) = conn.query_row(
        "SELECT points, pet_start_points, pet_cycle, pet_type, pet_name FROM students WHERE id=?1",
        params![student_id],
        |r| Ok((
            r.get::<_, i32>(0)?,
            r.get::<_, i32>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        )),
    ) else {
        return;
    };
    let redeemed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM redemptions WHERE student_id=?1 AND undone=0",
            params![student_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let cycle_points = points - start_points;
    if cycle_points >= th[7] {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO graduations (student_id, cycle, pet_type, pet_name) VALUES (?1,?2,?3,?4)",
            params![student_id, pet_cycle, pet_type, pet_name],
        );
    }
    let already: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM graduations WHERE student_id=?1 AND cycle=?2",
            params![student_id, pet_cycle],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let cycle_graduated = cycle_points >= th[7] || already > 0;
    for key in earned_keys(points, cycle_graduated, redeemed) {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO student_badges (student_id, badge_key) VALUES (?1,?2)",
            params![student_id, key],
        );
    }
}

/// 为旧版本（仅有毕业徽章、没有毕业记录）的学生补一条毕业记录
pub fn legacy_graduations(conn: &Connection) {
    let _ = conn.execute(
        "INSERT OR IGNORE INTO graduations (student_id, cycle, pet_type, pet_name, graduated_at)
         SELECT s.id, s.pet_cycle, s.pet_type, s.pet_name, COALESCE(b.awarded_at, datetime('now','localtime'))
         FROM students s
         JOIN student_badges b ON b.student_id = s.id AND b.badge_key = 'graduate'
         WHERE NOT EXISTS (SELECT 1 FROM graduations g WHERE g.student_id = s.id)",
        [],
    );
}

/// 全员补发（启动、批量加分、恢复备份、修改成长阈值后调用）
pub fn sync_all(conn: &Connection) {
    legacy_graduations(conn);
    let mut ids: Vec<i64> = Vec::new();
    if let Ok(mut stmt) = conn.prepare("SELECT id FROM students") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, i64>(0)) {
            ids.extend(rows.filter_map(|r| r.ok()));
        }
    }
    for id in ids {
        sync_student(conn, id);
    }
}

/// 每位学生的毕业统计（次数、已毕业的宠物周期集合、最近一次毕业时间）
pub fn graduation_stats(conn: &Connection) -> HashMap<i64, GradStat> {
    let mut map: HashMap<i64, GradStat> = HashMap::new();
    let Ok(mut stmt) = conn.prepare("SELECT student_id, cycle, graduated_at FROM graduations ORDER BY id") else {
        return map;
    };
    if let Ok(rows) = stmt.query_map([], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
    }) {
        for (sid, cycle, at) in rows.flatten() {
            let e = map.entry(sid).or_default();
            e.count += 1;
            e.cycles.insert(cycle);
            if at > e.last_at {
                e.last_at = at;
            }
        }
    }
    map
}

/// 每位学生已获得的徽章列表
pub fn for_students(conn: &Connection) -> HashMap<i64, Vec<serde_json::Value>> {
    let mut map: HashMap<i64, Vec<serde_json::Value>> = HashMap::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT student_id, badge_key, awarded_at FROM student_badges ORDER BY id",
    ) else {
        return map;
    };
    if let Ok(rows) = stmt.query_map([], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    }) {
        for (sid, key, at) in rows.filter_map(|r| r.ok()) {
            if let Some(d) = def(&key) {
                map.entry(sid).or_default().push(serde_json::json!({
                    "key": d.key,
                    "name": d.name,
                    "emoji": d.emoji,
                    "desc": d.desc,
                    "awarded_at": at
                }));
            }
        }
    }
    map
}
