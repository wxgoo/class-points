use axum::{
    extract::{ConnectInfo, Multipart, Path, Query, State},
    body::Body,
    http::{HeaderMap, Method, Request, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use qrcode::QrCode;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::watch;
use tower_http::services::ServeDir;
use std::ffi::OsString;
use windows_service::{
    service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
};

#[path = "port_config.rs"]
mod port_config;
mod upgrade;
mod pets;
mod badges;
mod rules_presets;
mod rewards_presets;

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Connection>>,
    base_url: String,
    /// 已登录管理员的会话 token（内存中，服务重启后需重新登录）
    admin_sessions: Arc<Mutex<HashSet<String>>>,
    /// 锁屏解锁后签发的会话 token（与管理员权限隔离，仅用于放行写操作）
    lock_sessions: Arc<Mutex<HashSet<String>>>,
}

#[derive(Clone, Serialize)]
struct PetInfo {
    pet_type: String,
    pet_name: String,
    stage: i32,
    level: i32,
    svg: String,
    next_threshold: i32,
    progress: f32,
}

#[derive(Clone, Serialize)]
struct Student {
    id: i64,
    name: String,
    student_no: String,
    group_name: String,
    points: i32,
    available_points: i32,
    avatar_url: String,
    rank_title: String,
    pet: PetInfo,
    /// 当前宠物周期内的积分（总积分 - 本轮领养时的起始积分）
    cycle_points: i32,
    /// 累计毕业次数（毕业后再领养可累计）
    grad_count: i32,
    /// 当前这只宠物是否已经毕业（已记录毕业）
    cycle_graduated: bool,
    /// 历史累计总积分（开启新学期不清零，仅作个人历程记录）
    total_points: i32,
}

#[derive(Clone, Serialize)]
struct PointRule {
    id: i64,
    name: String,
    delta: i32,
    category: String,
}

#[derive(Clone, Serialize)]
struct PointLog {
    id: i64,
    student_id: i64,
    student_name: String,
    rule_name: String,
    delta: i32,
    note: String,
    operator: String,
    created_at: String,
    undone: i32,
    /// 所属学期（开启新学期后旧学期记录仅可查看，不可撤回）
    semester_id: i64,
}

#[derive(Clone, Serialize)]
struct Reward {
    id: i64,
    name: String,
    cost: i32,
    stock: i32,
    valid_days: i32,
    icon: String,
    #[serde(rename = "desc")]
    description: String,
}

#[derive(Deserialize)]
struct AddPointsReq {
    delta: i32,
    rule_name: Option<String>,
    note: Option<String>,
    operator: Option<String>,
}

#[derive(Deserialize)]
struct BatchReq {
    student_ids: Vec<i64>,
    delta: i32,
    rule_name: Option<String>,
    note: Option<String>,
    operator: Option<String>,
}

#[derive(Deserialize)]
struct RuleReq {
    name: String,
    delta: i32,
    category: Option<String>,
}

#[derive(Deserialize)]
struct RedeemReq {
    student_id: i64,
    reward_id: i64,
    use_date: Option<String>,
}

#[derive(Deserialize)]
struct RewardReq {
    name: String,
    cost: i32,
    stock: Option<i32>,
    valid_days: Option<i32>,
    icon: Option<String>,
    #[serde(rename = "desc")]
    description: Option<String>,
}

#[derive(Deserialize)]
struct UseDateReq {
    use_date: String,
}

#[derive(Deserialize)]
struct ValidDaysReq {
    valid_days: i32,
}

/// 奖品券有效天数默认值（可在管理后台为每个奖品单独设置，0 表示不限期）
fn default_valid_days() -> i32 {
    7
}

fn today_str() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// 校验 YYYY-MM-DD 日期字符串
fn is_valid_date(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

#[derive(Deserialize)]
struct AvatarPresetReq {
    avatar: String,
}

#[derive(Deserialize)]
struct PetUpdateReq {
    pet_type: Option<String>,
    pet_name: Option<String>,
    /// true = 毕业后重新领养，开启新一轮成长（新宠物从 Lv.1 重新成长，可再得毕业徽章）
    new_cycle: Option<bool>,
}

#[derive(Deserialize)]
struct StudentReq {
    name: String,
    student_no: Option<String>,
    group_name: Option<String>,
}

#[derive(Deserialize)]
struct ImportReq {
    /// 每行一个学生，支持 "姓名,学号,分组" 或 Tab 分隔
    text: String,
    /// true=清空后导入（覆盖），false=追加
    replace: Option<bool>,
}

#[derive(Deserialize)]
struct ClassNameReq {
    class_name: String,
}

#[derive(Deserialize)]
struct AdminLoginReq {
    password: String,
}

#[derive(Deserialize)]
struct AdminPasswordReq {
    old_password: String,
    new_password: String,
}

#[derive(Deserialize)]
struct AdminPasswordModeReq {
    enabled: bool,
    password: Option<String>,
}

#[derive(Serialize)]
struct SettingsResp {
    class_name: String,
    level_thresholds: Vec<i32>,
    default_thresholds: Vec<i32>,
    auto_lock_minutes: i32,
    semester_name: String,
}

#[derive(Deserialize)]
struct SemesterCreateReq {
    name: String,
    /// 是否清零本班学生积分；false（默认）表示保留积分继续累计（同一学年两个学期不清零）
    #[serde(default)]
    reset_points: bool,
    /// 是否同时清零可用积分（兑换余额）；false 表示保留
    #[serde(default)]
    reset_available: bool,
    /// 是否把宠物等级归零重新养（新一轮周期）；false 表示保留当前宠物与等级
    #[serde(default)]
    reset_pet_level: bool,
}

#[derive(Deserialize)]
struct SemesterRenameReq {
    name: String,
}

#[derive(Deserialize)]
struct AutoLockReq {
    minutes: i32,
}

#[derive(Deserialize)]
struct ClassReq {
    name: String,
}

#[derive(Deserialize)]
struct BatchUndoReq {
    #[serde(default)]
    ids: Vec<i64>,
}

#[derive(Deserialize)]
struct RewardPresetImportReq {
    #[serde(default)]
    categories: Vec<String>,
}

/// 管理后台默认密码（首次启动写入 settings，之后以数据库中的为准）
const DEFAULT_ADMIN_PASSWORD: &str = "1234";

/// 宠物成长阶段阈值（Lv.1~Lv.8 起始积分），可在管理后台修改
pub const DEFAULT_LEVEL_THRESHOLDS: [i32; 8] = [0, 10, 30, 60, 100, 150, 200, 300];

fn parse_thresholds(raw: &str) -> Option<[i32; 8]> {
    let mut out = [0i32; 8];
    let parts: Vec<&str> = raw.split(',').map(|s| s.trim()).collect();
    if parts.len() != 8 {
        return None;
    }
    for (i, p) in parts.iter().enumerate() {
        out[i] = p.parse::<i32>().ok()?;
    }
    if out[0] != 0 {
        return None;
    }
    for i in 1..8 {
        if out[i] <= out[i - 1] || out[i] > 1_000_000 {
            return None;
        }
    }
    Some(out)
}

/// 读取当前成长阈值（数据异常时回退默认值）
pub fn level_thresholds(conn: &Connection) -> [i32; 8] {
    parse_thresholds(&get_setting(conn, "level_thresholds", "")).unwrap_or(DEFAULT_LEVEL_THRESHOLDS)
}

/// 从请求里取出管理员会话 token：只认 X-Admin-Token 头
/// （不写 cookie / 不读 cookie，避免浏览器记住登录）
fn token_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(v) = headers.get("x-admin-token").and_then(|v| v.to_str().ok()) {
        return Some(v.to_string());
    }
    None
}

/// 是否启用了管理密码（默认关闭：全站免密，锁屏作为临时保护）
fn password_enabled(conn: &rusqlite::Connection) -> bool {
    get_setting(conn, "admin_password_enabled", "0") == "1"
}

/// 校验会话是否有效
fn is_authed(state: &AppState, headers: &HeaderMap) -> bool {
    match token_from_headers(headers) {
        Some(t) => state.admin_sessions.lock().unwrap().contains(&t),
        None => false,
    }
}

/// 管理操作是否放行：免密模式直接放行，否则需有效管理员会话
fn admin_ok(state: &AppState, headers: &HeaderMap) -> bool {
    if !password_enabled(&state.db.lock().unwrap()) {
        return true;
    }
    is_authed(state, headers)
}

/// 校验锁屏解锁令牌（与管理员会话分离）
fn lock_authed(state: &AppState, headers: &HeaderMap) -> bool {
    match headers.get("x-lock-token").and_then(|v| v.to_str().ok()) {
        Some(t) => state.lock_sessions.lock().unwrap().contains(t),
        None => false,
    }
}

/// 生成一个随机会话 token（无需加密强度，局域网内防误入即可）
fn new_session_token() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let pid = std::process::id() as u128;
    format!("{:x}{:x}", nanos, pid)
}

/// 鉴权中间件：只拦截管理类写操作与日志/报表读取；学生扫码用的接口保持开放
async fn admin_auth_middleware(
    State(state): State<AppState>,
    headers: HeaderMap,
    req: Request<Body>,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();

    // 无需登录就能访问的路径
    let public = path == "/api/admin/login"
        || path == "/api/admin/status"
        || path == "/api/admin/reset_password"
        || path == "/api/lock/status"
        || path == "/api/lock"
        || path == "/api/lock/verify"
        // 所有页面本身公开（页面内的写操作接口已单独鉴权；管理后台页面有登录遮罩）
        || method == Method::GET && (path == "/"
            || path == "/display" || path == "/admin" || path == "/report"
            || path == "/qr" || path == "/redeem" || path.starts_with("/qr/") || path == "/manual"
            || path.starts_with("/edit/") || path.starts_with("/static/"))
        || (method == Method::GET && matches!(
            path.as_str(),
            "/api/students" | "/api/settings" | "/api/pet_options" | "/api/rules" | "/api/rules/presets"
                | "/api/rewards" | "/api/rewards/presets" | "/api/report" | "/api/week_gain" | "/api/qr/site"
                | "/api/site_url" | "/api/upgrade/check" | "/api/honor" | "/api/classes" | "/api/semesters"
        ))
        || (method == Method::GET && path.starts_with("/api/students/"))
        || (method == Method::GET && path.starts_with("/api/export/"))
        || (method == Method::GET && path == "/api/redemptions/active")
        || (method == Method::POST && matches!(
            path.as_str(),
            // 学生扫码后的兑换，以及大屏点卡片直接课堂加减分（不需要密码；锁屏时仍会拦截）
            "/api/redeem" | "/api/classes"
        ))
        || (method == Method::POST
            && path.starts_with("/api/classes/")
            && (path.ends_with("/switch") || path.ends_with("/rename")))
        || (method == Method::POST
            && path.starts_with("/api/students/")
            && path.ends_with("/add"))
        || (method == Method::POST && (path.ends_with("/avatar") || path.ends_with("/avatar/preset") || path.ends_with("/pet")
            || path.ends_with("/use_date") || path.ends_with("/use")))
        || method == Method::OPTIONS;

    // 锁屏期间：除登录 / 重置 / 解锁接口和只读页面外，所有写操作需管理员或解锁令牌
    let lock_exempt = path == "/api/admin/login"
        || path == "/api/admin/reset_password"
        || path == "/api/lock/status"
        || path == "/api/lock"
        || path == "/api/lock/verify";
    let screen_locked = {
        let conn = state.db.lock().unwrap();
        get_setting(&conn, "screen_locked", "0") == "1"
    };
    // 大屏「点卡片加减分」平时免密码；锁屏期间需管理员会话或解锁令牌才能操作
    let quick_score = method == Method::POST
        && path.starts_with("/api/students/")
        && path.ends_with("/add");
    let unlocked = lock_authed(&state, &headers);

    if screen_locked
        && !lock_exempt
        && method != Method::GET
        && method != Method::OPTIONS
        && !is_authed(&state, &headers)
        && !unlocked
    {
        return StatusCode::LOCKED.into_response();
    }

    if public || admin_ok(&state, &headers) || (quick_score && unlocked) {
        next.run(req).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

#[derive(Deserialize)]
struct ReportQuery {
    range: Option<String>,
    /// 学期 id（不传=当前学期；历史学期忽略 range）
    semester_id: Option<i64>,
}

#[derive(Serialize)]
struct ReportRow {
    student_id: i64,
    name: String,
    student_no: String,
    group_name: String,
    total_delta: i32,
    positive_count: i32,
    negative_count: i32,
    top_rule: String,
    current_points: i32,
    rank_title: String,
}

fn rank_title(points: i32) -> String {
    let (title, icon) = match points {
        p if p >= 200 => ("王者", "👑"),
        p if p >= 150 => ("钻石", "💎"),
        p if p >= 100 => ("铂金", "🏆"),
        p if p >= 60 => ("黄金", "🥇"),
        p if p >= 30 => ("白银", "🥈"),
        p if p >= 10 => ("青铜", "🥉"),
        _ => ("新星", "✨"),
    };
    format!("{} {}", icon, title)
}

/// 将表内容导出为 JSON 数组（按列名），用于回收站完整快照
fn dump_table(conn: &rusqlite::Connection, table: &str) -> Vec<serde_json::Value> {
    let Ok(mut stmt) = conn.prepare(&format!("SELECT * FROM {}", table)) else { return vec![]; };
    let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let Ok(rows) = stmt.query_map([], |r| {
        let mut obj = serde_json::Map::new();
        for (i, c) in cols.iter().enumerate() {
            let v = match r.get_ref(i)? {
                rusqlite::types::ValueRef::Null => serde_json::Value::Null,
                rusqlite::types::ValueRef::Integer(x) => serde_json::Value::from(x),
                rusqlite::types::ValueRef::Real(x) => serde_json::Value::from(x),
                rusqlite::types::ValueRef::Text(t) => serde_json::Value::from(String::from_utf8_lossy(t).to_string()),
                rusqlite::types::ValueRef::Blob(_) => serde_json::Value::Null,
            };
            obj.insert(c.clone(), v);
        }
        Ok(serde_json::Value::Object(obj))
    }) else { return vec![]; };
    rows.filter_map(|r| r.ok()).collect()
}

/// 按列名把一行 JSON 写回表
fn insert_json_row(conn: &rusqlite::Connection, table: &str, row: &serde_json::Value, skip_id: bool) -> Result<(), rusqlite::Error> {
    let stmt = conn.prepare(&format!("SELECT * FROM {} LIMIT 0", table))?;
    let cols: Vec<String> = stmt.column_names().iter()
        .map(|s| s.to_string())
        .filter(|c| !(skip_id && c.as_str() == "id"))
        // 旧版备份/快照里没有的新列不写入，交给数据库默认值（例如班级 class_id、宠物起始积分等）
        .filter(|c| row.as_object().map(|o| o.contains_key(c)).unwrap_or(true))
        .collect();
    drop(stmt);
    if cols.is_empty() { return Ok(()); }
    let sql = format!("INSERT INTO {} ({}) VALUES ({})", table, cols.join(","), vec!["?"; cols.len()].join(","));
    let vals: Vec<rusqlite::types::Value> = cols.iter().map(|c| match row.get(c) {
        None | Some(serde_json::Value::Null) => rusqlite::types::Value::Null,
        Some(serde_json::Value::Bool(b)) => rusqlite::types::Value::Integer(if *b { 1 } else { 0 }),
        Some(serde_json::Value::Number(n)) => n.as_i64().map(rusqlite::types::Value::Integer)
            .or_else(|| n.as_f64().map(rusqlite::types::Value::Real))
            .unwrap_or(rusqlite::types::Value::Null),
        Some(serde_json::Value::String(s)) => rusqlite::types::Value::Text(s.clone()),
        _ => rusqlite::types::Value::Null,
    }).collect();
    conn.execute(&sql, rusqlite::params_from_iter(vals))?;
    Ok(())
}

/// 从 JSON 快照恢复整张表（先清空再写入）
fn restore_table(conn: &rusqlite::Connection, table: &str, rows: &[serde_json::Value]) -> Result<(), rusqlite::Error> {
    conn.execute(&format!("DELETE FROM {}", table), [])?;
    for row in rows {
        insert_json_row(conn, table, row, false)?;
    }
    Ok(())
}

fn init_db() -> Connection {
    let conn = Connection::open("class_points.db").expect("open db");
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;

         CREATE TABLE IF NOT EXISTS students (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL,
             student_no TEXT NOT NULL,
             group_name TEXT NOT NULL DEFAULT '未分组',
             points INTEGER NOT NULL DEFAULT 0,
             available_points INTEGER NOT NULL DEFAULT 0,
             avatar_url TEXT NOT NULL DEFAULT '/static/avatars/default.png'
         );

         CREATE TABLE IF NOT EXISTS point_rules (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL,
             delta INTEGER NOT NULL,
             category TEXT NOT NULL DEFAULT '课堂'
         );

         CREATE TABLE IF NOT EXISTS point_logs (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             student_id INTEGER NOT NULL,
             rule_name TEXT NOT NULL,
             delta INTEGER NOT NULL,
             note TEXT NOT NULL DEFAULT '',
             operator TEXT NOT NULL DEFAULT '',
             created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
             undone INTEGER NOT NULL DEFAULT 0
         );

         CREATE TABLE IF NOT EXISTS rewards (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL,
             cost INTEGER NOT NULL,
             stock INTEGER NOT NULL DEFAULT -1,
             valid_days INTEGER NOT NULL DEFAULT 7
         );

         CREATE TABLE IF NOT EXISTS redemptions (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             student_id INTEGER NOT NULL,
             reward_id INTEGER NOT NULL,
             reward_name TEXT NOT NULL,
             cost INTEGER NOT NULL,
             created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
             undone INTEGER NOT NULL DEFAULT 0,
             use_date TEXT NOT NULL DEFAULT '',
             expire_date TEXT NOT NULL DEFAULT '',
             used INTEGER NOT NULL DEFAULT 0,
             used_at TEXT NOT NULL DEFAULT ''
         );

         CREATE TABLE IF NOT EXISTS settings (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS student_badges (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             student_id INTEGER NOT NULL,
             badge_key TEXT NOT NULL,
             awarded_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
             UNIQUE(student_id, badge_key)
         );

         CREATE TABLE IF NOT EXISTS graduations (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             student_id INTEGER NOT NULL,
             cycle INTEGER NOT NULL DEFAULT 0,
             pet_type TEXT NOT NULL DEFAULT '',
             pet_name TEXT NOT NULL DEFAULT '',
             graduated_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
             UNIQUE(student_id, cycle)
         );

         CREATE TABLE IF NOT EXISTS classes (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL UNIQUE,
             created_at TEXT NOT NULL DEFAULT (datetime('now','localtime'))
         );

         CREATE TABLE IF NOT EXISTS semesters (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             class_id INTEGER NOT NULL DEFAULT 1,
             name TEXT NOT NULL,
             started_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
             ended_at TEXT NOT NULL DEFAULT '',
             stat_students INTEGER NOT NULL DEFAULT 0,
             stat_plus INTEGER NOT NULL DEFAULT 0,
             stat_minus INTEGER NOT NULL DEFAULT 0,
             stat_logs INTEGER NOT NULL DEFAULT 0,
             carry_points INTEGER NOT NULL DEFAULT 0
         );

         CREATE TABLE IF NOT EXISTS deleted_items (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             kind TEXT NOT NULL,
             item_id INTEGER NOT NULL,
             name TEXT NOT NULL,
             payload TEXT NOT NULL,
             deleted_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
             restored INTEGER NOT NULL DEFAULT 0
         );",
    )
    .expect("schema");

    let _ = conn.execute("ALTER TABLE students ADD COLUMN pet_type TEXT NOT NULL DEFAULT 'cat'", []);
    let _ = conn.execute("ALTER TABLE students ADD COLUMN pet_name TEXT NOT NULL DEFAULT ''", []);
    // 多班级：每名学生归属一个班级；宠物周期：毕业后重新领养时以当时的积分作为新一轮起点
    let _ = conn.execute("ALTER TABLE students ADD COLUMN class_id INTEGER NOT NULL DEFAULT 1", []);
    let _ = conn.execute("ALTER TABLE students ADD COLUMN pet_start_points INTEGER NOT NULL DEFAULT 0", []);
    let _ = conn.execute("ALTER TABLE students ADD COLUMN pet_cycle INTEGER NOT NULL DEFAULT 0", []);
    // 学期：积分记录/兑换记录所属学期；学生历史累计总积分（开启新学期不清零）
    let _ = conn.execute("ALTER TABLE students ADD COLUMN total_points INTEGER NOT NULL DEFAULT 0", []);
    let _ = conn.execute("ALTER TABLE point_logs ADD COLUMN semester_id INTEGER NOT NULL DEFAULT 0", []);
    let _ = conn.execute("ALTER TABLE redemptions ADD COLUMN semester_id INTEGER NOT NULL DEFAULT 0", []);
    // 开启新学期时是否保留积分继续累计（1=延续累计，0=清零重新起跑）
    let _ = conn.execute("ALTER TABLE semesters ADD COLUMN carry_points INTEGER NOT NULL DEFAULT 0", []);
    // 奖品图标与说明（预设奖品库）
    let _ = conn.execute("ALTER TABLE rewards ADD COLUMN icon TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE rewards ADD COLUMN description TEXT NOT NULL DEFAULT ''", []);
    // 兼容旧数据库：操作人（学科）字段
    let _ = conn.execute("ALTER TABLE point_logs ADD COLUMN operator TEXT NOT NULL DEFAULT ''", []);
    // 兼容旧数据库：奖品券有效期 / 指定使用日期 / 核销状态
    let _ = conn.execute("ALTER TABLE rewards ADD COLUMN valid_days INTEGER NOT NULL DEFAULT 7", []);
    let _ = conn.execute("ALTER TABLE redemptions ADD COLUMN use_date TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE redemptions ADD COLUMN expire_date TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE redemptions ADD COLUMN used INTEGER NOT NULL DEFAULT 0", []);
    let _ = conn.execute("ALTER TABLE redemptions ADD COLUMN used_at TEXT NOT NULL DEFAULT ''", []);
    // 历史兑换记录回填到期日（兑换时间 +7 天），过期券自动从学生卡片消失
    let _ = conn.execute(
        "UPDATE redemptions SET expire_date = date(created_at, '+7 days') WHERE expire_date = '' AND created_at != ''",
        [],
    );

    // 预设规则库（课堂/作业/纪律/品德/劳动/荣誉 6 类共 93 条）：
    // 首次安装全部写入；旧版本升级时仅补齐缺失项（不覆盖已有规则、不恢复回收站中用户删除的规则）。
    // 通过 settings.rules_preset_v2 保证只在升级后的首次启动执行一次。
    if get_setting(&conn, "rules_preset_v2", "0") != "1" {
        let existing: i64 = conn
            .query_row("SELECT COUNT(*) FROM point_rules", [], |r| r.get(0))
            .unwrap_or(0);
        let fresh = existing == 0;
        let (added, skipped, _) = rules_presets::import_missing(&conn, None, !fresh);
        let _ = conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('rules_preset_v2', '1')",
            [],
        );
        let total_now: i64 = conn
            .query_row("SELECT COUNT(*) FROM point_rules", [], |r| r.get(0))
            .unwrap_or(0);
        log_line(&format!(
            "预设规则库已就绪（{}）：新增 {} 条，跳过已存在或已删除 {} 条，当前规则库共 {} 条",
            if fresh { "首次安装" } else { "升级补齐" },
            added,
            skipped,
            total_now
        ));
    }

    // 默认班级名（用户可在管理后台改）
    let _ = conn.execute(
        "INSERT OR IGNORE INTO settings (key, value) VALUES ('class_name', '班级积分')",
        [],
    );
    // 多班级：旧版本把 settings.class_name 迁移为第一个班级；当前班级保存在 settings.current_class_id
    let cls_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM classes", [], |r| r.get(0))
        .unwrap_or(0);
    if cls_count == 0 {
        let legacy = get_setting(&conn, "class_name", "班级积分");
        let legacy = if legacy.trim().is_empty() { "班级积分".to_string() } else { legacy };
        let _ = conn.execute("INSERT INTO classes (name) VALUES (?1)", params![legacy]);
    }
    let cur_ok = get_setting(&conn, "current_class_id", "")
        .parse::<i64>()
        .ok()
        .map(|id| {
            conn.query_row("SELECT COUNT(*) FROM classes WHERE id=?1", params![id], |r| r.get::<_, i64>(0))
                .unwrap_or(0)
                > 0
        })
        .unwrap_or(false);
    if !cur_ok {
        let first: i64 = conn
            .query_row("SELECT COALESCE(MIN(id),1) FROM classes", [], |r| r.get(0))
            .unwrap_or(1);
        let _ = conn.execute(
            "INSERT INTO settings (key,value) VALUES ('current_class_id',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![first.to_string()],
        );
    }
    // 管理后台默认密码（仅首次写入，之后以数据库为准，用户可在后台修改）
    let _ = conn.execute(
        "INSERT OR IGNORE INTO settings (key, value) VALUES ('admin_password', ?1)",
        params![DEFAULT_ADMIN_PASSWORD],
    );

    // 仅首次初始化（无 seeded 标记）时写入示例名单；
    // 用户清空/导入自己的名单后，不会再冒出示例数据。
    let seeded: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM settings WHERE key='seeded'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if seeded == 0 {
        let stu_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM students", [], |r| r.get(0))
            .unwrap_or(0);
        if stu_count == 0 {
            for (n, no, g, p, ap, a, pt) in [
                ("张三", "2024001", "第一组", 10, 10, "/static/avatars/1.png", "cat"),
                ("李四", "2024002", "第一组", 25, 25, "/static/avatars/2.png", "dog"),
                ("王五", "2024003", "第二组", 8, 8, "/static/avatars/3.png", "dino"),
                ("赵六", "2024004", "第二组", 42, 32, "/static/avatars/4.png", "unicorn"),
                ("钱七", "2024005", "第三组", 15, 15, "/static/avatars/5.png", "penguin"),
                ("孙八", "2024006", "第三组", 30, 30, "/static/avatars/6.png", "panda"),
            ] {
                conn.execute(
                    "INSERT INTO students (name, student_no, group_name, points, available_points, avatar_url, pet_type)
                     VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    params![n, no, g, p, ap, a, pt],
                )
                .unwrap();
            }
        }
        let _ = conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES ('seeded', '1')",
            [],
        );
    }

    let rw_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM rewards", [], |r| r.get(0))
        .unwrap_or(0);
    if rw_count == 0 {
        // 新安装写入 10 个带图标的起始奖品；其余可在「奖品预设库」按分类导入
        for key in rewards_presets::STARTER_KEYS {
            if let Some(p) = rewards_presets::by_key(key) {
                conn.execute(
                    "INSERT INTO rewards (name, cost, stock, valid_days, icon, description) VALUES (?1,?2,?3,?4,?5,?6)",
                    params![p.name, p.cost, p.stock, p.valid_days, p.icon, p.desc],
                )
                .ok();
            }
        }
    }
    // 旧版本已有的奖品：按名称匹配预设，补全图标与说明（不覆盖用户自定义）
    for p in rewards_presets::PRESETS {
        let _ = conn.execute(
            "UPDATE rewards SET icon=?1, description=?2 WHERE name=?3 AND (icon='' OR description='')",
            params![p.icon, p.desc, p.name],
        );
    }
    // 学期初始化：每个班级补齐当前学期，回填历史记录/兑换的学期归属与累计总积分（幂等）
    backfill_semesters(&conn);
    // 历史学生补发荣誉徽章与毕业记录（幂等）
    badges::legacy_graduations(&conn);
    badges::sync_all(&conn);
    conn
}

const STUDENT_COLS: &str = "id,name,student_no,group_name,points,available_points,avatar_url,pet_type,pet_name,pet_start_points,pet_cycle,total_points";

fn student_from_row(r: &rusqlite::Row, th: &[i32; 8], gs: &badges::GradStat) -> rusqlite::Result<Student> {
    let points: i32 = r.get(4)?;
    let pet_type: String = r.get(7)?;
    let pet_name: String = r.get(8)?;
    let start: i32 = r.get(9)?;
    let cycle: i64 = r.get(10)?;
    let cycle_points = (points - start).max(0);
    Ok(Student {
        id: r.get(0)?,
        name: r.get(1)?,
        student_no: r.get(2)?,
        group_name: r.get(3)?,
        points,
        available_points: r.get(5)?,
        avatar_url: r.get(6)?,
        rank_title: rank_title(points),
        pet: pet_info(cycle_points, &pet_type, &pet_name, th),
        cycle_points,
        grad_count: gs.count,
        cycle_graduated: gs.cycles.contains(&cycle),
        total_points: r.get::<_, Option<i32>>(11)?.unwrap_or(points),
    })
}

// ---------- 学期（开学季重置）：每个班级独立维护学期序列 ----------
/// 默认学期名：按当前日期推断学年学期（9月~次年1月=第一学期，2~8月=第二学期）
fn default_semester_name() -> String {
    use chrono::Datelike;
    let now = chrono::Local::now();
    let (y, m) = (now.year(), now.month());
    if m >= 9 {
        format!("{}-{} 第一学期", y, y + 1)
    } else if m == 1 {
        format!("{}-{} 第一学期", y - 1, y)
    } else {
        format!("{}-{} 第二学期", y - 1, y)
    }
}

/// 当前进行中的学期 id（该班级 ended_at='' 的最新一条；没有则为 0）
fn current_semester_id(conn: &Connection, class_id: i64) -> i64 {
    conn.query_row(
        "SELECT COALESCE(MAX(id),0) FROM semesters WHERE class_id=?1 AND ended_at=''",
        params![class_id],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

fn semester_name_of(conn: &Connection, class_id: i64) -> String {
    let id = current_semester_id(conn, class_id);
    conn.query_row("SELECT name FROM semesters WHERE id=?1", params![id], |r| r.get::<_, String>(0))
        .unwrap_or_default()
}

/// 某名学生所属班级的当前学期 id
fn semester_for_student(conn: &Connection, student_id: i64) -> i64 {
    let cid: i64 = conn
        .query_row("SELECT class_id FROM students WHERE id=?1", params![student_id], |r| r.get(0))
        .unwrap_or(1);
    current_semester_id(conn, cid)
}

/// 补齐当前学期并回填历史数据（幂等；启动迁移、恢复备份、回收站恢复后调用）
fn backfill_semesters(conn: &Connection) {
    let mut cids: Vec<(i64, String)> = Vec::new();
    if let Ok(mut stmt) = conn.prepare("SELECT id, COALESCE(created_at,'') FROM classes ORDER BY id") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))) {
            cids.extend(rows.flatten());
        }
    }
    for (cid, created_at) in cids {
        if current_semester_id(conn, cid) > 0 {
            continue;
        }
        // 学期起始时间：该班最早一条积分记录的时间；没有记录则用班级创建时间
        let earliest: Option<String> = conn
            .query_row(
                "SELECT MIN(l.created_at) FROM point_logs l JOIN students s ON s.id=l.student_id WHERE s.class_id=?1",
                params![cid],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten();
        let started = earliest
            .filter(|s| !s.is_empty())
            .or_else(|| if created_at.is_empty() { None } else { Some(created_at) })
            .unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
        let _ = conn.execute(
            "INSERT INTO semesters (class_id, name, started_at) VALUES (?1,?2,?3)",
            params![cid, default_semester_name(), started],
        );
    }
    // 归属缺失（semester_id=0 或指向不存在的学期）的记录 → 归入所在班级的当前学期
    for table in ["point_logs", "redemptions"] {
        let _ = conn.execute(
            &format!(
                "UPDATE {} SET semester_id = COALESCE((
                     SELECT se.id FROM semesters se JOIN students st ON st.class_id=se.class_id
                     WHERE st.id={}.student_id AND se.ended_at='' ORDER BY se.id DESC LIMIT 1), 0)
                 WHERE semester_id NOT IN (SELECT id FROM semesters)",
                table, table
            ),
            [],
        );
    }
    // 旧数据/旧备份没有累计总积分：以当前积分为起点
    let _ = conn.execute("UPDATE students SET total_points = points WHERE total_points = 0 AND points <> 0", []);
}

fn grad_stat_of(conn: &Connection, sid: i64) -> badges::GradStat {
    let mut st = badges::GradStat::default();
    if let Ok(mut stmt) = conn.prepare("SELECT cycle, graduated_at FROM graduations WHERE student_id=?1") {
        if let Ok(rows) = stmt.query_map(params![sid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))) {
            for (cyc, at) in rows.flatten() {
                st.count += 1;
                st.cycles.insert(cyc);
                if at > st.last_at {
                    st.last_at = at;
                }
            }
        }
    }
    st
}

/// 按 id 读取单名学生（不限班级，供手机端编辑页与加分接口返回最新状态）
fn student_by_id(conn: &Connection, id: i64) -> Option<Student> {
    let th = level_thresholds(conn);
    let gs = grad_stat_of(conn, id);
    let mut stmt = conn
        .prepare(&format!("SELECT {} FROM students WHERE id=?1", STUDENT_COLS))
        .ok()?;
    stmt.query_row(params![id], |r| student_from_row(r, &th, &gs)).ok()
}

/// 当前班级的学生名单（按录入顺序）
fn query_students(conn: &Connection, class_id: i64) -> Vec<Student> {
    let th = level_thresholds(conn);
    let stats = badges::graduation_stats(conn);
    let default_gs = badges::GradStat::default();
    let mut stmt = conn
        .prepare(&format!("SELECT {} FROM students WHERE class_id=?1 ORDER BY id", STUDENT_COLS))
        .unwrap();
    let rows = stmt
        .query_map(params![class_id], |r| {
            let id: i64 = r.get(0)?;
            let gs = stats.get(&id).unwrap_or(&default_gs);
            student_from_row(r, &th, gs)
        })
        .unwrap();
    rows.filter_map(|r| r.ok()).collect()
}

/// 全站统一顶部导航：所有页面由服务端注入同一份 HTML，按钮数量、顺序、样式恒定
fn render_page(template: &str, active: &str) -> Html<String> {
    let items: &[(&str, &str, &str, Option<&str>)] = &[
        ("/display", "🏆", "大屏展示", None),
        ("/report", "📊", "积分报表", None),
        ("/redeem", "🌟", "积分管理", None),
        ("#qr", "📲", "手机扫码进站", Some("showSiteQr()")),
        ("#theme", "🎨", "换皮肤", Some("randomTheme()")),
        ("/manual", "📖", "使用手册", None),
        ("/admin", "⚙️", "管理后台", None),
        ("#lock", "🔒", "锁屏", Some("showLock()")),
    ];
    let mut nav = String::from("<nav class=\"cartoon-nav\" id=\"cartoonNav\" data-theme=\"lollipop\">\n");
    for (href, emoji, label, onclick) in items {
        let cls = if *href == active { "nav-btn active" } else { "nav-btn" };
        match onclick {
            Some(js) => nav.push_str(&format!(
                "  <button class=\"{}\" type=\"button\" onclick=\"{}\"><span class=\"nav-emoji\">{}</span>{}</button>\n",
                cls, js, emoji, label
            )),
            None => nav.push_str(&format!(
                "  <a class=\"{}\" href=\"{}\"><span class=\"nav-emoji\">{}</span>{}</a>\n",
                cls, href, emoji, label
            )),
        }
    }
    // 最右侧两枚按钮：打赏紧邻升级，尺寸与普通导航按钮一致
    nav.push_str("  <button class=\"nav-btn\" type=\"button\" onclick=\"showDonate()\" title=\"打赏支持（完全自愿）\"><span class=\"nav-emoji\">💝</span>打赏</button>\n");
    nav.push_str("  <button class=\"nav-btn\" type=\"button\" onclick=\"showUpgrade()\" title=\"从 Gitee 检查并升级到最新版本\"><span class=\"nav-emoji\">⬆️</span>升级</button>\n");
    nav.push_str("</nav>");
    nav.push_str(
        "<div class=\"donate-mask\" id=\"donateMask\">\
         <div class=\"donate-box\">\
         <div class=\"donate-title\">❤ 打赏支持（完全自愿）</div>\
         <div class=\"donate-desc\">如果这个小工具对您有帮助，欢迎扫码打赏支持持续维护；打赏完全自愿，不影响任何功能。</div>\
         <div class=\"donate-qrs\">\
         <div class=\"donate-item\"><img src=\"/static/donate_wechat.png\" alt=\"微信支付收款码\" onclick=\"toggleDonateQr(this)\" title=\"点击放大\"><span>微信支付</span><small>微信扫一扫</small></div>\
         <div class=\"donate-item\"><img src=\"/static/donate_alipay.png\" alt=\"支付宝收款码\" onclick=\"toggleDonateQr(this)\" title=\"点击放大\"><span>支付宝</span><small>支付宝扫一扫</small></div>\
         </div>\
         <button class=\"donate-close\" type=\"button\" onclick=\"closeDonate()\">关闭</button>\
         </div></div>"
    );
    nav.push_str(&format!(
        "<div class=\"donate-mask\" id=\"upgradeMask\">\
         <div class=\"donate-box upgrade-box\">\
         <div class=\"donate-title\">⬆️ 远程升级（Gitee）</div>\
         <div class=\"upgrade-ver\"><span>当前版本：<b>v{}</b></span><span>最新版本：<b id=\"upgradeLatest\">检查中…</b></span></div>\
         <div class=\"upgrade-status\" id=\"upgradeStatus\">正在连接 Gitee 检查最新版本…</div>\
         <div class=\"upgrade-notes\" id=\"upgradeNotes\"></div>\
         <div class=\"upgrade-auth\" id=\"upgradeAuth\" style=\"display:none\">\
         <input type=\"password\" id=\"upgradePwd\" placeholder=\"请输入管理密码\" autocomplete=\"off\">\
         <button type=\"button\" onclick=\"upgradeLogin()\">登录</button>\
         </div>\
         <div class=\"upgrade-actions\">\
         <button class=\"upgrade-btn secondary\" type=\"button\" onclick=\"checkUpgrade(true)\">重新检查</button>\
         <button class=\"upgrade-btn primary\" id=\"upgradeDoBtn\" type=\"button\" onclick=\"doUpgrade()\" disabled>立即升级</button>\
         <a class=\"upgrade-btn link\" href=\"https://gitee.com/wxgoo/class-points/releases\" target=\"_blank\" rel=\"noopener\">Gitee Release</a>\
         </div>\
         <button class=\"donate-close\" type=\"button\" onclick=\"closeUpgrade()\">关闭</button>\
         </div></div>",
        upgrade::APP_VERSION
    ));
    nav.push_str(
        "<div class=\"lock-mask\" id=\"lockMask\">\
         <div class=\"lock-box\">\
         <div class=\"lock-icon\">🔒</div>\
         <div class=\"donate-title\">已锁屏</div>\
         <div class=\"donate-desc\">为防止学生误操作，已锁定当前页面。请输入锁屏密码、安全码或管理密码解锁。</div>\
         <input type=\"password\" id=\"lockPwd\" placeholder=\"请输入解锁密码\" autocomplete=\"off\">\
         <div class=\"lock-msg\" id=\"lockMsg\"></div>\
         <button class=\"upgrade-btn primary\" type=\"button\" onclick=\"doUnlock()\">解锁</button>\
         </div></div>"
    );
    Html(template
        .replace("<!--NAV_CSS-->", "<link rel=\"stylesheet\" href=\"/static/nav.css?v=8\">")
        .replace("<!--NAV-->", &nav)
        .replace("<!--NAV_JS-->", "<script src=\"/static/nav.js?v=8\"></script>"))
}

async fn display_page() -> Html<String> {
    render_page(include_str!("display.html"), "/display")
}

async fn edit_page(Path(id): Path<i64>, State(state): State<AppState>) -> Html<String> {
    let conn = state.db.lock().unwrap();
    let s: Option<Student> = student_by_id(&conn, id);
    drop(conn);
    match s {
        Some(s) => render_page(
            &include_str!("edit.html")
                .replace("{{ID}}", &s.id.to_string())
                .replace("{{NAME}}", &s.name)
                .replace("{{NO}}", &s.student_no)
                .replace("{{GROUP}}", &s.group_name)
                .replace("{{POINTS}}", &s.points.to_string())
                .replace("{{AVAILABLE}}", &s.available_points.to_string())
                .replace("{{AVATAR}}", &s.avatar_url)
                .replace("{{RANK}}", &s.rank_title)
                .replace("{{PET_SVG}}", &s.pet.svg)
                .replace("{{PET_LEVEL}}", &s.pet.level.to_string())
                .replace("{{PET_NAME}}", if s.pet.pet_name.is_empty() { "我的宠物" } else { &s.pet.pet_name })
                .replace("{{PET_NAME_RAW}}", &s.pet.pet_name)
                .replace("{{PET_TYPE}}", &s.pet.pet_type),
            "/redeem",
        ),
        None => Html("<h2>学生不存在</h2>".to_string()),
    }
}

async fn admin_page() -> Html<String> {
    render_page(include_str!("admin.html"), "/admin")
}

async fn manual_page() -> Html<String> {
    render_page(include_str!("manual_page.html"), "/manual")
}

/// 管理后台登录：密码正确则发会话 token（仅返回给前端内存，不写 cookie）
async fn api_admin_login(
    State(_state): State<AppState>,
    Json(req): Json<AdminLoginReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let conn = _state.db.lock().unwrap();
    let expected = get_setting(&conn, "admin_password", DEFAULT_ADMIN_PASSWORD);
    let enabled = password_enabled(&conn);
    drop(conn);
    if enabled && req.password != expected {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let token = new_session_token();
    _state.admin_sessions.lock().unwrap().insert(token.clone());
    Ok(Json(serde_json::json!({ "ok": true, "token": token })))
}

/// 查询当前是否已登录、是否启用管理密码（前端刷新页面时用）
async fn api_admin_status(State(state): State<AppState>, headers: HeaderMap) -> Json<serde_json::Value> {
    let enabled = password_enabled(&state.db.lock().unwrap());
    Json(serde_json::json!({
        "logged_in": !enabled || is_authed(&state, &headers),
        "password_enabled": enabled
    }))
}

/// 启用/关闭管理密码（默认免密；需提供当前管理密码以确认）
async fn api_admin_password_mode(
    State(state): State<AppState>,
    Json(req): Json<AdminPasswordModeReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let conn = state.db.lock().unwrap();
    let expected = get_setting(&conn, "admin_password", DEFAULT_ADMIN_PASSWORD);
    if req.password.unwrap_or_default() != expected {
        return Err(StatusCode::UNAUTHORIZED);
    }
    conn.execute(
        "INSERT INTO settings (key,value) VALUES ('admin_password_enabled',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![if req.enabled { "1" } else { "0" }],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    drop(conn);
    if !req.enabled {
        state.admin_sessions.lock().unwrap().clear();
    }
    log_line(if req.enabled { "已启用管理密码" } else { "已关闭管理密码（全站免密）" });
    Ok(Json(serde_json::json!({ "ok": true, "password_enabled": req.enabled })))
}

/// 修改管理密码
async fn api_admin_change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<AdminPasswordReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if !admin_ok(&state, &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let new_pwd = req.new_password.trim().to_string();
    if new_pwd.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    let old = get_setting(&conn, "admin_password", DEFAULT_ADMIN_PASSWORD);
    if req.old_password != old {
        return Err(StatusCode::UNAUTHORIZED);
    }
    conn.execute(
        "INSERT INTO settings (key,value) VALUES ('admin_password',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![new_pwd],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// 忘记管理密码：仅允许本机（127.0.0.1 / ::1）重置为默认密码，局域网设备不可调用
async fn api_admin_reset_password(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if !peer.ip().is_loopback() {
        return Err(StatusCode::FORBIDDEN);
    }
    let conn = state.db.lock().unwrap();
    conn.execute(
        "INSERT INTO settings (key,value) VALUES ('admin_password',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![DEFAULT_ADMIN_PASSWORD],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    conn.execute(
        "INSERT INTO settings (key,value) VALUES ('admin_password_enabled','0') ON CONFLICT(key) DO UPDATE SET value='0'",
        [],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    drop(conn);
    // 重置后使所有已登录会话失效，并恢复免密模式
    state.admin_sessions.lock().unwrap().clear();
    log_line("管理密码已在本机重置为默认密码并恢复免密模式");
    Ok(Json(serde_json::json!({ "ok": true, "password": DEFAULT_ADMIN_PASSWORD })))
}

async fn report_page() -> Html<String> {
    render_page(include_str!("report.html"), "/report")
}

/// 旧「扫码页」入口统一跳转到学生积分管理页
async fn qr_redirect() -> axum::response::Redirect {
    axum::response::Redirect::temporary("/redeem")
}

async fn redeem_page() -> Html<String> {
    render_page(include_str!("redeem.html"), "/redeem")
}

fn render_qr_png(url: &str) -> Response {
    let code = match QrCode::new(url.as_bytes()) {
        Ok(c) => c,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let img = code.render::<image::Luma<u8>>().min_dimensions(300, 300).build();
    let mut buf = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    if image::DynamicImage::ImageLuma8(img)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .is_err()
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    ([(axum::http::header::CONTENT_TYPE, "image/png")], buf).into_response()
}

async fn qr_png(Path(id): Path<i64>, State(state): State<AppState>) -> Response {
    render_qr_png(&format!("{}/edit/{}", state.base_url, id))
}

/// 站点入口二维码：手机在局域网内扫码直接打开本站点（自动使用实际端口）
async fn site_qr_png(State(state): State<AppState>) -> Response {
    render_qr_png(&state.base_url)
}

/// 站点局域网地址（供弹窗展示与复制，与二维码内容一致）
async fn site_url(State(state): State<AppState>) -> String {
    state.base_url.clone()
}

// ---------- 锁屏保护（借鉴班级宠物园，防学生误操作） ----------
#[derive(Deserialize)]
struct LockVerifyReq {
    password: String,
}
#[derive(Deserialize)]
struct LockSettingsReq {
    lock_password: String,
    safety_code: String,
}

async fn api_lock_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let conn = state.db.lock().unwrap();
    let locked = get_setting(&conn, "screen_locked", "0") == "1";
    Json(serde_json::json!({ "locked": locked }))
}

/// 一键锁屏：清空解锁会话并落盘，服务重启后仍保持锁屏
async fn api_lock_screen(State(state): State<AppState>) -> Json<serde_json::Value> {
    {
        let conn = state.db.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO settings (key,value) VALUES ('screen_locked','1') ON CONFLICT(key) DO UPDATE SET value='1'",
            [],
        );
    }
    state.lock_sessions.lock().unwrap().clear();
    Json(serde_json::json!({ "ok": true, "locked": true }))
}

/// 解锁：锁屏密码、安全码或管理密码任一正确即可；签发与管理员权限隔离的解锁令牌
async fn api_lock_verify(
    State(state): State<AppState>,
    Json(req): Json<LockVerifyReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let conn = state.db.lock().unwrap();
    let lock_pwd = get_setting(&conn, "lock_password", DEFAULT_ADMIN_PASSWORD);
    let safety_code = get_setting(&conn, "safety_code", "");
    let admin_pwd = get_setting(&conn, "admin_password", DEFAULT_ADMIN_PASSWORD);
    drop(conn);
    let p = req.password.trim();
    let ok = (!p.is_empty())
        && (p == lock_pwd
            || (!safety_code.is_empty() && p == safety_code)
            || p == admin_pwd);
    if !ok {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let _ = state.db.lock().unwrap().execute(
        "INSERT INTO settings (key,value) VALUES ('screen_locked','0') ON CONFLICT(key) DO UPDATE SET value='0'",
        [],
    );
    let token = new_session_token();
    state.lock_sessions.lock().unwrap().insert(token.clone());
    Ok(Json(serde_json::json!({ "ok": true, "token": token })))
}

/// 管理后台设置独立锁屏密码与安全码
async fn api_lock_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LockSettingsReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if !admin_ok(&state, &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let lock_pwd = req.lock_password.trim();
    if lock_pwd.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    for (k, v) in [("lock_password", lock_pwd), ("safety_code", req.safety_code.trim())] {
        conn.execute(
            "INSERT INTO settings (key,value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![k, v],
        )
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ---------- 整库备份与恢复 ----------
async fn api_backup_export(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    if !admin_ok(&state, &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let mut data = serde_json::Map::new();
    data.insert("format".into(), serde_json::json!("classpoints_backup_v1"));
    data.insert(
        "exported_at".into(),
        serde_json::json!(chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()),
    );
    let conn = state.db.lock().unwrap();
    for table in [
        "classes", "students", "point_rules", "point_logs", "rewards", "redemptions", "settings",
        "deleted_items", "student_badges", "graduations", "semesters",
    ] {
        data.insert(table.into(), serde_json::json!(dump_table(&conn, table)));
    }
    drop(conn);
    let body = serde_json::to_vec_pretty(&data).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((
        [
            ("content-type", "application/json; charset=utf-8"),
            ("content-disposition", "attachment; filename=\"classpoints_backup.json\""),
        ],
        body,
    )
        .into_response())
}

async fn api_backup_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if !admin_ok(&state, &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if req.get("format").and_then(|v| v.as_str()) != Some("classpoints_backup_v1") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut conn = state.db.lock().unwrap();
    let tx = conn.transaction().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut counts = serde_json::Map::new();
    // 兼容旧备份：没有 student_badges 表数据时保留现有徽章
    for table in [
        "classes", "students", "point_rules", "point_logs", "rewards", "redemptions", "settings", "deleted_items",
        "semesters",
    ] {
        tx.execute(&format!("DELETE FROM {}", table), [])
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let mut n = 0;
        if let Some(rows) = req.get(table).and_then(|v| v.as_array()) {
            for row in rows {
                // 密码类设置不随备份覆盖，避免恢复后把自己锁在外面
                if table == "settings" {
                    let key = row.get("key").and_then(|v| v.as_str()).unwrap_or("");
                    if matches!(key, "admin_password" | "lock_password" | "safety_code" | "screen_locked") {
                        continue;
                    }
                }
                if insert_json_row(&tx, table, row, false).is_ok() {
                    n += 1;
                }
            }
        }
        counts.insert(table.into(), serde_json::json!(n));
    }
    // 若备份包含徽章记录则原样恢复，否则清空后按当前数据重新颁发
    let _ = tx.execute("DELETE FROM student_badges", []);
    if let Some(rows) = req.get("student_badges").and_then(|v| v.as_array()) {
        for row in rows {
            let _ = insert_json_row(&tx, "student_badges", row, false);
        }
    }
    // 毕业记录：旧备份没有该表数据时清空，提交后由 legacy_graduations 依据毕业徽章重建
    let _ = tx.execute("DELETE FROM graduations", []);
    if let Some(rows) = req.get("graduations").and_then(|v| v.as_array()) {
        for row in rows {
            let _ = insert_json_row(&tx, "graduations", row, false);
        }
    }
    tx.commit().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    // 备份可能来自旧版本（无 classes / 无 class_id）：补建默认班级并校验当前班级有效
    let cls_count: i64 = conn.query_row("SELECT COUNT(*) FROM classes", [], |r| r.get(0)).unwrap_or(0);
    if cls_count == 0 {
        let nm = get_setting(&conn, "class_name", "班级积分");
        let _ = conn.execute("INSERT INTO classes (id,name) VALUES (1,?1)", params![nm]);
        set_setting(&conn, "current_class_id", "1");
    }
    let cur_raw = get_setting(&conn, "current_class_id", "");
    let cur_valid = cur_raw
        .parse::<i64>()
        .ok()
        .map(|id| conn.query_row("SELECT COUNT(*) FROM classes WHERE id=?1", params![id], |r| r.get::<_, i64>(0)).unwrap_or(0) > 0)
        .unwrap_or(false);
    if !cur_valid {
        let first: i64 = conn.query_row("SELECT COALESCE(MIN(id),1) FROM classes", [], |r| r.get(0)).unwrap_or(1);
        set_setting(&conn, "current_class_id", &first.to_string());
    }
    let cname = class_name_of(&conn, current_class_id(&conn));
    set_setting(&conn, "class_name", &cname);
    // 旧备份（无学期表/无学期字段/无累计积分）：补齐学期并回填归属
    backfill_semesters(&conn);
    badges::sync_all(&conn);
    Ok(Json(serde_json::json!({ "ok": true, "counts": counts })))
}

// ---------- Gitee 远程升级 ----------
#[derive(Deserialize)]
struct UpgradeCheckQuery {
    force: Option<u8>,
}

/// 查询 Gitee 最新 Release（只读，允许局域网页面访问）
async fn api_upgrade_check(Query(q): Query<UpgradeCheckQuery>) -> Json<upgrade::UpgradeInfo> {
    let force = q.force.unwrap_or(0) == 1;
    let info = tokio::task::spawn_blocking(move || upgrade::check_upgrade(force))
        .await
        .unwrap_or_else(|_| upgrade::UpgradeInfo::err("检查更新任务失败"));
    Json(info)
}

/// 下载 Gitee 最新单文件安装包并启动静默升级（需管理员登录）
async fn api_upgrade_install() -> impl IntoResponse {
    let info = tokio::task::spawn_blocking(|| upgrade::check_upgrade(true))
        .await
        .unwrap_or_else(|_| upgrade::UpgradeInfo::err("检查更新任务失败"));
    if !info.ok {
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"ok": false, "message": info.error})),
        );
    }
    if !info.need_update {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "message": format!("当前 v{} 已是最新版本，无需升级", upgrade::APP_VERSION),
                "latest": info.latest
            })),
        );
    }
    match tokio::task::spawn_blocking(move || upgrade::start_upgrade(&info)).await {
        Ok(Ok(msg)) => (StatusCode::OK, Json(serde_json::json!({"ok": true, "message": msg}))),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"ok": false, "message": e})),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"ok": false, "message": format!("升级任务异常: {}", e)})),
        ),
    }
}

async fn api_students(State(state): State<AppState>) -> Json<Vec<Student>> {
    let conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    Json(query_students(&conn, cid))
}

/// 单名学生（不限班级；手机端编辑页使用）
async fn api_student_by_id(Path(id): Path<i64>, State(state): State<AppState>) -> Result<Json<Student>, StatusCode> {
    let conn = state.db.lock().unwrap();
    student_by_id(&conn, id).map(Json).ok_or(StatusCode::NOT_FOUND)
}

// ---------- 多班级管理 ----------
fn get_setting(conn: &Connection, key: &str, default: &str) -> String {
    conn.query_row(
        "SELECT value FROM settings WHERE key=?1",
        params![key],
        |r| r.get(0),
    )
    .unwrap_or_else(|_| default.to_string())
}

fn set_setting(conn: &Connection, key: &str, value: &str) {
    let _ = conn.execute(
        "INSERT INTO settings (key,value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    );
}

/// 当前班级 id（无效时回退到编号最小的班级）
fn current_class_id(conn: &Connection) -> i64 {
    if let Ok(id) = get_setting(conn, "current_class_id", "").parse::<i64>() {
        let ok: i64 = conn
            .query_row("SELECT COUNT(*) FROM classes WHERE id=?1", params![id], |r| r.get(0))
            .unwrap_or(0);
        if ok > 0 {
            return id;
        }
    }
    conn.query_row("SELECT COALESCE(MIN(id),1) FROM classes", [], |r| r.get(0))
        .unwrap_or(1)
}

fn class_name_of(conn: &Connection, id: i64) -> String {
    conn.query_row("SELECT name FROM classes WHERE id=?1", params![id], |r| r.get::<_, String>(0))
        .unwrap_or_else(|_| "班级积分".to_string())
}

fn settings_resp(conn: &Connection) -> SettingsResp {
    let cid = current_class_id(conn);
    SettingsResp {
        class_name: class_name_of(conn, cid),
        level_thresholds: level_thresholds(conn).to_vec(),
        default_thresholds: DEFAULT_LEVEL_THRESHOLDS.to_vec(),
        auto_lock_minutes: get_setting(conn, "auto_lock_minutes", "0")
            .parse::<i32>()
            .unwrap_or(0)
            .clamp(0, 240),
        semester_name: semester_name_of(conn, cid),
    }
}

/// 学期列表与统计（当前学期实时统计；历史学期用归档时的快照统计）
async fn api_semesters(State(state): State<AppState>) -> Json<serde_json::Value> {
    let conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    let cur = current_semester_id(&conn, cid);
    let stu_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM students WHERE class_id=?1", params![cid], |r| r.get(0))
        .unwrap_or(0);
    let mut list: Vec<serde_json::Value> = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, name, started_at, ended_at, stat_students, stat_plus, stat_minus, stat_logs, carry_points
         FROM semesters WHERE class_id=?1 ORDER BY id DESC",
    ) {
        if let Ok(rows) = stmt.query_map(params![cid], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
            ))
        }) {
            for (id, name, started_at, ended_at, st_students, st_plus, st_minus, st_logs, carry_points) in rows.flatten() {
                let is_current = id == cur;
                let (students, plus, minus, log_count) = if is_current {
                    let (logs, p, m): (i64, i64, i64) = conn
                        .query_row(
                            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN l.delta>0 THEN l.delta ELSE 0 END),0),
                                    COALESCE(SUM(CASE WHEN l.delta<0 THEN l.delta ELSE 0 END),0)
                             FROM point_logs l JOIN students s ON s.id=l.student_id
                             WHERE s.class_id=?1 AND l.semester_id=?2 AND l.undone=0",
                            params![cid, id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .unwrap_or((0, 0, 0));
                    (stu_count, p, m, logs)
                } else {
                    (st_students, st_plus, st_minus, st_logs)
                };
                list.push(serde_json::json!({
                    "id": id,
                    "name": name,
                    "started_at": started_at,
                    "ended_at": ended_at,
                    "is_current": is_current,
                    "carry_points": carry_points != 0,
                    "students": students,
                    "log_count": log_count,
                    "plus": plus,
                    "minus": minus,
                    "net": plus + minus,
                }));
            }
        }
    }
    let current_obj = list.iter().find(|x| x["is_current"] == serde_json::Value::Bool(true)).cloned()
        .unwrap_or(serde_json::json!({ "id": cur, "name": semester_name_of(&conn, cid), "is_current": true }));
    Json(serde_json::json!({ "current": current_obj, "list": list }))
}

/// 开启新学期：
/// - 归档上一学期（结束时间 + 加分/扣分/记录数/人数快照）
/// - 积分处理：默认**保留积分继续累计**（同一学年两个学期不清零）；可选清零本学期积分重新起跑
/// - 徽章、毕业记录、毕业次数、历史记录始终保留
/// - 可选：可用积分（兑换余额）清零；宠物等级归零重养（开启新一轮宠物周期）
async fn api_open_semester(
    State(state): State<AppState>,
    Json(req): Json<SemesterCreateReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name: String = req.name.trim().chars().take(30).collect();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    let old = current_semester_id(&conn, cid);
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    // 重养宠物前先结算已满级的毕业记录，避免上一轮毕业丢失
    badges::sync_all(&conn);
    let tx = conn.transaction().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if old > 0 {
        let (logs, plus, minus): (i64, i64, i64) = tx
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(CASE WHEN l.delta>0 THEN l.delta ELSE 0 END),0),
                        COALESCE(SUM(CASE WHEN l.delta<0 THEN l.delta ELSE 0 END),0)
                 FROM point_logs l JOIN students s ON s.id=l.student_id
                 WHERE s.class_id=?1 AND l.semester_id=?2 AND l.undone=0",
                params![cid, old],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap_or((0, 0, 0));
        let students: i64 = tx
            .query_row("SELECT COUNT(*) FROM students WHERE class_id=?1", params![cid], |r| r.get(0))
            .unwrap_or(0);
        tx.execute(
            "UPDATE semesters SET ended_at=?1, stat_students=?2, stat_plus=?3, stat_minus=?4, stat_logs=?5 WHERE id=?6",
            params![now, students, plus, minus, logs, old],
        )
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    // 积分 / 可用积分 / 宠物周期 的组合处理（单条 UPDATE 的右值均取更新前的旧值）：
    // reset_points=0（默认）：积分保留继续累计；此时若重养宠物，新一轮起点设为当前积分（从 Lv.1 开始）
    // reset_points=1：积分清零；保留宠物时把起点同步下移（保持本轮进度），重养宠物时起点归零并开启新周期
    let clear_pts: i32 = if req.reset_points { 1 } else { 0 };
    let reset_pet: i32 = if req.reset_pet_level { 1 } else { 0 };
    let clear_avail: i32 = if req.reset_available { 1 } else { 0 };
    tx.execute(
        "UPDATE students SET
            pet_start_points = CASE
                WHEN ?1=1 AND ?2=1 THEN 0
                WHEN ?1=1 AND ?2=0 THEN pet_start_points - points
                WHEN ?1=0 AND ?2=1 THEN points
                ELSE pet_start_points
            END,
            pet_cycle = CASE WHEN ?2=1 THEN pet_cycle + 1 ELSE pet_cycle END,
            available_points = CASE WHEN ?3=1 THEN 0 ELSE available_points END,
            points = CASE WHEN ?1=1 THEN 0 ELSE points END
         WHERE class_id=?4",
        params![clear_pts, reset_pet, clear_avail, cid],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let carry: i32 = if req.reset_points { 0 } else { 1 };
    tx.execute(
        "INSERT INTO semesters (class_id, name, started_at, carry_points) VALUES (?1,?2,?3,?4)",
        params![cid, name, now, carry],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let new_id = tx.last_insert_rowid();
    tx.commit().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    log_line(&format!(
        "开启新学期「{}」（{}）：积分{}；可用积分{}；宠物等级{}；徽章/毕业记录/历史记录保留",
        name,
        class_name_of(&conn, cid),
        if req.reset_points { "清零重新起跑" } else { "保留继续累计" },
        if req.reset_available { "清零" } else { "保留" },
        if req.reset_pet_level { "归零重新养" } else { "保留当前等级" }
    ));
    Ok(Json(serde_json::json!({
        "ok": true, "id": new_id, "name": name, "previous_id": old,
        "carry_points": carry != 0
    })))
}

/// 重命名学期
async fn api_rename_semester(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(req): Json<SemesterRenameReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name: String = req.name.trim().chars().take(30).collect();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    let ok: i64 = conn
        .query_row("SELECT COUNT(*) FROM semesters WHERE id=?1", params![id], |r| r.get(0))
        .unwrap_or(0);
    if ok == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    conn.execute("UPDATE semesters SET name=?1 WHERE id=?2", params![name, id])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "ok": true, "name": name })))
}

/// 班级列表（含人数与当前班级）
async fn api_classes(State(state): State<AppState>) -> Json<serde_json::Value> {
    let conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    let mut stmt = conn
        .prepare(
            "SELECT c.id, c.name, (SELECT COUNT(*) FROM students s WHERE s.class_id=c.id)
             FROM classes c ORDER BY c.id",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "student_count": r.get::<_, i64>(2)?,
            }))
        })
        .unwrap();
    let classes: Vec<serde_json::Value> = rows.filter_map(|r| r.ok()).collect();
    Json(serde_json::json!({ "classes": classes, "current_id": cid }))
}

async fn api_add_class(
    State(state): State<AppState>,
    Json(req): Json<ClassReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name: String = req.name.trim().chars().take(30).collect();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    let dup: i64 = conn
        .query_row("SELECT COUNT(*) FROM classes WHERE name=?1", params![name], |r| r.get(0))
        .unwrap_or(0);
    if dup > 0 {
        return Err(StatusCode::BAD_REQUEST);
    }
    conn.execute("INSERT INTO classes (name) VALUES (?1)", params![name])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let id = conn.last_insert_rowid();
    // 新班级自动建立第一个学期
    let _ = conn.execute(
        "INSERT INTO semesters (class_id, name, started_at) VALUES (?1,?2,datetime('now','localtime'))",
        params![id, default_semester_name()],
    );
    log_line(&format!("新建班级「{}」(id={})", name, id));
    Ok(Json(serde_json::json!({ "ok": true, "id": id, "name": name })))
}

async fn api_switch_class(
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let conn = state.db.lock().unwrap();
    let ok: i64 = conn
        .query_row("SELECT COUNT(*) FROM classes WHERE id=?1", params![id], |r| r.get(0))
        .unwrap_or(0);
    if ok == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    set_setting(&conn, "current_class_id", &id.to_string());
    let name = class_name_of(&conn, id);
    set_setting(&conn, "class_name", &name);
    log_line(&format!("切换当前班级为「{}」(id={})", name, id));
    Ok(Json(serde_json::json!({ "ok": true, "current_id": id, "name": name })))
}

async fn api_rename_class(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(req): Json<ClassReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name: String = req.name.trim().chars().take(30).collect();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    let exists: i64 = conn
        .query_row("SELECT COUNT(*) FROM classes WHERE id=?1", params![id], |r| r.get(0))
        .unwrap_or(0);
    if exists == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    let dup: i64 = conn
        .query_row("SELECT COUNT(*) FROM classes WHERE name=?1 AND id<>?2", params![name, id], |r| r.get(0))
        .unwrap_or(0);
    if dup > 0 {
        return Err(StatusCode::BAD_REQUEST);
    }
    conn.execute("UPDATE classes SET name=?1 WHERE id=?2", params![name, id])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if current_class_id(&conn) == id {
        set_setting(&conn, "class_name", &name);
    }
    Ok(Json(serde_json::json!({ "ok": true, "name": name })))
}

/// 删除班级：至少保留一个班级；班内有学生时把整班快照（名单、积分记录、兑换、徽章、毕业记录）存入回收站，可一键恢复
async fn api_delete_class(Path(id): Path<i64>, State(state): State<AppState>) -> Result<Json<serde_json::Value>, StatusCode> {
    let conn = state.db.lock().unwrap();
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM classes", [], |r| r.get(0)).unwrap_or(0);
    if total <= 1 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let cls: Option<(String, String)> = conn
        .query_row(
            "SELECT name, COALESCE(created_at,'') FROM classes WHERE id=?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((name, created_at)) = cls else {
        return Err(StatusCode::NOT_FOUND);
    };
    let students: Vec<serde_json::Value> = dump_table(&conn, "students")
        .into_iter()
        .filter(|s| s["class_id"].as_i64().unwrap_or(1) == id)
        .collect();
    let sid_set: HashSet<i64> = students.iter().filter_map(|s| s["id"].as_i64()).collect();
    let filter_sid = |rows: Vec<serde_json::Value>| -> Vec<serde_json::Value> {
        rows.into_iter()
            .filter(|r| r["student_id"].as_i64().map(|s| sid_set.contains(&s)).unwrap_or(false))
            .collect()
    };
    let logs = filter_sid(dump_table(&conn, "point_logs"));
    let reds = filter_sid(dump_table(&conn, "redemptions"));
    let badges = filter_sid(dump_table(&conn, "student_badges"));
    let grads = filter_sid(dump_table(&conn, "graduations"));
    let sems: Vec<serde_json::Value> = dump_table(&conn, "semesters")
        .into_iter()
        .filter(|x| x["class_id"].as_i64() == Some(id))
        .collect();
    let payload = serde_json::json!({
        "class": { "id": id, "name": name, "created_at": created_at },
        "student_count": students.len(),
        "students": students,
        "point_logs": logs,
        "redemptions": reds,
        "student_badges": badges,
        "graduations": grads,
        "semesters": sems,
    })
    .to_string();
    let label = format!("{}（{} 名学生）", name, students.len());
    archive_deleted(&conn, "class", id, &label, &payload);

    let tx = conn.unchecked_transaction().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    for sql in [
        "DELETE FROM point_logs WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
        "DELETE FROM redemptions WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
        "DELETE FROM student_badges WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
        "DELETE FROM graduations WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
        "DELETE FROM students WHERE class_id=?1",
    ] {
        tx.execute(sql, params![id]).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    tx.execute("DELETE FROM classes WHERE id=?1", params![id])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.commit().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if current_class_id(&conn) == id {
        let first: i64 = conn.query_row("SELECT COALESCE(MIN(id),1) FROM classes", [], |r| r.get(0)).unwrap_or(1);
        set_setting(&conn, "current_class_id", &first.to_string());
        set_setting(&conn, "class_name", &class_name_of(&conn, first));
    }
    log_line(&format!("删除班级「{}」(id={})，{} 名学生已存入回收站", name, id, sid_set.len()));
    Ok(Json(serde_json::json!({ "ok": true, "archived_students": sid_set.len() })))
}

async fn api_get_settings(State(state): State<AppState>) -> Json<SettingsResp> {
    let conn = state.db.lock().unwrap();
    Json(settings_resp(&conn))
}

#[derive(Deserialize)]
struct LevelThresholdsReq {
    thresholds: Vec<i32>,
}

/// 修改成长阶段阈值：必须 8 个、Lv.1 为 0、严格递增
async fn api_set_level_thresholds(
    State(state): State<AppState>,
    Json(req): Json<LevelThresholdsReq>,
) -> Result<Json<SettingsResp>, StatusCode> {
    if req.thresholds.len() != 8 || req.thresholds[0] != 0 {
        return Err(StatusCode::BAD_REQUEST);
    }
    for i in 1..8 {
        if req.thresholds[i] <= req.thresholds[i - 1] || req.thresholds[i] > 1_000_000 {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    let raw = req.thresholds.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",");
    let conn = state.db.lock().unwrap();
    set_setting(&conn, "level_thresholds", &raw);
    badges::sync_all(&conn);
    Ok(Json(settings_resp(&conn)))
}

/// 自动锁屏：无操作 N 分钟后自动锁屏（0 表示关闭，仅手动锁屏）
async fn api_set_auto_lock(
    State(state): State<AppState>,
    Json(req): Json<AutoLockReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if req.minutes < 0 || req.minutes > 240 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    set_setting(&conn, "auto_lock_minutes", &req.minutes.to_string());
    log_line(&format!(
        "自动锁屏设置：{}",
        if req.minutes == 0 { "关闭".to_string() } else { format!("{} 分钟无操作自动锁屏", req.minutes) }
    ));
    Ok(Json(serde_json::json!({ "ok": true, "auto_lock_minutes": req.minutes })))
}

/// 修改当前班级名称
async fn api_set_class_name(
    State(state): State<AppState>,
    Json(req): Json<ClassNameReq>,
) -> Result<Json<SettingsResp>, StatusCode> {
    let name: String = req.class_name.trim().chars().take(30).collect();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    let dup: i64 = conn
        .query_row("SELECT COUNT(*) FROM classes WHERE name=?1 AND id<>?2", params![name, cid], |r| r.get(0))
        .unwrap_or(0);
    if dup > 0 {
        return Err(StatusCode::BAD_REQUEST);
    }
    conn.execute("UPDATE classes SET name=?1 WHERE id=?2", params![name, cid])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    set_setting(&conn, "class_name", &name);
    Ok(Json(settings_resp(&conn)))
}

// ---------- 学生增删改 ----------
async fn api_add_student(
    State(state): State<AppState>,
    Json(req): Json<StudentReq>,
) -> Result<Json<Vec<Student>>, StatusCode> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    conn.execute(
        "INSERT INTO students (name, student_no, group_name, avatar_url, pet_type, class_id)
         VALUES (?1,?2,?3,'/static/avatars/default.png','cat',?4)",
        params![
            name,
            req.student_no.unwrap_or_default().trim(),
            req.group_name.unwrap_or_else(|| "未分组".into()).trim(),
            cid
        ],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(query_students(&conn, cid)))
}

async fn api_update_student(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(req): Json<StudentReq>,
) -> Result<Json<Vec<Student>>, StatusCode> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    conn.execute(
        "UPDATE students SET name=?1, student_no=?2, group_name=?3 WHERE id=?4",
        params![
            name,
            req.student_no.unwrap_or_default().trim(),
            req.group_name.unwrap_or_else(|| "未分组".into()).trim(),
            id
        ],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let cid = current_class_id(&conn);
    Ok(Json(query_students(&conn, cid)))
}

/// 删除单个学生：先完整存入回收站（学生 + 积分记录 + 兑换记录 + 毕业记录），再清理关联表
fn delete_student_inner(conn: &mut Connection, id: i64) -> Result<(), StatusCode> {
    if let Some(stu) = dump_table(conn, "students").into_iter().find(|v| v["id"].as_i64() == Some(id)) {
        let sid = stu["id"].as_i64().unwrap_or(id);
        let logs: Vec<serde_json::Value> = dump_table(conn, "point_logs")
            .into_iter().filter(|v| v["student_id"].as_i64() == Some(sid)).collect();
        let reds: Vec<serde_json::Value> = dump_table(conn, "redemptions")
            .into_iter().filter(|v| v["student_id"].as_i64() == Some(sid)).collect();
        let grads: Vec<serde_json::Value> = dump_table(conn, "graduations")
            .into_iter().filter(|v| v["student_id"].as_i64() == Some(sid)).collect();
        let name = stu["name"].as_str().unwrap_or("").to_string();
        let payload = serde_json::json!({"id": sid, "name": name, "student": stu, "point_logs": logs, "redemptions": reds, "graduations": grads}).to_string();
        archive_deleted(conn, "student", sid, &name, &payload);
    }
    let tx = conn.transaction().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.execute("DELETE FROM point_logs WHERE student_id=?1", params![id])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.execute("DELETE FROM redemptions WHERE student_id=?1", params![id])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.execute("DELETE FROM student_badges WHERE student_id=?1", params![id]).ok();
    tx.execute("DELETE FROM graduations WHERE student_id=?1", params![id]).ok();
    tx.execute("DELETE FROM students WHERE id=?1", params![id])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.commit().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(())
}

async fn api_delete_student(
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<Vec<Student>>, StatusCode> {
    let mut conn = state.db.lock().unwrap();
    delete_student_inner(&mut conn, id)?;
    let cid = current_class_id(&conn);
    Ok(Json(query_students(&conn, cid)))
}

#[derive(Deserialize)]
struct BatchStudentsReq {
    ids: Vec<i64>,
    action: String,
    value: Option<String>,
}

/// 名单批量操作：批量改分组 / 批量换宠物 / 批量删除（进回收站）
async fn api_batch_students(
    State(state): State<AppState>,
    Json(req): Json<BatchStudentsReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if req.ids.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut conn = state.db.lock().unwrap();
    let mut n = 0usize;
    match req.action.as_str() {
        "group" => {
            let val = req.value.unwrap_or_default();
            let g = if val.trim().is_empty() { "未分组" } else { val.trim() };
            for id in &req.ids {
                if conn.execute("UPDATE students SET group_name=?1 WHERE id=?2", params![g, id]).is_ok() {
                    n += 1;
                }
            }
        }
        "pet" => {
            let t = req.value.unwrap_or_default();
            if !pets::exists(&t) {
                return Err(StatusCode::BAD_REQUEST);
            }
            for id in &req.ids {
                if conn.execute("UPDATE students SET pet_type=?1 WHERE id=?2", params![t, id]).is_ok() {
                    n += 1;
                }
            }
        }
        "delete" => {
            for id in &req.ids {
                if delete_student_inner(&mut conn, *id).is_ok() {
                    n += 1;
                }
            }
        }
        _ => return Err(StatusCode::BAD_REQUEST),
    }
    Ok(Json(serde_json::json!({ "ok": true, "count": n })))
}

/// 粘贴批量导入：支持 CSV（逗号）或 TSV（Excel 复制的 Tab），每行"姓名,学号,分组"。
/// 学号/分组可省略（"姓名" 或 "姓名,学号"）。表头行自动跳过。
async fn api_import_students(
    State(state): State<AppState>,
    Json(req): Json<ImportReq>,
) -> Result<Json<Vec<Student>>, StatusCode> {
    // 先把所有行解析出来
    let mut parsed: Vec<(String, String, String)> = Vec::new();
    for raw in req.text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        // 同时支持 Tab 和英文/中文逗号分隔
        let parts: Vec<&str> = line
            .split(|c| c == '\t' || c == ',' || c == '，')
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.is_empty() {
            continue;
        }
        let name = parts[0];
        // 跳过表头
        if name == "姓名" || name.eq_ignore_ascii_case("name") {
            continue;
        }
        let no = parts.get(1).copied().unwrap_or("");
        let group = parts.get(2).copied().unwrap_or("未分组");
        parsed.push((
            name.to_string(),
            no.to_string(),
            if group.is_empty() { "未分组".to_string() } else { group.to_string() },
        ));
    }

    let mut conn = state.db.lock().unwrap();
    let replace = req.replace.unwrap_or(false);
    let cid = current_class_id(&conn);
    if replace {
        // 覆盖模式：只处理当前班级；先把本班名单与记录存入回收站（含徽章与毕业记录），再清空本班
        let sids: Vec<i64> = dump_table(&conn, "students")
            .into_iter()
            .filter(|v| v["class_id"].as_i64() == Some(cid))
            .filter_map(|v| v["id"].as_i64())
            .collect();
        let sid_set: HashSet<i64> = sids.iter().copied().collect();
        let students: Vec<serde_json::Value> = dump_table(&conn, "students")
            .into_iter()
            .filter(|v| v["class_id"].as_i64() == Some(cid))
            .collect();
        let filter_sid = |table: &str| -> Vec<serde_json::Value> {
            dump_table(&conn, table)
                .into_iter()
                .filter(|v| v["student_id"].as_i64().map(|s| sid_set.contains(&s)).unwrap_or(false))
                .collect()
        };
        let logs = filter_sid("point_logs");
        let reds = filter_sid("redemptions");
        let badges_rows = filter_sid("student_badges");
        let grads = filter_sid("graduations");
        if !students.is_empty() || !logs.is_empty() || !reds.is_empty() {
            let label = format!(
                "覆盖前名单快照（{} · {} 名学生）",
                class_name_of(&conn, cid),
                students.len()
            );
            let payload = serde_json::json!({
                "class_id": cid,
                "students": students,
                "point_logs": logs,
                "redemptions": reds,
                "student_badges": badges_rows,
                "graduations": grads
            })
            .to_string();
            archive_deleted(&conn, "snapshot", 0, &label, &payload);
        }
    }
    let tx = conn.transaction().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if replace {
        for sql in [
            "DELETE FROM point_logs WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
            "DELETE FROM redemptions WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
            "DELETE FROM student_badges WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
            "DELETE FROM graduations WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
            "DELETE FROM students WHERE class_id=?1",
        ] {
            tx.execute(sql, params![cid]).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
    }
    for (name, no, group) in &parsed {
        tx.execute(
            "INSERT INTO students (name, student_no, group_name, avatar_url, pet_type, class_id)
             VALUES (?1,?2,?3,'/static/avatars/default.png','cat',?4)",
            params![name, no, group, cid],
        )
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    tx.commit().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    badges::sync_all(&conn);
    Ok(Json(query_students(&conn, cid)))
}

async fn api_add_points(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(req): Json<AddPointsReq>,
) -> Result<Json<Student>, StatusCode> {
    let conn = state.db.lock().unwrap();
    let rule_name = req.rule_name.unwrap_or_else(|| "手动调整".to_string());
    let note = req.note.unwrap_or_default();
    let operator = req.operator.unwrap_or_default();
    let sem = semester_for_student(&conn, id);
    conn.execute(
        "INSERT INTO point_logs (student_id, rule_name, delta, note, operator, semester_id) VALUES (?1,?2,?3,?4,?5,?6)",
        params![id, rule_name, req.delta, note, operator, sem],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    conn.execute(
        "UPDATE students SET points = points + ?1, available_points = available_points + ?1, total_points = total_points + ?1 WHERE id = ?2",
        params![req.delta, id],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    badges::sync_student(&conn, id);
    let s = student_by_id(&conn, id).ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(s))
}

async fn api_batch_add(
    State(state): State<AppState>,
    Json(req): Json<BatchReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let conn = state.db.lock().unwrap();
    let rule_name = req.rule_name.unwrap_or_else(|| "批量调整".to_string());
    let note = req.note.unwrap_or_default();
    let operator = req.operator.unwrap_or_default();
    for id in &req.student_ids {
        let sem = semester_for_student(&conn, *id);
        conn.execute(
            "INSERT INTO point_logs (student_id, rule_name, delta, note, operator, semester_id) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, rule_name, req.delta, note, operator, sem],
        )
        .ok();
        conn.execute(
            "UPDATE students SET points = points + ?1, available_points = available_points + ?1, total_points = total_points + ?1 WHERE id = ?2",
            params![req.delta, id],
        )
        .ok();
    }
    badges::sync_all(&conn);
    Ok(Json(serde_json::json!({ "ok": true, "count": req.student_ids.len() })))
}

async fn api_rules(State(state): State<AppState>) -> Json<Vec<PointRule>> {
    let conn = state.db.lock().unwrap();
    let mut stmt = conn
        .prepare("SELECT id,name,delta,category FROM point_rules ORDER BY id")
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok(PointRule {
                id: r.get(0)?,
                name: r.get(1)?,
                delta: r.get(2)?,
                category: r.get(3)?,
            })
        })
        .unwrap();
    Json(rows.filter_map(|r| r.ok()).collect())
}

async fn api_add_rule(
    State(state): State<AppState>,
    Json(req): Json<RuleReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let conn = state.db.lock().unwrap();
    conn.execute(
        "INSERT INTO point_rules (name, delta, category) VALUES (?1,?2,?3)",
        params![req.name, req.delta, req.category.unwrap_or_else(|| "课堂".into())],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// 将被删除的规则/奖品完整存入回收站，便于一键恢复
fn archive_deleted(
    conn: &rusqlite::Connection,
    kind: &str,
    item_id: i64,
    name: &str,
    payload: &str,
) {
    let _ = conn.execute(
        "INSERT INTO deleted_items (kind,item_id,name,payload) VALUES (?1,?2,?3,?4)",
        params![kind, item_id, name, payload],
    );
}

async fn api_delete_rule(Path(id): Path<i64>, State(state): State<AppState>) -> StatusCode {
    let conn = state.db.lock().unwrap();
    let row: Option<(String, i32, String)> = conn
        .query_row("SELECT name,delta,category FROM point_rules WHERE id=?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .ok();
    if let Some((name, delta, category)) = row {
        let payload = serde_json::json!({"id": id, "name": name, "delta": delta, "category": category}).to_string();
        archive_deleted(&conn, "rule", id, &name, &payload);
        conn.execute("DELETE FROM point_rules WHERE id=?1", params![id]).ok();
    }
    StatusCode::OK
}

/// 预设规则库目录（供管理后台弹窗展示与勾选）
async fn api_rule_presets() -> Json<serde_json::Value> {
    Json(rules_presets::catalog_json())
}

#[derive(Deserialize)]
struct PresetImportReq {
    #[serde(default)]
    categories: Vec<String>,
}

/// 按分类导入预设规则：已存在同名规则自动跳过，可重复调用
async fn api_import_rule_presets(
    State(state): State<AppState>,
    Json(req): Json<PresetImportReq>,
) -> Json<serde_json::Value> {
    let conn = state.db.lock().unwrap();
    let filter = if req.categories.is_empty() {
        None
    } else {
        Some(req.categories.as_slice())
    };
    let (added, skipped, unknown) = rules_presets::import_missing(&conn, filter, false);
    log_line(&format!(
        "导入预设规则：新增 {} 条，跳过已存在 {} 条{}",
        added,
        skipped,
        if unknown.is_empty() {
            String::new()
        } else {
            format!("，未知分类：{}", unknown.join("、"))
        }
    ));
    Json(serde_json::json!({
        "ok": true,
        "added": added,
        "skipped": skipped,
        "unknown": unknown,
        "total": rules_presets::PRESET_RULES.len()
    }))
}

async fn api_deleted_items(State(state): State<AppState>) -> Json<Vec<serde_json::Value>> {
    let conn = state.db.lock().unwrap();
    let mut stmt = conn
        .prepare("SELECT id,kind,item_id,name,payload,deleted_at FROM deleted_items WHERE restored=0 ORDER BY id DESC LIMIT 100")
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?,
                "kind": r.get::<_, String>(1)?,
                "item_id": r.get::<_, i64>(2)?,
                "name": r.get::<_, String>(3)?,
                "payload": r.get::<_, String>(4)?,
                "deleted_at": r.get::<_, String>(5)?
            }))
        })
        .unwrap();
    Json(rows.filter_map(|r| r.ok()).collect())
}

async fn api_restore_deleted_item(
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let conn = state.db.lock().unwrap();
    let row: Option<(String, String)> = conn
        .query_row("SELECT kind,payload FROM deleted_items WHERE id=?1 AND restored=0", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .ok();
    let (kind, payload) = row.ok_or(StatusCode::NOT_FOUND)?;
    let v: serde_json::Value = serde_json::from_str(&payload).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let ok: Result<usize, rusqlite::Error> = (|| {
    if kind == "rule" {
        let name = v["name"].as_str().unwrap_or("").to_string();
        let delta = v["delta"].as_i64().unwrap_or(1) as i32;
        let category = v["category"].as_str().unwrap_or("课堂").to_string();
        let orig_id = v["id"].as_i64().unwrap_or(0);
        conn.execute(
            "INSERT INTO point_rules (id,name,delta,category) VALUES (?1,?2,?3,?4)",
            params![orig_id, name, delta, category],
        )
        .or_else(|_| conn.execute("INSERT INTO point_rules (name,delta,category) VALUES (?1,?2,?3)", params![name, delta, category]))
    } else if kind == "reward" {
        let name = v["name"].as_str().unwrap_or("").to_string();
        let cost = v["cost"].as_i64().unwrap_or(0) as i32;
        let stock = v["stock"].as_i64().unwrap_or(-1) as i32;
        let valid_days = v["valid_days"].as_i64().unwrap_or(7) as i32;
        let icon = v["icon"].as_str().filter(|s| !s.is_empty()).unwrap_or("🎁").to_string();
        let desc = v["description"]
            .as_str()
            .or_else(|| v["desc"].as_str())
            .unwrap_or("")
            .to_string();
        let orig_id = v["id"].as_i64().unwrap_or(0);
        conn.execute(
            "INSERT INTO rewards (id,name,cost,stock,valid_days,icon,description) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![orig_id, name, cost, stock, valid_days, icon, desc],
        )
        .or_else(|_| {
            conn.execute(
                "INSERT INTO rewards (name,cost,stock,valid_days,icon,description) VALUES (?1,?2,?3,?4,?5,?6)",
                params![name, cost, stock, valid_days, icon, desc],
            )
        })
    } else if kind == "student" {
        let stu = v["student"].as_object().ok_or(rusqlite::Error::InvalidQuery)?;
        let stu_val = serde_json::Value::Object(stu.clone());
        let orig_id = v["id"].as_i64().unwrap_or(0);
        let occupied: i64 = conn
            .query_row("SELECT COUNT(*) FROM students WHERE id=?1", params![orig_id], |r| r.get(0))
            .unwrap_or(0);
        let target_id = if occupied == 0 {
            insert_json_row(&conn, "students", &stu_val, false)?;
            orig_id
        } else {
            insert_json_row(&conn, "students", &stu_val, true)?;
            conn.last_insert_rowid()
        };
        for tbl in ["point_logs", "redemptions", "graduations"] {
            if let Some(arr) = v[tbl].as_array() {
                for item in arr {
                    let mut obj = item.as_object().ok_or(rusqlite::Error::InvalidQuery)?.clone();
                    obj.insert("student_id".into(), serde_json::Value::from(target_id));
                    insert_json_row(&conn, tbl, &serde_json::Value::Object(obj), true).ok();
                }
            }
        }
        Ok(0)
    } else if kind == "class" {
        // 恢复被删除的班级：重建班级并逐名学生恢复（尽量保留原 id，冲突则换新 id）
        let cls = v["class"].as_object().ok_or(rusqlite::Error::InvalidQuery)?;
        let orig_id = cls.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
        let base_name = cls.get("name").and_then(|x| x.as_str()).unwrap_or("恢复的班级").to_string();
        let created_at = cls.get("created_at").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let mut target_id = 0i64;
        if orig_id > 0 {
            let r = if created_at.is_empty() {
                conn.execute("INSERT INTO classes (id,name) VALUES (?1,?2)", params![orig_id, base_name])
            } else {
                conn.execute(
                    "INSERT INTO classes (id,name,created_at) VALUES (?1,?2,?3)",
                    params![orig_id, base_name, created_at],
                )
            };
            if r.is_ok() {
                target_id = orig_id;
            }
        }
        if target_id == 0 {
            let mut name = base_name.clone();
            let mut k = 0;
            loop {
                let dup: i64 = conn
                    .query_row("SELECT COUNT(*) FROM classes WHERE name=?1", params![name], |r| r.get(0))
                    .unwrap_or(0);
                if dup == 0 {
                    break;
                }
                k += 1;
                name = if k == 1 { format!("{}（恢复）", base_name) } else { format!("{}（恢复{}）", base_name, k) };
            }
            let r = if created_at.is_empty() {
                conn.execute("INSERT INTO classes (name) VALUES (?1)", params![name])
            } else {
                conn.execute("INSERT INTO classes (name,created_at) VALUES (?1,?2)", params![name, created_at])
            };
            r?;
            target_id = conn.last_insert_rowid();
        }
        // 恢复该班的学期（尽量沿用原 id，冲突则新 id），并把积分/兑换记录的学期归属映射到新 id
        let mut sem_map: HashMap<i64, i64> = HashMap::new();
        for sem in v["semesters"].as_array().cloned().unwrap_or_default() {
            let Some(so) = sem.as_object() else { continue; };
            let old_sem_id = so.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
            let mut o = so.clone();
            o.insert("class_id".into(), serde_json::Value::from(target_id));
            o.remove("id");
            let new_id = (|| -> rusqlite::Result<i64> {
                if old_sem_id > 0 {
                    let mut with_id = o.clone();
                    with_id.insert("id".into(), serde_json::Value::from(old_sem_id));
                    if insert_json_row(&conn, "semesters", &serde_json::Value::Object(with_id), false).is_ok() {
                        return Ok(old_sem_id);
                    }
                }
                insert_json_row(&conn, "semesters", &serde_json::Value::Object(o), true)?;
                Ok(conn.last_insert_rowid())
            })();
            if let Ok(nid) = new_id {
                if old_sem_id > 0 {
                    sem_map.insert(old_sem_id, nid);
                }
            }
        }
        for s in v["students"].as_array().cloned().unwrap_or_default() {
            let mut obj = s.as_object().ok_or(rusqlite::Error::InvalidQuery)?.clone();
            let old_sid = obj.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
            obj.insert("class_id".into(), serde_json::Value::from(target_id));
            let occupied = old_sid > 0
                && conn
                    .query_row("SELECT COUNT(*) FROM students WHERE id=?1", params![old_sid], |r| r.get::<_, i64>(0))
                    .unwrap_or(0)
                    > 0;
            let new_sid = if old_sid > 0 && !occupied {
                insert_json_row(&conn, "students", &serde_json::Value::Object(obj), false)?;
                old_sid
            } else {
                insert_json_row(&conn, "students", &serde_json::Value::Object(obj), true)?;
                conn.last_insert_rowid()
            };
            for tbl in ["point_logs", "redemptions", "student_badges", "graduations"] {
                for item in v[tbl].as_array().cloned().unwrap_or_default() {
                    if item["student_id"].as_i64() != Some(old_sid) {
                        continue;
                    }
                    let mut o = item.as_object().ok_or(rusqlite::Error::InvalidQuery)?.clone();
                    o.insert("student_id".into(), serde_json::Value::from(new_sid));
                    o.remove("id");
                    if tbl == "point_logs" || tbl == "redemptions" {
                        if let Some(old_sem) = o.get("semester_id").and_then(|x| x.as_i64()) {
                            if let Some(m) = sem_map.get(&old_sem) {
                                o.insert("semester_id".into(), serde_json::Value::from(*m));
                            }
                        }
                    }
                    insert_json_row(&conn, tbl, &serde_json::Value::Object(o), true)?;
                }
            }
        }
        if current_class_id(&conn) == 0 {
            set_setting(&conn, "current_class_id", &target_id.to_string());
            set_setting(&conn, "class_name", &class_name_of(&conn, target_id));
        }
        Ok(0)
    } else if kind == "snapshot" {
        let students = v["students"].as_array().ok_or(rusqlite::Error::InvalidQuery)?;
        let snap_class = v["class_id"]
            .as_i64()
            .or_else(|| students.first().and_then(|s| s["class_id"].as_i64()))
            .unwrap_or_else(|| current_class_id(&conn));
        // 只恢复快照所属班级，不影响其他班级；班内现有数据先清空
        for sql in [
            "DELETE FROM point_logs WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
            "DELETE FROM redemptions WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
            "DELETE FROM student_badges WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
            "DELETE FROM graduations WHERE student_id IN (SELECT id FROM students WHERE class_id=?1)",
            "DELETE FROM students WHERE class_id=?1",
        ] {
            conn.execute(sql, params![snap_class])?;
        }
        for s in students {
            let mut obj = s.as_object().ok_or(rusqlite::Error::InvalidQuery)?.clone();
            obj.entry("class_id").or_insert(serde_json::Value::from(snap_class));
            insert_json_row(&conn, "students", &serde_json::Value::Object(obj), false)?;
        }
        for tbl in ["point_logs", "redemptions", "student_badges", "graduations"] {
            if let Some(arr) = v[tbl].as_array() {
                for item in arr {
                    insert_json_row(&conn, tbl, item, false).ok();
                }
            }
        }
        Ok(0)
    } else {
        Err(rusqlite::Error::InvalidQuery)
    }
    })();
    if ok.is_err() {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    conn.execute("UPDATE deleted_items SET restored=1 WHERE id=?1", params![id])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    // 兼容旧归档（无学期信息 / 无累计积分）：补齐学期归属并修正累计积分
    backfill_semesters(&conn);
    badges::sync_all(&conn);
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// 按条件查询积分变动记录（列表与大屏/后台侧滑抽屉共用；导出 CSV 时 limit 取大值）
fn query_logs(conn: &Connection, q: &HashMap<String, String>) -> Vec<PointLog> {
    let mut sql = String::from(
        "SELECT l.id,l.student_id,s.name,l.rule_name,l.delta,l.note,l.operator,l.created_at,l.undone,l.semester_id
         FROM point_logs l LEFT JOIN students s ON l.student_id=s.id WHERE 1=1",
    );
    let mut args: Vec<String> = Vec::new();
    // 只看当前班级的记录（学生被删除后其记录也一并清理）
    let cid_now = current_class_id(conn);
    sql.push_str(" AND s.class_id = ?");
    args.push(cid_now.to_string());
    // 学期筛选：默认本学期（"all"=全部学期；数字=指定学期 id）
    let sem_q = q.get("semester_id").map(|s| s.trim().to_string()).unwrap_or_default();
    if sem_q != "all" {
        let sem_id: i64 = if sem_q.is_empty() || sem_q == "current" {
            current_semester_id(conn, cid_now)
        } else {
            sem_q.parse::<i64>().unwrap_or(-1)
        };
        sql.push_str(" AND l.semester_id = ?");
        args.push(sem_id.to_string());
    }
    if let Some(sid) = q.get("student_id").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if sid.parse::<i64>().is_ok() {
            sql.push_str(" AND l.student_id = ?");
            args.push(sid.to_string());
        }
    }
    match q.get("kind").map(|s| s.as_str()) {
        Some("plus") => sql.push_str(" AND l.delta > 0"),
        Some("minus") => sql.push_str(" AND l.delta < 0"),
        Some("undone") => sql.push_str(" AND l.undone = 1"),
        _ => {}
    }
    if let Some(kw) = q.get("q").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        sql.push_str(" AND (l.rule_name LIKE ? OR s.name LIKE ? OR l.operator LIKE ? OR l.note LIKE ?)");
        let like = format!("%{}%", kw);
        for _ in 0..4 {
            args.push(like.clone());
        }
    }
    if let Some(from) = q.get("from").map(|s| s.trim()).filter(|s| !s.is_empty() && is_valid_date(s)) {
        sql.push_str(" AND l.created_at >= ?");
        args.push(from.to_string());
    }
    if let Some(to) = q.get("to").map(|s| s.trim()).filter(|s| !s.is_empty() && is_valid_date(s)) {
        sql.push_str(" AND l.created_at <= ?");
        args.push(format!("{} 23:59:59", to));
    }
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(100).clamp(1, 20000);
    sql.push_str(&format!(" ORDER BY l.id DESC LIMIT {}", limit));
    let Ok(mut stmt) = conn.prepare(&sql) else { return vec![]; };
    let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| {
        Ok(PointLog {
            id: r.get(0)?,
            student_id: r.get(1)?,
            student_name: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            rule_name: r.get(3)?,
            delta: r.get(4)?,
            note: r.get(5)?,
            operator: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            created_at: r.get(7)?,
            undone: r.get(8)?,
            semester_id: r.get::<_, Option<i64>>(9)?.unwrap_or(0),
        })
    }) else { return vec![]; };
    rows.filter_map(|r| r.ok()).collect()
}

async fn api_logs(
    Query(q): Query<HashMap<String, String>>,
    State(state): State<AppState>,
) -> Json<Vec<PointLog>> {
    let conn = state.db.lock().unwrap();
    Json(query_logs(&conn, &q))
}

fn csv_cell(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn csv_response(prefix: &str, body: String) -> Response {
    let ts = chrono::Local::now().format("%Y%m%d_%H%M").to_string();
    (
        [
            ("content-type", "text/csv; charset=utf-8".to_string()),
            ("content-disposition", format!("attachment; filename=\"{}_{}.csv\"", prefix, ts)),
        ],
        body.into_bytes(),
    )
        .into_response()
}

/// 导出积分变动记录 CSV（Excel 可直接打开；支持与列表相同的筛选参数）
async fn api_export_logs_csv(
    Query(mut q): Query<HashMap<String, String>>,
    State(state): State<AppState>,
) -> Response {
    q.insert("limit".into(), "20000".into());
    let conn = state.db.lock().unwrap();
    let logs = query_logs(&conn, &q);
    let mut out = String::from("\u{feff}时间,学生,操作人,项目,分值,备注,状态\r\n");
    for l in logs {
        out.push_str(&format!(
            "{},{},{},{},{},{},{}\r\n",
            csv_cell(&l.created_at),
            csv_cell(&l.student_name),
            csv_cell(&l.operator),
            csv_cell(&l.rule_name),
            l.delta,
            csv_cell(&l.note),
            if l.undone == 1 { "已撤销" } else { "有效" }
        ));
    }
    csv_response("jifen_jilu", out)
}

/// 导出学生名单与积分汇总 CSV
async fn api_export_students_csv(State(state): State<AppState>) -> Response {
    let conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    let students = query_students(&conn, cid);
    let badges = badges::for_students(&conn);
    let mut out = String::from("\u{feff}姓名,学号,分组,本学期积分,累计总积分,可用积分,宠物,等级,称号,徽章,是否毕业,毕业次数\r\n");
    for s in students {
        let bs = badges.get(&s.id).cloned().unwrap_or_default();
        let names = bs
            .iter()
            .filter_map(|b| b["name"].as_str().map(|n| n.to_string()))
            .collect::<Vec<_>>()
            .join(" ");
        let graduated = s.grad_count > 0;
        let pet = if s.pet.pet_name.is_empty() {
            pets::name_of(&s.pet.pet_type).to_string()
        } else {
            format!("{}（{}）", s.pet.pet_name, pets::name_of(&s.pet.pet_type))
        };
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{}\r\n",
            csv_cell(&s.name),
            csv_cell(&s.student_no),
            csv_cell(&s.group_name),
            s.points,
            s.total_points,
            s.available_points,
            csv_cell(&pet),
            format!("Lv.{}", s.pet.level),
            csv_cell(&s.rank_title),
            csv_cell(&names),
            if graduated { "是" } else { "否" },
            s.grad_count
        ));
    }
    csv_response("xuesheng_mingdan", out)
}

/// 荣誉榜：学生徽章、等级与毕业状态
async fn api_honor(State(state): State<AppState>) -> Json<serde_json::Value> {
    let conn = state.db.lock().unwrap();
    let th = level_thresholds(&conn);
    let cid = current_class_id(&conn);
    let students = query_students(&conn, cid);
    let badge_map = badges::for_students(&conn);
    let stats = badges::graduation_stats(&conn);
    let default_st = badges::GradStat::default();
    let list: Vec<serde_json::Value> = students
        .into_iter()
        .map(|s| {
            let bs = badge_map.get(&s.id).cloned().unwrap_or_default();
            let st = stats.get(&s.id).unwrap_or(&default_st);
            let graduated = st.count > 0;
            serde_json::json!({
                "id": s.id,
                "name": s.name,
                "student_no": s.student_no,
                "group_name": s.group_name,
                "points": s.points,
                "total_points": s.total_points,
                "available_points": s.available_points,
                "avatar_url": s.avatar_url,
                "rank_title": s.rank_title,
                "pet_type": s.pet.pet_type,
                "pet_name": s.pet.pet_name,
                "pet_svg": s.pet.svg,
                "level": s.pet.level,
                "progress": s.pet.progress,
                "next_threshold": s.pet.next_threshold,
                "cycle_points": s.cycle_points,
                "cycle_graduated": s.cycle_graduated,
                "grad_count": s.grad_count,
                "badges": bs,
                "graduated": graduated,
                "graduated_at": st.last_at
            })
        })
        .collect();
    let defs: Vec<serde_json::Value> = badges::BADGES
        .iter()
        .map(|b| serde_json::json!({ "key": b.key, "name": b.name, "emoji": b.emoji, "desc": b.desc }))
        .collect();
    Json(serde_json::json!({
        "students": list,
        "badges": defs,
        "thresholds": th.to_vec(),
        "class_name": class_name_of(&conn, cid),
        "semester_name": semester_name_of(&conn, cid)
    }))
}

/// 大屏「本周进步」用：只返回近 7 天每名学生的积分变化汇总，不暴露明细
async fn api_week_gain(State(state): State<AppState>) -> Json<HashMap<i64, i32>> {
    let conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    let cur_sem = current_semester_id(&conn, cid);
    let mut stmt = conn
        .prepare(
            "SELECT l.student_id, COALESCE(SUM(l.delta),0)
             FROM point_logs l JOIN students s ON s.id=l.student_id
             WHERE l.undone=0 AND s.class_id=?1 AND l.semester_id=?2 AND l.created_at >= datetime('now','-7 days','localtime')
             GROUP BY l.student_id",
        )
        .unwrap();
    let map = stmt
        .query_map(params![cid, cur_sem], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?)))
        .unwrap()
        .flatten()
        .collect();
    Json(map)
}

async fn api_undo_log(Path(id): Path<i64>, State(state): State<AppState>) -> StatusCode {
    let conn = state.db.lock().unwrap();
    let row: Option<(i64, i64, i64, i64)> = conn
        .query_row(
            "SELECT student_id, delta, undone, semester_id FROM point_logs WHERE id=?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok();
    if let Some((sid, delta, undone, sem)) = row {
        // 已归档的历史学期记录只可查看，不可撤回（当前积分已从新学期重新计算）
        if sem != semester_for_student(&conn, sid) {
            return StatusCode::BAD_REQUEST;
        }
        if undone == 0 {
            conn.execute("UPDATE point_logs SET undone=1 WHERE id=?1", params![id]).ok();
            conn.execute(
                "UPDATE students SET points = points - ?1, available_points = available_points - ?1, total_points = total_points - ?1 WHERE id = ?2",
                params![delta, sid],
            )
            .ok();
            badges::sync_student(&conn, sid);
        }
    }
    StatusCode::OK
}

/// 批量撤回所选记录：逐条回滚未撤销的记录，返回实际撤回条数
async fn api_batch_undo_logs(
    State(state): State<AppState>,
    Json(req): Json<BatchUndoReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if req.ids.is_empty() || req.ids.len() > 500 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut conn = state.db.lock().unwrap();
    let tx = conn.transaction().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut touched: HashSet<i64> = HashSet::new();
    let mut count = 0usize;
    for id in &req.ids {
        let row: Option<(i64, i32, i32, i64)> = tx
            .query_row(
                "SELECT student_id, delta, undone, semester_id FROM point_logs WHERE id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok();
        if let Some((sid, delta, 0, sem)) = row {
            // 历史学期记录不可撤回，直接跳过
            if sem != semester_for_student(&tx, sid) {
                continue;
            }
            tx.execute("UPDATE point_logs SET undone=1 WHERE id=?1", params![id]).ok();
            tx.execute(
                "UPDATE students SET points = points - ?1, available_points = available_points - ?1, total_points = total_points - ?1 WHERE id = ?2",
                params![delta, sid],
            )
            .ok();
            touched.insert(sid);
            count += 1;
        }
    }
    tx.commit().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    for sid in touched {
        badges::sync_student(&conn, sid);
    }
    Ok(Json(serde_json::json!({ "ok": true, "count": count })))
}

/// 撤回上一次操作：把最近一条记录所在批次（同一秒、同一规则、同一操作人）的有效记录一并回滚
async fn api_undo_latest_log(State(state): State<AppState>) -> Result<Json<serde_json::Value>, StatusCode> {
    let mut conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    let cur_sem = current_semester_id(&conn, cid);
    let last: Option<(String, String, String)> = conn
        .query_row(
            "SELECT l.created_at, l.rule_name, l.operator FROM point_logs l JOIN students s ON s.id=l.student_id
             WHERE l.undone=0 AND s.class_id=?1 AND l.semester_id=?2 ORDER BY l.id DESC LIMIT 1",
            params![cid, cur_sem],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((created_at, rule_name, operator)) = last else {
        return Ok(Json(serde_json::json!({ "ok": true, "count": 0 })));
    };
    let tx = conn.transaction().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut ids: Vec<i64> = Vec::new();
    {
        let mut stmt = tx
            .prepare(
                "SELECT l.id FROM point_logs l JOIN students s ON s.id=l.student_id
                 WHERE l.undone=0 AND s.class_id=?1 AND l.semester_id=?2 AND l.created_at=?3 AND l.rule_name=?4 AND l.operator=?5",
            )
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let rows = stmt
            .query_map(params![cid, cur_sem, created_at, rule_name, operator], |r| r.get::<_, i64>(0))
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        ids.extend(rows.flatten());
    }
    let mut touched: HashSet<i64> = HashSet::new();
    let mut count = 0usize;
    for id in &ids {
        let row: Option<(i64, i32, i32)> = tx
            .query_row(
                "SELECT student_id, delta, undone FROM point_logs WHERE id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        if let Some((sid, delta, 0)) = row {
            tx.execute("UPDATE point_logs SET undone=1 WHERE id=?1", params![id]).ok();
            tx.execute(
                "UPDATE students SET points = points - ?1, available_points = available_points - ?1, total_points = total_points - ?1 WHERE id = ?2",
                params![delta, sid],
            )
            .ok();
            touched.insert(sid);
            count += 1;
        }
    }
    tx.commit().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    for sid in touched {
        badges::sync_student(&conn, sid);
    }
    Ok(Json(serde_json::json!({ "ok": true, "count": count })))
}

async fn api_rewards(State(state): State<AppState>) -> Json<Vec<Reward>> {
    let conn = state.db.lock().unwrap();
    let mut stmt = conn
        .prepare("SELECT id,name,cost,stock,valid_days,icon,description FROM rewards ORDER BY id")
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok(Reward {
                id: r.get(0)?,
                name: r.get(1)?,
                cost: r.get(2)?,
                stock: r.get(3)?,
                valid_days: r.get::<_, Option<i32>>(4)?.unwrap_or(7),
                icon: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                description: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            })
        })
        .unwrap();
    Json(rows.filter_map(|r| r.ok()).collect())
}

/// 奖品预设库目录（带图标与说明，管理后台按分类勾选导入）
async fn api_reward_presets(State(state): State<AppState>) -> Json<serde_json::Value> {
    let conn = state.db.lock().unwrap();
    Json(rewards_presets::catalog_json(&conn))
}

async fn api_import_reward_presets(
    State(state): State<AppState>,
    Json(req): Json<RewardPresetImportReq>,
) -> Json<serde_json::Value> {
    let conn = state.db.lock().unwrap();
    let filter = if req.categories.is_empty() { None } else { Some(req.categories.as_slice()) };
    let (added, skipped, unknown) = rewards_presets::import_missing(&conn, filter);
    log_line(&format!(
        "导入预设奖品：新增 {} 个，跳过已存在 {} 个{}",
        added,
        skipped,
        if unknown.is_empty() { String::new() } else { format!("，未知分类：{}", unknown.join("、")) }
    ));
    Json(serde_json::json!({
        "ok": true, "added": added, "skipped": skipped, "unknown": unknown,
        "total": rewards_presets::PRESETS.len()
    }))
}

async fn api_add_reward(
    State(state): State<AppState>,
    Json(req): Json<RewardReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let icon: String = req.icon.unwrap_or_default().trim().chars().take(8).collect();
    let desc: String = req.description.unwrap_or_default().trim().chars().take(80).collect();
    let conn = state.db.lock().unwrap();
    conn.execute(
        "INSERT INTO rewards (name, cost, stock, valid_days, icon, description) VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            name,
            req.cost,
            req.stock.unwrap_or(-1),
            req.valid_days.unwrap_or_else(default_valid_days).max(0),
            icon,
            desc
        ],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// 修改奖品有效天数（0 表示不限期）
async fn api_update_reward_valid_days(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(req): Json<ValidDaysReq>,
) -> StatusCode {
    let conn = state.db.lock().unwrap();
    match conn.execute(
        "UPDATE rewards SET valid_days=?1 WHERE id=?2",
        params![req.valid_days.max(0), id],
    ) {
        Ok(0) => StatusCode::NOT_FOUND,
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn api_delete_reward(Path(id): Path<i64>, State(state): State<AppState>) -> StatusCode {
    let conn = state.db.lock().unwrap();
    let row: Option<(String, i32, i32, i32, String, String)> = conn
        .query_row("SELECT name,cost,stock,valid_days,icon,description FROM rewards WHERE id=?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, Option<String>>(4)?.unwrap_or_default(), r.get::<_, Option<String>>(5)?.unwrap_or_default()))
        })
        .ok();
    let (name, cost, stock, valid_days, icon, description) = match row {
        Some(v) => v,
        None => return StatusCode::NOT_FOUND,
    };
    let payload = serde_json::json!({"id": id, "name": name, "cost": cost, "stock": stock, "valid_days": valid_days, "icon": icon, "description": description}).to_string();
    archive_deleted(&conn, "reward", id, &name, &payload);
    match conn.execute("DELETE FROM rewards WHERE id=?1", params![id]) {
        Ok(0) => StatusCode::NOT_FOUND,
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn api_redeem(
    State(state): State<AppState>,
    Json(req): Json<RedeemReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let conn = state.db.lock().unwrap();
    let rw: Option<(String, i32, i32, i32)> = conn
        .query_row("SELECT name,cost,stock,valid_days FROM rewards WHERE id=?1", params![req.reward_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, Option<i32>>(3)?.unwrap_or(7)))
        })
        .ok();
    let (name, cost, stock, valid_days) = match rw {
        Some(v) => v,
        None => return Err((StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"奖品不存在"})))),
    };
    if stock == 0 {
        return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"库存不足"}))));
    }
    let available: i32 = conn
        .query_row("SELECT available_points FROM students WHERE id=?1", params![req.student_id], |r| r.get(0))
        .unwrap_or(0);
    if available < cost {
        return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"可用积分不足"}))));
    }
    let today = chrono::Local::now().date_naive();
    let expire_date = if valid_days > 0 {
        (today + chrono::Duration::days(valid_days as i64)).format("%Y-%m-%d").to_string()
    } else {
        String::new()
    };
    let use_date = req.use_date.unwrap_or_default().trim().to_string();
    if !use_date.is_empty() {
        if !is_valid_date(&use_date) {
            return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"使用日期格式不正确"}))));
        }
        if use_date < today.format("%Y-%m-%d").to_string() {
            return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"使用日期不能早于今天"}))));
        }
        if !expire_date.is_empty() && use_date > expire_date {
            return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"使用日期不能超过到期日"}))));
        }
    }
    let sem = semester_for_student(&conn, req.student_id);
    conn.execute(
        "INSERT INTO redemptions (student_id, reward_id, reward_name, cost, use_date, expire_date, semester_id) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![req.student_id, req.reward_id, name, cost, use_date, expire_date, sem],
    )
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"写记录失败"}))))?;
    conn.execute(
        "UPDATE students SET available_points = available_points - ?1 WHERE id=?2",
        params![cost, req.student_id],
    )
    .ok();
    if stock > 0 {
        conn.execute("UPDATE rewards SET stock = stock - 1 WHERE id=?1", params![req.reward_id]).ok();
    }
    badges::sync_student(&conn, req.student_id);
    Ok(Json(serde_json::json!({ "ok": true, "expire_date": expire_date })))
}

/// 学生卡片展示：未使用、未撤销、未过期的奖品券（过期自动隐藏）
async fn api_active_redemptions(State(state): State<AppState>) -> Json<Vec<serde_json::Value>> {
    let conn = state.db.lock().unwrap();
    let today = today_str();
    let cid = current_class_id(&conn);
    let mut stmt = conn
        .prepare(
            "SELECT r.id, r.student_id, s.name, r.reward_name, r.cost, r.created_at,
                    r.use_date, r.expire_date,
                    CASE WHEN r.expire_date='' THEN -1
                         ELSE CAST(julianday(r.expire_date)-julianday(?1) AS INTEGER) END AS days_left
             FROM redemptions r LEFT JOIN students s ON r.student_id=s.id
             WHERE r.undone=0 AND r.used=0 AND s.class_id=?2 AND (r.expire_date='' OR r.expire_date >= ?1)
             ORDER BY r.expire_date='' DESC, r.expire_date ASC, r.id DESC",
        )
        .unwrap();
    let rows = stmt
        .query_map(params![today, cid], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?,
                "student_id": r.get::<_, i64>(1)?,
                "student_name": r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                "reward_name": r.get::<_, String>(3)?,
                "cost": r.get::<_, i32>(4)?,
                "created_at": r.get::<_, String>(5)?,
                "use_date": r.get::<_, String>(6)?,
                "expire_date": r.get::<_, String>(7)?,
                "days_left": r.get::<_, i32>(8)?
            }))
        })
        .unwrap();
    Json(rows.filter_map(|r| r.ok()).collect())
}

/// 为奖品券指定或清除使用日期
async fn api_set_redemption_use_date(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(req): Json<UseDateReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let conn = state.db.lock().unwrap();
    let row: Option<(String, i32, i32)> = conn
        .query_row(
            "SELECT expire_date, undone, used FROM redemptions WHERE id=?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let (expire_date, undone, used) = match row {
        Some(v) => v,
        None => return Err((StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"奖品券不存在"})))),
    };
    if undone != 0 || used != 0 {
        return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"该奖品券已失效"}))));
    }
    let d = req.use_date.trim();
    let today = today_str();
    if !d.is_empty() {
        if !is_valid_date(d) {
            return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"日期格式不正确"}))));
        }
        if d < today.as_str() {
            return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"使用日期不能早于今天"}))));
        }
        if !expire_date.is_empty() && d > expire_date.as_str() {
            return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"使用日期不能超过到期日"}))));
        }
        if !expire_date.is_empty() && expire_date < today {
            return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"奖品券已过期"}))));
        }
    }
    match conn.execute("UPDATE redemptions SET use_date=?1 WHERE id=?2", params![d, id]) {
        Ok(_) => Ok(Json(serde_json::json!({ "ok": true }))),
        Err(_) => Err((StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"保存失败"})))),
    }
}

/// 标记奖品券为已使用（核销）
async fn api_use_redemption(
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> StatusCode {
    let conn = state.db.lock().unwrap();
    let today = today_str();
    match conn.execute(
        "UPDATE redemptions SET used=1, used_at=datetime('now','localtime')
         WHERE id=?1 AND undone=0 AND used=0 AND (expire_date='' OR expire_date >= ?2)",
        params![id, today],
    ) {
        Ok(1) => StatusCode::OK,
        Ok(_) => StatusCode::BAD_REQUEST,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn api_redemptions(State(state): State<AppState>) -> Json<Vec<serde_json::Value>> {
    let conn = state.db.lock().unwrap();
    let today = today_str();
    let cid = current_class_id(&conn);
    let mut stmt = conn
        .prepare(
            "SELECT r.id, r.reward_name, r.cost, r.created_at, r.undone, s.name,
                    r.use_date, r.expire_date, r.used, r.used_at
             FROM redemptions r LEFT JOIN students s ON r.student_id=s.id
             WHERE s.class_id=?1
             ORDER BY r.id DESC LIMIT 200",
        )
        .unwrap();
    let rows = stmt
        .query_map(params![cid], |r| {
            let use_date: String = r.get(6)?;
            let expire_date: String = r.get(7)?;
            let used: i32 = r.get(8)?;
            let undone: i32 = r.get(4)?;
            let expired = expire_date != "" && expire_date < today;
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?,
                "reward_name": r.get::<_, String>(1)?,
                "cost": r.get::<_, i32>(2)?,
                "created_at": r.get::<_, String>(3)?,
                "undone": undone,
                "student_name": r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                "use_date": use_date,
                "expire_date": expire_date,
                "used": used,
                "used_at": r.get::<_, String>(9)?,
                "expired": expired
            }))
        })
        .unwrap();
    Json(rows.filter_map(|r| r.ok()).collect())
}

async fn api_undo_redemption(Path(id): Path<i64>, State(state): State<AppState>) -> StatusCode {
    let conn = state.db.lock().unwrap();
    let row: Option<(i64, i64, i32, i32)> = conn
        .query_row(
            "SELECT student_id, reward_id, cost, undone FROM redemptions WHERE id=?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok();
    if let Some((sid, rid, cost, undone)) = row {
        if undone == 0 {
            conn.execute("UPDATE redemptions SET undone=1 WHERE id=?1", params![id]).ok();
            conn.execute(
                "UPDATE students SET available_points = available_points + ?1 WHERE id=?2",
                params![cost, sid],
            )
            .ok();
            conn.execute(
                "UPDATE rewards SET stock = stock + 1 WHERE id=?1 AND stock >= 0",
                params![rid],
            )
            .ok();
        }
    }
    StatusCode::OK
}

async fn api_report(
    Query(q): Query<ReportQuery>,
    State(state): State<AppState>,
) -> Json<Vec<ReportRow>> {
    let conn = state.db.lock().unwrap();
    let cid = current_class_id(&conn);
    let cur_sem = current_semester_id(&conn, cid);
    // 不指定学期=当前学期（支持本周/本月/全部区间）；指定历史学期则统计整个学期
    let sel_sem = q.semester_id.filter(|id| *id > 0).unwrap_or(cur_sem);
    let is_cur = sel_sem == cur_sem;
    let where_time = if is_cur {
        match q.range.as_deref() {
            Some("week") => "AND l.created_at >= datetime('now','-7 days','localtime')",
            Some("month") => "AND l.created_at >= datetime('now','-30 days','localtime')",
            _ => "",
        }
    } else {
        ""
    };
    let sql = format!(
        "SELECT s.id, s.name, s.student_no, s.group_name, s.points,
                COALESCE(SUM(CASE WHEN l.undone=0 THEN l.delta ELSE 0 END),0),
                COALESCE(SUM(CASE WHEN l.undone=0 AND l.delta>0 THEN 1 ELSE 0 END),0),
                COALESCE(SUM(CASE WHEN l.undone=0 AND l.delta<0 THEN 1 ELSE 0 END),0)
         FROM students s
         LEFT JOIN point_logs l ON l.student_id=s.id AND l.semester_id=?2 {where_time}
         WHERE s.class_id = ?1
         GROUP BY s.id
         ORDER BY 6 DESC"
    );
    let mut stmt = conn.prepare(&sql).unwrap();
    let mut rows: Vec<ReportRow> = stmt
        .query_map(params![cid, sel_sem], |r| {
            let stored_points: i32 = r.get(4)?;
            let total_delta: i32 = r.get(5)?;
            // 历史学期：学期积分 = 该学期有效记录净得分；当前学期以学生当前积分为准
            let pts = if is_cur { stored_points } else { total_delta };
            Ok(ReportRow {
                student_id: r.get(0)?,
                name: r.get(1)?,
                student_no: r.get(2)?,
                group_name: r.get(3)?,
                current_points: pts,
                total_delta,
                positive_count: r.get(6)?,
                negative_count: r.get(7)?,
                top_rule: String::new(),
                rank_title: rank_title(pts),
            })
        })
        .unwrap()
        .filter_map(|r| r.ok())
        .collect();

    let sql2 = format!(
        "SELECT l.student_id, l.rule_name, COUNT(*) c
         FROM point_logs l
         WHERE l.undone=0 AND l.delta>0 AND l.semester_id=?2 {where_time}
           AND l.student_id IN (SELECT id FROM students WHERE class_id = ?1)
         GROUP BY l.student_id, l.rule_name
         ORDER BY l.student_id, c DESC"
    );
    let mut stmt2 = conn.prepare(&sql2).unwrap();
    let mut top_map: HashMap<i64, String> = HashMap::new();
    for item in stmt2
        .query_map(params![cid, sel_sem], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .flatten()
    {
        top_map.entry(item.0).or_insert(item.1);
    }
    for row in &mut rows {
        row.top_rule = top_map.get(&row.student_id).cloned().unwrap_or_else(|| "—".into());
    }
    Json(rows)
}

async fn api_update_pet(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(req): Json<PetUpdateReq>,
) -> Result<Json<Student>, StatusCode> {
    let conn = state.db.lock().unwrap();
    let row: Option<(i32, i32, i64, String, String)> = conn
        .query_row(
            "SELECT points, pet_start_points, pet_cycle, pet_type, pet_name FROM students WHERE id=?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .ok();
    let Some((points, start, cycle, cur_type, cur_name)) = row else {
        return Err(StatusCode::NOT_FOUND);
    };
    let mut pet_type = cur_type;
    let mut pet_name = cur_name;
    if let Some(t) = req.pet_type {
        if !pets::exists(&t) {
            return Err(StatusCode::BAD_REQUEST);
        }
        pet_type = t;
    }
    if let Some(n) = req.pet_name {
        pet_name = n.trim().chars().take(16).collect();
    }
    let mut start_points = start;
    let mut pet_cycle = cycle;
    let th = level_thresholds(&conn);
    if req.new_cycle.unwrap_or(false) {
        // 先确保当前周期若已满级则已落毕业记录，再判断是否允许开启新一轮
        badges::sync_student(&conn, id);
        let graduated: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM graduations WHERE student_id=?1 AND cycle=?2",
                params![id, cycle],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let reached = points - start >= th[7];
        if graduated == 0 && !reached {
            return Err(StatusCode::BAD_REQUEST);
        }
        start_points = points;
        pet_cycle = cycle + 1;
    }
    conn.execute(
        "UPDATE students SET pet_type=?1, pet_name=?2, pet_start_points=?3, pet_cycle=?4 WHERE id=?5",
        params![pet_type, pet_name, start_points, pet_cycle, id],
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    badges::sync_student(&conn, id);
    student_by_id(&conn, id).map(Json).ok_or(StatusCode::INTERNAL_SERVER_ERROR)
}

async fn api_pet_options() -> Json<serde_json::Value> {
    let mut list = Vec::new();
    let mut cats: Vec<&str> = Vec::new();
    for p in pets::all() {
        if !cats.contains(&p.category) {
            cats.push(p.category);
        }
        list.push(serde_json::json!({
            "type": p.key,
            "name": p.name,
            "category": p.category,
            "emoji": p.emoji,
            "preview": pet_svg(p.key, 1),
            "teen": pet_svg(p.key, 2),
            "adult": pet_svg(p.key, 3),
        }));
    }
    Json(serde_json::json!({
        "pets": list,
        "categories": cats,
        "total": list.len(),
        "stages": ["蛋", "幼年", "少年", "成年"]
    }))
}

async fn api_upload_avatar(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, StatusCode> {
    while let Some(field) = multipart.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)? {
        if field.name() == Some("file") {
            let data = field.bytes().await.map_err(|_| StatusCode::BAD_REQUEST)?;
            let filename = format!("avatar_{}.png", id);
            std::fs::create_dir_all("static/uploads").ok();
            let path = PathBuf::from("static/uploads").join(&filename);
            std::fs::write(&path, &data).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let url = format!("/static/uploads/{}", filename);
            let conn = state.db.lock().unwrap();
            conn.execute("UPDATE students SET avatar_url=?1 WHERE id=?2", params![url, id]).ok();
            return Ok(Json(serde_json::json!({ "avatar_url": url })));
        }
    }
    Err(StatusCode::BAD_REQUEST)
}

/// 从内置卡通头像中选择（仅允许白名单内的路径）
async fn api_set_avatar_preset(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(req): Json<AvatarPresetReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let allowed = [
        "/static/avatars/default.png",
        "/static/avatars/1.png",
        "/static/avatars/2.png",
        "/static/avatars/3.png",
        "/static/avatars/4.png",
        "/static/avatars/5.png",
        "/static/avatars/6.png",
    ];
    if !allowed.contains(&req.avatar.as_str()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let conn = state.db.lock().unwrap();
    let n = conn
        .execute("UPDATE students SET avatar_url=?1 WHERE id=?2", params![req.avatar, id])
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if n == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(serde_json::json!({ "avatar_url": req.avatar })))
}

fn pet_svg(pet_type: &str, stage: i32) -> String {
    let body = match pet_type {
        "cat" => match stage { 0 => CAT_EGG, 1 => CAT_BABY, 2 => CAT_TEEN, _ => CAT_ADULT },
        "dog" => match stage { 0 => DOG_EGG, 1 => DOG_BABY, 2 => DOG_TEEN, _ => DOG_ADULT },
        "dino" => match stage { 0 => DINO_EGG, 1 => DINO_BABY, 2 => DINO_TEEN, _ => DINO_ADULT },
        "unicorn" => match stage { 0 => UNI_EGG, 1 => UNI_BABY, 2 => UNI_TEEN, _ => UNI_ADULT },
        "penguin" => match stage { 0 => PENGUIN_EGG, 1 => PENGUIN_BABY, 2 => PENGUIN_TEEN, _ => PENGUIN_ADULT },
        "panda" => match stage { 0 => PANDA_EGG, 1 => PANDA_BABY, 2 => PANDA_TEEN, _ => PANDA_ADULT },
        _ => return pets::svg(pet_type, stage),
    };
    format!(r##"<svg viewBox="0 0 120 120" xmlns="http://www.w3.org/2000/svg" class="pet-svg">{}</svg>"##, body)
}

fn pet_info(points: i32, pet_type: &str, pet_name: &str, thresholds: &[i32; 8]) -> PetInfo {
    let mut level = 1;
    for (i, &t) in thresholds.iter().enumerate() {
        if points >= t { level = (i + 1) as i32; }
    }
    let stage = match level {
        1 => 0,
        2..=3 => 1,
        4..=5 => 2,
        _ => 3,
    };
    let next_threshold = if (level as usize) >= thresholds.len() {
        thresholds[thresholds.len() - 1]
    } else {
        thresholds[level as usize]
    };
    let cur_base = thresholds.get((level - 1) as usize).copied().unwrap_or(0);
    let progress = if (level as usize) >= thresholds.len() {
        1.0
    } else if next_threshold > cur_base {
        ((points - cur_base) as f32 / (next_threshold - cur_base) as f32).clamp(0.0, 1.0)
    } else { 1.0 };

    PetInfo {
        pet_type: pet_type.to_string(),
        pet_name: pet_name.to_string(),
        stage,
        level,
        svg: pet_svg(pet_type, stage),
        next_threshold,
        progress,
    }
}

const EGG: &str = r##"
<ellipse cx="60" cy="70" rx="34" ry="42" fill="#fff3d6" stroke="#e0b97a" stroke-width="3"/>
<circle cx="48" cy="62" r="6" fill="#ffd36b" opacity=".8"/>
<circle cx="72" cy="78" r="8" fill="#ffd36b" opacity=".6"/>
<path d="M60 30 L60 22" stroke="#e0b97a" stroke-width="3" stroke-linecap="round"/>
<circle cx="60" cy="20" r="4" fill="#ffd36b"/>
"##;
const CAT_EGG: &str = EGG;
const CAT_BABY: &str = r##"
<ellipse cx="60" cy="78" rx="26" ry="22" fill="#f7c59f"/>
<circle cx="60" cy="48" r="24" fill="#f7c59f"/>
<path d="M38 34 L44 16 L54 30 Z" fill="#f7c59f"/>
<path d="M82 34 L76 16 L66 30 Z" fill="#f7c59f"/>
<circle cx="50" cy="48" r="4" fill="#3b2f2f"/>
<circle cx="70" cy="48" r="4" fill="#3b2f2f"/>
<path d="M56 58 Q60 63 64 58" stroke="#3b2f2f" stroke-width="2" fill="none"/>
<path d="M60 62 Q54 68 48 64" stroke="#3b2f2f" stroke-width="1.5" fill="none"/>
<path d="M60 62 Q66 68 72 64" stroke="#3b2f2f" stroke-width="1.5" fill="none"/>
"##;
const CAT_TEEN: &str = r##"
<ellipse cx="60" cy="80" rx="28" ry="24" fill="#f2b880"/>
<circle cx="60" cy="46" r="25" fill="#f2b880"/>
<path d="M36 32 L43 12 L54 28 Z" fill="#f2b880"/>
<path d="M84 32 L77 12 L66 28 Z" fill="#f2b880"/>
<circle cx="50" cy="46" r="4.5" fill="#2c2c2c"/>
<circle cx="70" cy="46" r="4.5" fill="#2c2c2c"/>
<path d="M56 57 Q60 62 64 57" stroke="#2c2c2c" stroke-width="2" fill="none"/>
<path d="M60 61 Q52 68 46 63" stroke="#2c2c2c" stroke-width="1.5" fill="none"/>
<path d="M60 61 Q68 68 74 63" stroke="#2c2c2c" stroke-width="1.5" fill="none"/>
<path d="M32 78 Q22 84 28 92" stroke="#f2b880" stroke-width="6" stroke-linecap="round" fill="none"/>
"##;
const CAT_ADULT: &str = r##"
<ellipse cx="60" cy="82" rx="30" ry="26" fill="#e8a862"/>
<circle cx="60" cy="44" r="26" fill="#e8a862"/>
<path d="M34 30 L42 8 L54 26 Z" fill="#e8a862"/>
<path d="M86 30 L78 8 L66 26 Z" fill="#e8a862"/>
<path d="M34 30 L42 8 L48 26 Z" fill="#ffd6b0"/>
<path d="M86 30 L78 8 L72 26 Z" fill="#ffd6b0"/>
<circle cx="50" cy="44" r="5" fill="#1f1f1f"/>
<circle cx="70" cy="44" r="5" fill="#1f1f1f"/>
<circle cx="51.5" cy="42.5" r="1.5" fill="#fff"/>
<circle cx="71.5" cy="42.5" r="1.5" fill="#fff"/>
<path d="M55 56 Q60 62 65 56" stroke="#1f1f1f" stroke-width="2" fill="none"/>
<path d="M60 61 Q50 70 42 64" stroke="#1f1f1f" stroke-width="1.6" fill="none"/>
<path d="M60 61 Q70 70 78 64" stroke="#1f1f1f" stroke-width="1.6" fill="none"/>
<path d="M26 80 Q14 88 22 98" stroke="#e8a862" stroke-width="7" stroke-linecap="round" fill="none"/>
<path d="M94 80 Q106 88 98 98" stroke="#e8a862" stroke-width="7" stroke-linecap="round" fill="none"/>
<path d="M52 22 Q60 14 68 22" stroke="#ffd700" stroke-width="3" fill="none"/>
"##;

const DOG_EGG: &str = EGG;
const DOG_BABY: &str = r##"
<ellipse cx="60" cy="80" rx="26" ry="22" fill="#d9b38c"/>
<circle cx="60" cy="48" r="24" fill="#e6c39f"/>
<ellipse cx="38" cy="48" rx="10" ry="18" fill="#b8875a" transform="rotate(-15 38 48)"/>
<ellipse cx="82" cy="48" rx="10" ry="18" fill="#b8875a" transform="rotate(15 82 48)"/>
<circle cx="50" cy="48" r="4" fill="#2b1e16"/>
<circle cx="70" cy="48" r="4" fill="#2b1e16"/>
<ellipse cx="60" cy="58" rx="7" ry="5" fill="#2b1e16"/>
<path d="M60 63 Q60 68 56 68" stroke="#2b1e16" stroke-width="1.5" fill="none"/>
"##;
const DOG_TEEN: &str = r##"
<ellipse cx="60" cy="82" rx="28" ry="24" fill="#c99b6c"/>
<circle cx="60" cy="46" r="25" fill="#dcb283"/>
<ellipse cx="36" cy="46" rx="10" ry="20" fill="#a57142" transform="rotate(-16 36 46)"/>
<ellipse cx="84" cy="46" rx="10" ry="20" fill="#a57142" transform="rotate(16 84 46)"/>
<circle cx="50" cy="46" r="4.5" fill="#241810"/>
<circle cx="70" cy="46" r="4.5" fill="#241810"/>
<ellipse cx="60" cy="57" rx="8" ry="6" fill="#241810"/>
<path d="M60 63 Q60 69 55 69" stroke="#241810" stroke-width="1.8" fill="none"/>
<path d="M60 63 Q60 69 65 69" stroke="#241810" stroke-width="1.8" fill="none"/>
"##;
const DOG_ADULT: &str = r##"
<ellipse cx="60" cy="84" rx="30" ry="26" fill="#b88450"/>
<circle cx="60" cy="44" r="26" fill="#cfa06c"/>
<ellipse cx="34" cy="44" rx="11" ry="22" fill="#8f5e30" transform="rotate(-16 34 44)"/>
<ellipse cx="86" cy="44" rx="11" ry="22" fill="#8f5e30" transform="rotate(16 86 44)"/>
<circle cx="49" cy="44" r="5" fill="#1b120c"/>
<circle cx="71" cy="44" r="5" fill="#1b120c"/>
<circle cx="50.5" cy="42.5" r="1.5" fill="#fff"/>
<circle cx="72.5" cy="42.5" r="1.5" fill="#fff"/>
<ellipse cx="60" cy="57" rx="9" ry="7" fill="#1b120c"/>
<path d="M60 64 Q60 71 54 71" stroke="#1b120c" stroke-width="2" fill="none"/>
<path d="M60 64 Q60 71 66 71" stroke="#1b120c" stroke-width="2" fill="none"/>
<path d="M30 84 Q16 90 20 100" stroke="#b88450" stroke-width="7" stroke-linecap="round" fill="none"/>
<path d="M90 84 Q104 90 100 100" stroke="#b88450" stroke-width="7" stroke-linecap="round" fill="none"/>
<path d="M48 20 Q60 10 72 20" stroke="#ffd700" stroke-width="3" fill="none"/>
"##;

const DINO_EGG: &str = r##"
<ellipse cx="60" cy="70" rx="32" ry="40" fill="#d9f2e6" stroke="#6fbf9a" stroke-width="3"/>
<circle cx="50" cy="60" r="5" fill="#8ed8b6" opacity=".8"/>
<circle cx="70" cy="78" r="7" fill="#8ed8b6" opacity=".7"/>
<path d="M60 30 L60 22" stroke="#6fbf9a" stroke-width="3" stroke-linecap="round"/>
"##;
const DINO_BABY: &str = r##"
<ellipse cx="60" cy="82" rx="28" ry="22" fill="#7ed6a8"/>
<circle cx="60" cy="48" r="23" fill="#8fe0b5"/>
<path d="M60 25 L60 14 L66 22" fill="#4caf7d"/>
<circle cx="50" cy="48" r="4" fill="#1f3b2b"/>
<circle cx="70" cy="48" r="4" fill="#1f3b2b"/>
<path d="M54 58 Q60 63 66 58" stroke="#1f3b2b" stroke-width="2" fill="none"/>
<path d="M38 80 Q26 76 32 68" stroke="#7ed6a8" stroke-width="6" stroke-linecap="round" fill="none"/>
"##;
const DINO_TEEN: &str = r##"
<ellipse cx="60" cy="84" rx="30" ry="24" fill="#5fc690"/>
<circle cx="60" cy="46" r="25" fill="#72d6a0"/>
<path d="M60 21 L60 8 L68 18" fill="#3a9f6d"/>
<path d="M40 36 L46 28 L52 38" fill="#3a9f6d"/>
<path d="M80 36 L74 28 L68 38" fill="#3a9f6d"/>
<circle cx="50" cy="46" r="4.5" fill="#173022"/>
<circle cx="70" cy="46" r="4.5" fill="#173022"/>
<path d="M54 58 Q60 64 66 58" stroke="#173022" stroke-width="2.2" fill="none"/>
<path d="M32 84 Q18 80 24 70" stroke="#5fc690" stroke-width="7" stroke-linecap="round" fill="none"/>
<path d="M88 84 Q102 80 96 70" stroke="#5fc690" stroke-width="7" stroke-linecap="round" fill="none"/>
"##;
const DINO_ADULT: &str = r##"
<ellipse cx="60" cy="86" rx="32" ry="26" fill="#44b27c"/>
<circle cx="60" cy="44" r="26" fill="#58c48d"/>
<path d="M60 18 L60 4 L69 15" fill="#2f8c5d"/>
<path d="M38 34 L45 24 L52 36" fill="#2f8c5d"/>
<path d="M82 34 L75 24 L68 36" fill="#2f8c5d"/>
<circle cx="49" cy="44" r="5" fill="#10271b"/>
<circle cx="71" cy="44" r="5" fill="#10271b"/>
<circle cx="50.5" cy="42.5" r="1.5" fill="#fff"/>
<circle cx="72.5" cy="42.5" r="1.5" fill="#fff"/>
<path d="M53 58 Q60 65 67 58" stroke="#10271b" stroke-width="2.4" fill="none"/>
<path d="M28 86 Q12 82 18 70" stroke="#44b27c" stroke-width="8" stroke-linecap="round" fill="none"/>
<path d="M92 86 Q108 82 102 70" stroke="#44b27c" stroke-width="8" stroke-linecap="round" fill="none"/>
<path d="M46 20 Q60 8 74 20" stroke="#ffd700" stroke-width="3" fill="none"/>
"##;

const UNI_EGG: &str = r##"
<ellipse cx="60" cy="70" rx="32" ry="40" fill="#f3e8ff" stroke="#b58be0" stroke-width="3"/>
<circle cx="50" cy="60" r="5" fill="#d7b8ff" opacity=".8"/>
<circle cx="70" cy="78" r="7" fill="#d7b8ff" opacity=".7"/>
<path d="M60 30 L60 20" stroke="#b58be0" stroke-width="3" stroke-linecap="round"/>
<circle cx="60" cy="18" r="4" fill="#ffd700"/>
"##;
const UNI_BABY: &str = r##"
<ellipse cx="60" cy="82" rx="26" ry="22" fill="#f6e7ff"/>
<circle cx="60" cy="48" r="23" fill="#fbf2ff"/>
<path d="M60 24 L60 12 L66 22" fill="#ffd700"/>
<circle cx="50" cy="48" r="4" fill="#5a3e7a"/>
<circle cx="70" cy="48" r="4" fill="#5a3e7a"/>
<path d="M55 58 Q60 63 65 58" stroke="#5a3e7a" stroke-width="2" fill="none"/>
<path d="M40 36 L46 28 L52 38" fill="#d9b8ff"/>
"##;
const UNI_TEEN: &str = r##"
<ellipse cx="60" cy="84" rx="28" ry="24" fill="#efe0ff"/>
<circle cx="60" cy="46" r="25" fill="#f8eeff"/>
<path d="M60 20 L60 6 L67 18" fill="#ffd700"/>
<path d="M38 34 L45 24 L52 36" fill="#c9a0f5"/>
<path d="M82 34 L75 24 L68 36" fill="#c9a0f5"/>
<circle cx="50" cy="46" r="4.5" fill="#4a3068"/>
<circle cx="70" cy="46" r="4.5" fill="#4a3068"/>
<path d="M54 58 Q60 64 66 58" stroke="#4a3068" stroke-width="2.2" fill="none"/>
"##;
const UNI_ADULT: &str = r##"
<ellipse cx="60" cy="86" rx="30" ry="26" fill="#e6d0ff"/>
<circle cx="60" cy="44" r="26" fill="#f2e4ff"/>
<path d="M60 17 L60 2 L68 15" fill="#ffd700"/>
<path d="M36 32 L44 22 L52 34" fill="#b58be0"/>
<path d="M84 32 L76 22 L68 34" fill="#b58be0"/>
<circle cx="49" cy="44" r="5" fill="#3b2456"/>
<circle cx="71" cy="44" r="5" fill="#3b2456"/>
<circle cx="50.5" cy="42.5" r="1.5" fill="#fff"/>
<circle cx="72.5" cy="42.5" r="1.5" fill="#fff"/>
<path d="M53 58 Q60 65 67 58" stroke="#3b2456" stroke-width="2.4" fill="none"/>
<path d="M28 86 Q14 82 18 70" stroke="#e6d0ff" stroke-width="8" stroke-linecap="round" fill="none"/>
<path d="M92 86 Q106 82 102 70" stroke="#e6d0ff" stroke-width="8" stroke-linecap="round" fill="none"/>
<path d="M44 18 Q60 4 76 18" stroke="#ffd700" stroke-width="3" fill="none"/>
<circle cx="88" cy="34" r="5" fill="#ffe97a"/>
<circle cx="96" cy="48" r="3" fill="#ffe97a"/>
"##;

const PENGUIN_EGG: &str = r##"
<ellipse cx="60" cy="70" rx="32" ry="40" fill="#e6f4ff" stroke="#6fa8d6" stroke-width="3"/>
<circle cx="50" cy="60" r="5" fill="#a9d1f2" opacity=".8"/>
<circle cx="70" cy="78" r="7" fill="#a9d1f2" opacity=".7"/>
<path d="M60 30 L60 22" stroke="#6fa8d6" stroke-width="3" stroke-linecap="round"/>
"##;
const PENGUIN_BABY: &str = r##"
<ellipse cx="60" cy="80" rx="26" ry="24" fill="#2f3b4a"/>
<ellipse cx="60" cy="80" rx="16" ry="18" fill="#f4f9ff"/>
<circle cx="60" cy="46" r="22" fill="#2f3b4a"/>
<ellipse cx="60" cy="52" rx="12" ry="10" fill="#f4f9ff"/>
<circle cx="52" cy="44" r="3.5" fill="#1a1a1a"/>
<circle cx="68" cy="44" r="3.5" fill="#1a1a1a"/>
<path d="M56 52 L60 58 L64 52 Z" fill="#ffb74d"/>
"##;
const PENGUIN_TEEN: &str = r##"
<ellipse cx="60" cy="82" rx="28" ry="26" fill="#26313f"/>
<ellipse cx="60" cy="82" rx="18" ry="20" fill="#f4f9ff"/>
<circle cx="60" cy="44" r="24" fill="#26313f"/>
<ellipse cx="60" cy="50" rx="13" ry="11" fill="#f4f9ff"/>
<circle cx="51" cy="42" r="4" fill="#111"/>
<circle cx="69" cy="42" r="4" fill="#111"/>
<path d="M55 51 L60 58 L65 51 Z" fill="#ffb74d"/>
<path d="M32 82 Q20 88 26 98" stroke="#26313f" stroke-width="7" stroke-linecap="round" fill="none"/>
"##;
const PENGUIN_ADULT: &str = r##"
<ellipse cx="60" cy="84" rx="30" ry="28" fill="#1f2a38"/>
<ellipse cx="60" cy="84" rx="20" ry="22" fill="#f4f9ff"/>
<circle cx="60" cy="42" r="26" fill="#1f2a38"/>
<ellipse cx="60" cy="49" rx="14" ry="12" fill="#f4f9ff"/>
<circle cx="50" cy="40" r="4.5" fill="#0d0d0d"/>
<circle cx="70" cy="40" r="4.5" fill="#0d0d0d"/>
<circle cx="51.5" cy="38.5" r="1.5" fill="#fff"/>
<circle cx="71.5" cy="38.5" r="1.5" fill="#fff"/>
<path d="M54 50 L60 58 L66 50 Z" fill="#ffb74d"/>
<path d="M28 84 Q14 90 18 102" stroke="#1f2a38" stroke-width="8" stroke-linecap="round" fill="none"/>
<path d="M92 84 Q106 90 102 102" stroke="#1f2a38" stroke-width="8" stroke-linecap="round" fill="none"/>
<path d="M46 16 L60 6 L74 16 L60 24 Z" fill="#ffd700"/>
"##;

const PANDA_EGG: &str = r##"
<ellipse cx="60" cy="70" rx="32" ry="40" fill="#f2f2f2" stroke="#bdbdbd" stroke-width="3"/>
<circle cx="50" cy="60" r="5" fill="#d9d9d9" opacity=".9"/>
<circle cx="70" cy="78" r="7" fill="#d9d9d9" opacity=".8"/>
<path d="M60 30 L60 22" stroke="#bdbdbd" stroke-width="3" stroke-linecap="round"/>
"##;
const PANDA_BABY: &str = r##"
<ellipse cx="60" cy="82" rx="26" ry="22" fill="#ffffff"/>
<circle cx="60" cy="48" r="23" fill="#ffffff"/>
<circle cx="38" cy="30" r="8" fill="#1f1f1f"/>
<circle cx="82" cy="30" r="8" fill="#1f1f1f"/>
<ellipse cx="50" cy="48" rx="6" ry="8" fill="#1f1f1f"/>
<ellipse cx="70" cy="48" rx="6" ry="8" fill="#1f1f1f"/>
<circle cx="50" cy="48" r="2" fill="#fff"/>
<circle cx="70" cy="48" r="2" fill="#fff"/>
<ellipse cx="60" cy="58" rx="4" ry="3" fill="#1f1f1f"/>
"##;
const PANDA_TEEN: &str = r##"
<ellipse cx="60" cy="84" rx="28" ry="24" fill="#ffffff"/>
<circle cx="60" cy="46" r="24" fill="#ffffff"/>
<circle cx="36" cy="28" r="9" fill="#1a1a1a"/>
<circle cx="84" cy="28" r="9" fill="#1a1a1a"/>
<ellipse cx="50" cy="46" rx="6.5" ry="8.5" fill="#1a1a1a"/>
<ellipse cx="70" cy="46" rx="6.5" ry="8.5" fill="#1a1a1a"/>
<circle cx="50" cy="46" r="2.2" fill="#fff"/>
<circle cx="70" cy="46" r="2.2" fill="#fff"/>
<ellipse cx="60" cy="57" rx="4.5" ry="3.5" fill="#1a1a1a"/>
"##;
const PANDA_ADULT: &str = r##"
<ellipse cx="60" cy="86" rx="30" ry="26" fill="#ffffff"/>
<circle cx="60" cy="44" r="26" fill="#ffffff"/>
<circle cx="34" cy="26" r="10" fill="#141414"/>
<circle cx="86" cy="26" r="10" fill="#141414"/>
<ellipse cx="49" cy="44" rx="7" ry="9" fill="#141414"/>
<ellipse cx="71" cy="44" rx="7" ry="9" fill="#141414"/>
<circle cx="49" cy="44" r="2.5" fill="#fff"/>
<circle cx="71" cy="44" r="2.5" fill="#fff"/>
<ellipse cx="60" cy="56" rx="5" ry="4" fill="#141414"/>
<path d="M28 86 Q14 92 18 104" stroke="#ffffff" stroke-width="8" stroke-linecap="round" fill="none"/>
<path d="M92 86 Q106 92 102 104" stroke="#ffffff" stroke-width="8" stroke-linecap="round" fill="none"/>
<path d="M40 78 Q60 90 80 78" stroke="#8bc34a" stroke-width="3" fill="none"/>
"##;

const SERVICE_NAME: &str = "ClassPoints";

/// 服务模式下 stdout 无效，println! 会 panic，统一走这里：写 server.log；控制台模式额外打印。
fn log_line(msg: &str) {
    use std::io::Write;
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let line = format!("[{}] {}", ts, msg);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("server.log")
    {
        let _ = writeln!(f, "{}", line);
    }
    if IS_CONSOLE.load(Ordering::Relaxed) {
        println!("{}", line);
    }
}

static IS_CONSOLE: AtomicBool = AtomicBool::new(false);

/// 把工作目录切到 exe 所在目录。
/// sc create 启动的服务默认工作目录是 C:\Windows\System32，
/// 不切的话 class_points.db / ip.txt / static 都会跑到 System32 去。
fn ensure_app_dir() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let _ = std::env::set_current_dir(dir);
        }
    }
}

/// 测试指定 IP:端口能否绑定（绑定后立即释放）
fn can_bind(ip: std::net::IpAddr, port: u16) -> bool {
    std::net::TcpListener::bind(std::net::SocketAddr::new(ip, port)).is_ok()
}

/// 判断端口在所有关键监听地址上是否都空闲。
/// Windows 下 0.0.0.0:P 与 127.0.0.1:P 可被不同进程同时绑定，
/// 仅探测 0.0.0.0 会漏掉回环被抢占的情况（本机页面打不开的根因），
/// 因此必须同时探测 127.0.0.1、[::1] 与局域网 IP。
fn port_is_usable(port: u16, lan_ip: &str, ipv6_ok: bool) -> bool {
    if !can_bind(std::net::Ipv4Addr::UNSPECIFIED.into(), port)
        || !can_bind(std::net::Ipv4Addr::LOCALHOST.into(), port)
    {
        return false;
    }
    if ipv6_ok && !can_bind(std::net::Ipv6Addr::LOCALHOST.into(), port) {
        return false;
    }
    if let Ok(addr) = lan_ip.parse::<std::net::IpAddr>() {
        if !addr.is_unspecified() && !can_bind(addr, port) {
            return false;
        }
    }
    true
}

/// 从首选端口起顺延探测可用端口并直接绑定；全部占用时由系统分配空闲端口兜底。
/// 返回 (已绑定监听器, 实际端口, 被跳过的端口列表)
async fn bind_available_port(
    start: u16,
    lan_ip: &str,
) -> (tokio::net::TcpListener, u16, Vec<u16>) {
    let ipv6_ok = can_bind(std::net::Ipv6Addr::LOCALHOST.into(), 0);
    let mut skipped = Vec::new();
    for offset in 0..port_config::PORT_SCAN_RANGE {
        let Some(port) = start.checked_add(offset) else {
            break;
        };
        if port == 0 {
            continue;
        }
        if !port_is_usable(port, lan_ip, ipv6_ok) {
            skipped.push(port);
            continue;
        }
        match tokio::net::TcpListener::bind(("0.0.0.0", port)).await {
            Ok(listener) => return (listener, port, skipped),
            Err(_) => skipped.push(port),
        }
    }
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0")
        .await
        .expect("无法绑定任何可用端口");
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    (listener, port, skipped)
}

async fn run_server(mut shutdown_rx: watch::Receiver<bool>) {
    std::fs::create_dir_all("static/avatars").ok();
    std::fs::create_dir_all("static/uploads").ok();

    let conn = init_db();
    let ip = std::env::var("CLASS_POINTS_IP")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| local_ip_address::local_ip().map(|i| i.to_string()).ok())
        .unwrap_or_else(|| "127.0.0.1".into());
    let start_port = port_config::env_port().unwrap_or(port_config::DEFAULT_PORT);

    // 先探测并绑定可用端口，再写 ip.txt / port.txt，确保对外公布的一定是真实可用端口
    let (listener, port, skipped_ports) = bind_available_port(start_port, &ip).await;
    if !skipped_ports.is_empty() {
        log_line(&format!(
            "检测到 {} 个冲突端口，已自动顺延: {:?}",
            skipped_ports.len(),
            skipped_ports
        ));
    }

    let base_url = format!("http://{}:{}", ip, port);
    let ip_txt = format!(
        "局域网IP: {}\n端口: {}\n大屏展示: {}/display\n积分管理: {}/redeem\n管理后台: {}/admin\n报表: {}/report\n",
        ip, port, base_url, base_url, base_url, base_url
    );
    if let Err(e) = std::fs::write("ip.txt", &ip_txt) {
        log_line(&format!("写 ip.txt 失败: {}", e));
    }
    if let Err(e) = std::fs::write("port.txt", port.to_string()) {
        log_line(&format!("写 port.txt 失败: {}", e));
    }

    let state = AppState {
        db: Arc::new(Mutex::new(conn)),
        base_url: base_url.clone(),
        admin_sessions: Arc::new(Mutex::new(HashSet::new())),
        lock_sessions: Arc::new(Mutex::new(HashSet::new())),
    };

    let app = Router::new()
        .route("/", get(display_page))
        .route("/display", get(display_page))
        .route("/edit/:id", get(edit_page))
        .route("/admin", get(admin_page))
        .route("/manual", get(manual_page))
        .route("/api/admin/login", post(api_admin_login))
        .route("/api/admin/status", get(api_admin_status))
        .route("/api/admin/password", post(api_admin_change_password))
        .route("/api/admin/password_mode", post(api_admin_password_mode))
        .route("/api/admin/reset_password", post(api_admin_reset_password))
        .route("/report", get(report_page))
        .route("/qr", get(qr_redirect))
        .route("/qr/:id", get(qr_png))
        .route("/redeem", get(redeem_page))
        .route("/api/qr/site", get(site_qr_png))
        .route("/api/site_url", get(site_url))
        .route("/api/upgrade/check", get(api_upgrade_check))
        .route("/api/upgrade/install", post(api_upgrade_install))
        .route("/api/lock/status", get(api_lock_status))
        .route("/api/lock", post(api_lock_screen))
        .route("/api/lock/verify", post(api_lock_verify))
        .route("/api/lock/settings", post(api_lock_settings))
        .route("/api/backup/export", get(api_backup_export))
        .route("/api/backup/import", post(api_backup_import))
        .route("/api/students", get(api_students).post(api_add_student))
        .route("/api/students/import", post(api_import_students))
        .route("/api/students/:id", get(api_student_by_id).put(api_update_student).delete(api_delete_student))
        .route("/api/settings", get(api_get_settings))
        .route("/api/settings/class_name", post(api_set_class_name))
        .route("/api/settings/level_thresholds", post(api_set_level_thresholds))
        .route("/api/settings/auto_lock", post(api_set_auto_lock))
        .route("/api/classes", get(api_classes).post(api_add_class))
        .route("/api/classes/:id/switch", post(api_switch_class))
        .route("/api/classes/:id/rename", post(api_rename_class))
        .route("/api/classes/:id", delete(api_delete_class))
        .route("/api/semesters", get(api_semesters).post(api_open_semester))
        .route("/api/semesters/:id/rename", post(api_rename_semester))
        .route("/api/honor", get(api_honor))
        .route("/api/export/logs.csv", get(api_export_logs_csv))
        .route("/api/export/students.csv", get(api_export_students_csv))
        .route("/api/students/batch", post(api_batch_students))
        .route("/api/students/:id/add", post(api_add_points))
        .route("/api/students/:id/avatar", post(api_upload_avatar))
        .route("/api/students/:id/avatar/preset", post(api_set_avatar_preset))
        .route("/api/students/:id/pet", post(api_update_pet))
        .route("/api/pet_options", get(api_pet_options))
        .route("/api/batch_add", post(api_batch_add))
        .route("/api/rules", get(api_rules).post(api_add_rule))
        .route("/api/rules/presets", get(api_rule_presets))
        .route("/api/rules/presets/import", post(api_import_rule_presets))
        .route("/api/rules/:id", axum::routing::delete(api_delete_rule))
        .route("/api/deleted_items", get(api_deleted_items))
        .route("/api/deleted_items/:id/restore", post(api_restore_deleted_item))
        .route("/api/logs", get(api_logs))
        .route("/api/logs/:id/undo", post(api_undo_log))
        .route("/api/logs/batch_undo", post(api_batch_undo_logs))
        .route("/api/logs/undo_latest", post(api_undo_latest_log))
        .route("/api/rewards", get(api_rewards).post(api_add_reward))
        .route("/api/rewards/presets", get(api_reward_presets))
        .route("/api/rewards/presets/import", post(api_import_reward_presets))
        .route("/api/rewards/:id", delete(api_delete_reward))
        .route("/api/rewards/:id/valid_days", post(api_update_reward_valid_days))
        .route("/api/redeem", post(api_redeem))
        .route("/api/redemptions", get(api_redemptions))
        .route("/api/redemptions/active", get(api_active_redemptions))
        .route("/api/redemptions/:id/use_date", post(api_set_redemption_use_date))
        .route("/api/redemptions/:id/use", post(api_use_redemption))
        .route("/api/redemptions/:id/undo", post(api_undo_redemption))
        .route("/api/report", get(api_report))
        .route("/api/week_gain", get(api_week_gain))
        .nest_service("/static", ServeDir::new("static"))
        .with_state(state.clone())
        // 鉴权中间件与登录接口共享同一份 admin_sessions（Arc 克隆）
        .layer(middleware::from_fn_with_state(state, admin_auth_middleware));

    let addr = listener.local_addr().unwrap_or_else(|_| {
        SocketAddr::new(std::net::Ipv4Addr::UNSPECIFIED.into(), port)
    });
    log_line("========================================");
    log_line(&format!("大屏展示页: {}/display", base_url));
    log_line(&format!("管理后台:   {}/admin", base_url));
    log_line(&format!("积分报表:   {}/report", base_url));
    log_line(&format!("积分管理:   {}/redeem", base_url));
    log_line(&format!("手机编辑:   {}/edit/<id>", base_url));
    log_line(&format!("监听:       {}", addr));
    log_line("========================================");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        // 收到 Stop/Shutdown 或 Ctrl+C 时，*rx 被置为 true
        while !*shutdown_rx.borrow() {
            if shutdown_rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await
    .unwrap();
}

fn service_main(_arguments: Vec<OsString>) {
    if let Err(e) = run_service() {
        log_line(&format!("服务运行失败: {:?}", e));
    }
}

fn run_service() -> windows_service::Result<()> {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let handler = move |control_event| -> ServiceControlHandlerResult {
        match control_event {
            ServiceControl::Stop | ServiceControl::Shutdown | ServiceControl::Preshutdown => {
                let _ = shutdown_tx.send(true);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };
    let status_handle = service_control_handler::register(SERVICE_NAME, handler)?;

    status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::ZERO,
        process_id: None,
    })?;
    log_line("ClassPoints 服务已启动");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("build tokio runtime");
    rt.block_on(run_server(shutdown_rx));

    status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::ZERO,
        process_id: None,
    })?;
    log_line("ClassPoints 服务已停止");
    Ok(())
}

windows_service::define_windows_service!(ffi_service_main, service_main);

fn run_console() {
    IS_CONSOLE.store(true, Ordering::Relaxed);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("build tokio runtime");
    rt.block_on(async {
        let (tx, rx) = watch::channel(false);
        let ctrl_tx = tx.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            log_line("收到 Ctrl+C，正在停止...");
            let _ = ctrl_tx.send(true);
        });
        run_server(rx).await;
    });
}

fn main() {
    ensure_app_dir();

    // 双击运行 / 传 --console 时按普通控制台程序跑，方便调试
    if std::env::args().any(|a| a == "--console") {
        run_console();
        return;
    }

    // 由 SCM 启动时 start 会阻塞直到服务停止；
    // 直接双击（非服务上下文）时返回 Err，回退到控制台模式。
    if let Err(e) = service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        log_line(&format!("未检测到服务管理器，按控制台模式运行: {:?}", e));
        run_console();
    }
}