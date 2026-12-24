//! 荣誉徽章：按积分里程碑、兑换与宠物满级自动颁发，毕业徽章一旦获得永久保留

use rusqlite::{params, Connection};
use std::collections::HashMap;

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
    BadgeDef { key: "graduate", name: "毕业徽章", emoji: "🎓", desc: "宠物成长到满级 Lv.8" },
];

pub fn def(key: &str) -> Option<&'static BadgeDef> {
    BADGES.iter().find(|b| b.key == key)
}

fn earned_keys(points: i32, graduate_points: i32, redeemed: i64) -> Vec<&'static str> {
    let mut keys = Vec::new();
    if points >= 1 { keys.push("first_star"); }
    if points >= 50 { keys.push("rising"); }
    if points >= 100 { keys.push("star100"); }
    if points >= 300 { keys.push("star300"); }
    if points >= 500 { keys.push("star500"); }
    if points >= 1000 { keys.push("star1000"); }
    if redeemed > 0 { keys.push("redeemer"); }
    if points >= graduate_points { keys.push("graduate"); }
    keys
}

/// 为单个学生补发已达成但尚未记录的徽章
pub fn sync_student(conn: &Connection, student_id: i64) {
    let th = crate::level_thresholds(conn);
    let Ok((points, redeemed)) = conn.query_row(
        "SELECT s.points, (SELECT COUNT(*) FROM redemptions r WHERE r.student_id=s.id AND r.undone=0) FROM students s WHERE s.id=?1",
        params![student_id],
        |r| Ok((r.get::<_, i32>(0)?, r.get::<_, i64>(1)?)),
    ) else {
        return;
    };
    for key in earned_keys(points, th[7], redeemed) {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO student_badges (student_id, badge_key) VALUES (?1,?2)",
            params![student_id, key],
        );
    }
}

/// 全员补发（启动、批量加分、恢复备份、修改成长阈值后调用）
pub fn sync_all(conn: &Connection) {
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
