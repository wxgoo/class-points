//! 预设加减分规则库：6 大类、93 条规则，供首次安装直接写入，也供管理后台按分类一键补齐。
//!
//! 设计参考同类班级积分软件的通用做法（按课堂 / 作业 / 纪律 / 品德 / 劳动 / 荣誉分类，
//! 加分与扣分配对），全部条目为原创编写；导入时按「名称」去重，不覆盖用户已修改的同名规则。

use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashSet;

pub struct PresetRule {
    pub name: &'static str,
    pub delta: i32,
    pub category: &'static str,
}

/// 分类顺序即界面展示顺序
pub const CATEGORIES: [&str; 6] = ["课堂", "作业", "纪律", "品德", "劳动", "荣誉"];

pub const PRESET_RULES: &[PresetRule] = &[
    // ---------- 课堂 ----------
    PresetRule { name: "举手发言", delta: 1, category: "课堂" },
    PresetRule { name: "专注听讲", delta: 1, category: "课堂" },
    PresetRule { name: "朗读响亮", delta: 1, category: "课堂" },
    PresetRule { name: "课堂笔记认真", delta: 1, category: "课堂" },
    PresetRule { name: "主动提问", delta: 1, category: "课堂" },
    PresetRule { name: "上台展示大方", delta: 1, category: "课堂" },
    PresetRule { name: "小组合作", delta: 2, category: "课堂" },
    PresetRule { name: "课堂练习全对", delta: 1, category: "课堂" },
    PresetRule { name: "进步明显获表扬", delta: 2, category: "课堂" },
    PresetRule { name: "上课走神", delta: -1, category: "课堂" },
    PresetRule { name: "上课讲话", delta: -1, category: "课堂" },
    PresetRule { name: "课堂上做小动作", delta: -1, category: "课堂" },
    PresetRule { name: "未带课本或学具", delta: -1, category: "课堂" },
    PresetRule { name: "课堂练习未完成", delta: -1, category: "课堂" },
    PresetRule { name: "扰乱课堂秩序", delta: -2, category: "课堂" },
    // ---------- 作业 ----------
    PresetRule { name: "作业优秀", delta: 2, category: "作业" },
    PresetRule { name: "作业按时完成", delta: 1, category: "作业" },
    PresetRule { name: "作业书写工整", delta: 1, category: "作业" },
    PresetRule { name: "作业全对", delta: 1, category: "作业" },
    PresetRule { name: "订正及时认真", delta: 1, category: "作业" },
    PresetRule { name: "背诵过关", delta: 1, category: "作业" },
    PresetRule { name: "默写全对", delta: 1, category: "作业" },
    PresetRule { name: "课外阅读打卡", delta: 1, category: "作业" },
    PresetRule { name: "单元测验优秀", delta: 2, category: "作业" },
    PresetRule { name: "测验进步明显", delta: 2, category: "作业" },
    PresetRule { name: "作业迟交", delta: -1, category: "作业" },
    PresetRule { name: "作业潦草", delta: -1, category: "作业" },
    PresetRule { name: "未交作业", delta: -2, category: "作业" },
    PresetRule { name: "订正不认真", delta: -2, category: "作业" },
    PresetRule { name: "抄袭作业", delta: -3, category: "作业" },
    PresetRule { name: "考试作弊", delta: -5, category: "作业" },
    // ---------- 纪律 ----------
    PresetRule { name: "早读到校即读", delta: 1, category: "纪律" },
    PresetRule { name: "课前准备到位", delta: 1, category: "纪律" },
    PresetRule { name: "两操认真规范", delta: 1, category: "纪律" },
    PresetRule { name: "排队安静有序", delta: 1, category: "纪律" },
    PresetRule { name: "课间文明休息", delta: 1, category: "纪律" },
    PresetRule { name: "升旗仪式庄重", delta: 1, category: "纪律" },
    PresetRule { name: "迟到", delta: -1, category: "纪律" },
    PresetRule { name: "校服不整或未戴红领巾", delta: -1, category: "纪律" },
    PresetRule { name: "午间自习讲话走动", delta: -1, category: "纪律" },
    PresetRule { name: "集会时交头接耳", delta: -1, category: "纪律" },
    PresetRule { name: "课间追逐打闹", delta: -2, category: "纪律" },
    PresetRule { name: "携带零食玩具或危险品到校", delta: -2, category: "纪律" },
    PresetRule { name: "不服从老师管理", delta: -3, category: "纪律" },
    PresetRule { name: "私自旷课或逃操", delta: -3, category: "纪律" },
    // ---------- 品德 ----------
    PresetRule { name: "助人为乐", delta: 2, category: "品德" },
    PresetRule { name: "帮助生病同学", delta: 3, category: "品德" },
    PresetRule { name: "拾金不昧", delta: 2, category: "品德" },
    PresetRule { name: "化解同学矛盾", delta: 2, category: "品德" },
    PresetRule { name: "主动承认错误", delta: 1, category: "品德" },
    PresetRule { name: "参与志愿服务", delta: 2, category: "品德" },
    PresetRule { name: "文明有礼", delta: 1, category: "品德" },
    PresetRule { name: "关心照顾同学", delta: 2, category: "品德" },
    PresetRule { name: "说脏话或起绰号", delta: -2, category: "品德" },
    PresetRule { name: "撒谎隐瞒", delta: -2, category: "品德" },
    PresetRule { name: "包庇他人错误", delta: -2, category: "品德" },
    PresetRule { name: "孤立同学", delta: -3, category: "品德" },
    PresetRule { name: "挑拨离间", delta: -3, category: "品德" },
    PresetRule { name: "传播不良信息", delta: -3, category: "品德" },
    PresetRule { name: "欺负推搡同学", delta: -5, category: "品德" },
    // ---------- 劳动 ----------
    PresetRule { name: "值日认真彻底", delta: 1, category: "劳动" },
    PresetRule { name: "主动擦黑板", delta: 1, category: "劳动" },
    PresetRule { name: "整理讲台", delta: 1, category: "劳动" },
    PresetRule { name: "主动倒垃圾并套袋", delta: 1, category: "劳动" },
    PresetRule { name: "个人座位整洁", delta: 1, category: "劳动" },
    PresetRule { name: "光盘行动", delta: 1, category: "劳动" },
    PresetRule { name: "垃圾分类到位", delta: 1, category: "劳动" },
    PresetRule { name: "大扫除积极肯干", delta: 2, category: "劳动" },
    PresetRule { name: "座位周边有垃圾", delta: -1, category: "劳动" },
    PresetRule { name: "桌洞杂乱", delta: -1, category: "劳动" },
    PresetRule { name: "乱扔垃圾", delta: -1, category: "劳动" },
    PresetRule { name: "逃避值日或劳动", delta: -2, category: "劳动" },
    PresetRule { name: "浪费粮食", delta: -2, category: "劳动" },
    PresetRule { name: "乱涂乱画", delta: -2, category: "劳动" },
    PresetRule { name: "破坏班级绿植", delta: -3, category: "劳动" },
    // ---------- 荣誉 ----------
    PresetRule { name: "整理图书角", delta: 1, category: "荣誉" },
    PresetRule { name: "主动承担班级任务", delta: 2, category: "荣誉" },
    PresetRule { name: "参与班级环境布置", delta: 2, category: "荣誉" },
    PresetRule { name: "积极参加学校活动", delta: 1, category: "荣誉" },
    PresetRule { name: "活动表现优秀", delta: 2, category: "荣誉" },
    PresetRule { name: "代表班级参赛", delta: 3, category: "荣誉" },
    PresetRule { name: "校级比赛一等奖", delta: 5, category: "荣誉" },
    PresetRule { name: "校级比赛二等奖", delta: 4, category: "荣誉" },
    PresetRule { name: "校级比赛三等奖", delta: 3, category: "荣誉" },
    PresetRule { name: "区级以上比赛一等奖", delta: 8, category: "荣誉" },
    PresetRule { name: "区级以上比赛二等奖", delta: 6, category: "荣誉" },
    PresetRule { name: "区级以上比赛三等奖", delta: 4, category: "荣誉" },
    PresetRule { name: "为班级争得荣誉", delta: 3, category: "荣誉" },
    PresetRule { name: "小组一周全优", delta: 2, category: "荣誉" },
    PresetRule { name: "损坏公物", delta: -1, category: "荣誉" },
    PresetRule { name: "浪费水电", delta: -2, category: "荣誉" },
    PresetRule { name: "故意损坏公物", delta: -3, category: "荣誉" },
    PresetRule { name: "严重违纪（打架、作弊等）", delta: -8, category: "荣誉" },
];

/// 供管理后台「预设规则库」弹窗使用的目录结构
pub fn catalog_json() -> Value {
    let cats: Vec<Value> = CATEGORIES
        .iter()
        .map(|c| {
            let rules: Vec<Value> = PRESET_RULES
                .iter()
                .filter(|r| r.category == *c)
                .map(|r| json!({ "name": r.name, "delta": r.delta }))
                .collect();
            json!({ "name": c, "count": rules.len(), "rules": rules })
        })
        .collect();
    json!({ "total": PRESET_RULES.len(), "categories": cats })
}

/// 当前库中已有的规则名（含回收站未恢复的规则，避免把用户主动删除的条目又加回来）
fn existing_names(conn: &Connection, respect_deleted: bool) -> HashSet<String> {
    let mut set = HashSet::new();
    if let Ok(mut stmt) = conn.prepare("SELECT name FROM point_rules") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            for n in rows.filter_map(|r| r.ok()) {
                set.insert(n.trim().to_string());
            }
        }
    }
    if respect_deleted {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT name FROM deleted_items WHERE kind='rule' AND restored=0",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for n in rows.filter_map(|r| r.ok()) {
                    set.insert(n.trim().to_string());
                }
            }
        }
    }
    set
}

/// 导入缺失的预设规则。
/// - `cats` 为 `None` 表示全部分类；未知分类名会原样返回在第三个返回值中。
/// - `respect_deleted` 为 true 时，回收站中未恢复的同名规则视为「已存在」，仅用于升级自动补齐。
/// 返回 `(新增条数, 跳过已存在条数, 未知分类列表)`。
pub fn import_missing(
    conn: &Connection,
    cats: Option<&[String]>,
    respect_deleted: bool,
) -> (usize, usize, Vec<String>) {
    let mut known = existing_names(conn, respect_deleted);
    let mut unknown = Vec::new();
    if let Some(list) = cats {
        for c in list {
            if !CATEGORIES.contains(&c.trim()) {
                unknown.push(c.clone());
            }
        }
    }
    let wanted = |c: &str| match cats {
        None => true,
        Some(list) => list.iter().any(|x| x.trim() == c),
    };
    let mut added = 0usize;
    let mut skipped = 0usize;
    for r in PRESET_RULES {
        if !wanted(r.category) {
            continue;
        }
        if known.contains(r.name) {
            skipped += 1;
            continue;
        }
        if conn
            .execute(
                "INSERT INTO point_rules (name, delta, category) VALUES (?1,?2,?3)",
                rusqlite::params![r.name, r.delta, r.category],
            )
            .is_ok()
        {
            added += 1;
            known.insert(r.name.to_string());
        }
    }
    (added, skipped, unknown)
}
