//! 宠物图鉴：40 种原创卡通宠物，程序化生成 4 阶段 SVG（蛋 → 幼年 → 少年 → 成年）
//!
//! 前 6 种（cat/dog/dino/unicorn/penguin/panda）沿用主程序里的手绘常量，
//! 其余 34 种由本模块按配色 + 耳朵 / 尾巴 / 特征部位组合生成，全部为原创矢量图形。

pub struct PetMeta {
    pub key: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub emoji: &'static str,
}

#[derive(Clone, Copy)]
pub struct Spec {
    pub key: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub emoji: &'static str,
    pub body: &'static str,
    pub belly: &'static str,
    pub accent: &'static str,
    pub ears: &'static str,
    pub tail: &'static str,
    pub extra: &'static str,
}

/// 6 个经典伙伴 + 34 个新伙伴 = 40 种，均可在「领养弹窗」按分类挑选
pub const SPECS: &[Spec] = &[
    // ---- 原有 6 种（由 main.rs 手绘 SVG 渲染）----
    Spec { key: "cat", name: "猫咪", category: "萌宠", emoji: "🐱", body: "#f7c59f", belly: "#fff1e0", accent: "#e8894a", ears: "pointy", tail: "thin", extra: "none" },
    Spec { key: "dog", name: "小狗", category: "萌宠", emoji: "🐶", body: "#d9a066", belly: "#fbe9cf", accent: "#8b5a2b", ears: "floppy", tail: "round", extra: "none" },
    Spec { key: "penguin", name: "企鹅", category: "萌宠", emoji: "🐧", body: "#4a5568", belly: "#ffffff", accent: "#ffb347", ears: "none", tail: "none", extra: "beak" },
    Spec { key: "panda", name: "熊猫", category: "萌宠", emoji: "🐼", body: "#ffffff", belly: "#f4f4f4", accent: "#333333", ears: "round", tail: "round", extra: "none" },
    // ---- 萌宠 ----
    Spec { key: "rabbit", name: "兔子", category: "萌宠", emoji: "🐰", body: "#fff5f7", belly: "#ffffff", accent: "#ffb6c9", ears: "long", tail: "round", extra: "none" },
    Spec { key: "koala", name: "考拉", category: "萌宠", emoji: "🐨", body: "#a9b7c4", belly: "#e8eef3", accent: "#6d7c8a", ears: "round", tail: "none", extra: "none" },
    Spec { key: "bear", name: "小熊", category: "萌宠", emoji: "🐻", body: "#b07a4f", belly: "#f2d3b3", accent: "#f7e0c4", ears: "round", tail: "round", extra: "none" },
    Spec { key: "hedgehog", name: "小刺猬", category: "萌宠", emoji: "🦔", body: "#c9a27a", belly: "#f7e3c8", accent: "#6b4b2f", ears: "tiny", tail: "round", extra: "spikes" },
    Spec { key: "slime", name: "史莱姆", category: "萌宠", emoji: "🟢", body: "#8fe388", belly: "#dff7dc", accent: "#4fb35a", ears: "none", tail: "none", extra: "none" },
    Spec { key: "snowman", name: "雪宝", category: "萌宠", emoji: "⛄", body: "#ffffff", belly: "#e8f2ff", accent: "#ff8a3d", ears: "none", tail: "none", extra: "none" },
    // ---- 森林 ----
    Spec { key: "fox", name: "狐狸", category: "森林", emoji: "🦊", body: "#ff9a56", belly: "#fff1e0", accent: "#ffffff", ears: "pointy", tail: "fluff", extra: "none" },
    Spec { key: "tiger", name: "小老虎", category: "森林", emoji: "🐯", body: "#ffb347", belly: "#fff3d6", accent: "#5a3a1a", ears: "pointy", tail: "thin", extra: "stripes" },
    Spec { key: "lion", name: "小狮子", category: "森林", emoji: "🦁", body: "#f7b955", belly: "#fff0d0", accent: "#e8892b", ears: "round", tail: "thin", extra: "mane" },
    Spec { key: "monkey", name: "小猴", category: "森林", emoji: "🐵", body: "#b98256", belly: "#f5d9bf", accent: "#e9c7a8", ears: "round", tail: "long", extra: "none" },
    Spec { key: "deer", name: "小鹿", category: "森林", emoji: "🦌", body: "#d9a066", belly: "#fbe9cf", accent: "#8b5a2b", ears: "pointy", tail: "round", extra: "antler" },
    Spec { key: "squirrel", name: "松鼠", category: "森林", emoji: "🐿️", body: "#d98c4a", belly: "#ffe4c2", accent: "#8a5527", ears: "pointy", tail: "fluff", extra: "none" },
    Spec { key: "sheep", name: "小羊", category: "森林", emoji: "🐑", body: "#fffaf2", belly: "#ffe9ef", accent: "#d9b8c4", ears: "floppy", tail: "round", extra: "wool" },
    Spec { key: "owl", name: "猫头鹰", category: "森林", emoji: "🦉", body: "#b78a5c", belly: "#f3e2c7", accent: "#7a5632", ears: "tuft", tail: "round", extra: "beak" },
    Spec { key: "parrot", name: "鹦鹉", category: "森林", emoji: "🦜", body: "#4ecc7d", belly: "#d8ffe6", accent: "#ff8a3d", ears: "tuft", tail: "long", extra: "beak" },
    Spec { key: "bee", name: "小蜜蜂", category: "森林", emoji: "🐝", body: "#ffd23f", belly: "#fff3b0", accent: "#3b3b3b", ears: "antenna", tail: "spike", extra: "stripes" },
    Spec { key: "butterfly", name: "蝴蝶", category: "森林", emoji: "🦋", body: "#b07cff", belly: "#e9dcff", accent: "#ff8ec7", ears: "antenna", tail: "none", extra: "wing" },
    // ---- 农场 ----
    Spec { key: "pig", name: "小猪", category: "农场", emoji: "🐷", body: "#ffb3c6", belly: "#ffe0e8", accent: "#ff8fab", ears: "pointy", tail: "curl", extra: "snout" },
    Spec { key: "cow", name: "奶牛", category: "农场", emoji: "🐮", body: "#ffffff", belly: "#ffe9d6", accent: "#3d3d3d", ears: "floppy", tail: "thin", extra: "spots" },
    Spec { key: "frog", name: "青蛙", category: "农场", emoji: "🐸", body: "#7fd17f", belly: "#e3f7c8", accent: "#4ea34e", ears: "tiny", tail: "none", extra: "spots" },
    Spec { key: "turtle", name: "小乌龟", category: "农场", emoji: "🐢", body: "#8fd694", belly: "#e8f7d0", accent: "#4f8f5a", ears: "none", tail: "round", extra: "shell" },
    Spec { key: "elephant", name: "小象", category: "农场", emoji: "🐘", body: "#9fb4cc", belly: "#dbe6f2", accent: "#7088a3", ears: "round", tail: "thin", extra: "trunk" },
    // ---- 海洋 ----
    Spec { key: "dolphin", name: "海豚", category: "海洋", emoji: "🐬", body: "#7cc4f0", belly: "#e8f6ff", accent: "#3a8fd0", ears: "none", tail: "fin", extra: "fin" },
    Spec { key: "whale", name: "鲸鱼", category: "海洋", emoji: "🐳", body: "#6aa9e8", belly: "#e6f1ff", accent: "#2f6db5", ears: "none", tail: "fin", extra: "spout" },
    Spec { key: "octopus", name: "章鱼", category: "海洋", emoji: "🐙", body: "#ff8fab", belly: "#ffd0dc", accent: "#d94f7a", ears: "none", tail: "tentacle", extra: "none" },
    Spec { key: "crab", name: "小螃蟹", category: "海洋", emoji: "🦀", body: "#ff6b5a", belly: "#ffc9b8", accent: "#c83a2a", ears: "none", tail: "pincer", extra: "none" },
    Spec { key: "seal", name: "海豹", category: "海洋", emoji: "🦭", body: "#a9c3d9", belly: "#eef5fa", accent: "#6f8ba3", ears: "tiny", tail: "fin", extra: "none" },
    Spec { key: "shark", name: "小鲨鱼", category: "海洋", emoji: "🦈", body: "#7fa8c9", belly: "#eaf2f8", accent: "#4a6f8f", ears: "fins", tail: "fin", extra: "fin" },
    Spec { key: "jellyfish", name: "水母", category: "海洋", emoji: "🪼", body: "#c9a7ff", belly: "#efe2ff", accent: "#9a6bff", ears: "none", tail: "tentacle", extra: "none" },
    Spec { key: "starfish", name: "海星", category: "海洋", emoji: "⭐", body: "#ffb86b", belly: "#ffe3b8", accent: "#e88a2b", ears: "none", tail: "none", extra: "none" },
    // ---- 奇幻 ----
    Spec { key: "dino", name: "恐龙", category: "奇幻", emoji: "🦖", body: "#7ecb8f", belly: "#e3f7d6", accent: "#4a9a62", ears: "none", tail: "spike", extra: "none" },
    Spec { key: "unicorn", name: "独角兽", category: "奇幻", emoji: "🦄", body: "#ffd6f0", belly: "#ffffff", accent: "#c084fc", ears: "pointy", tail: "fluff", extra: "none" },
    Spec { key: "dragon", name: "小龙", category: "奇幻", emoji: "🐲", body: "#6fcf97", belly: "#d9f7e6", accent: "#f2a93b", ears: "horns", tail: "spike", extra: "wing" },
    Spec { key: "phoenix", name: "凤凰", category: "奇幻", emoji: "🔥", body: "#ff8b4a", belly: "#ffe0b8", accent: "#ffd166", ears: "tuft", tail: "fluff", extra: "beak" },
    Spec { key: "robot", name: "小机器人", category: "奇幻", emoji: "🤖", body: "#b8c7d9", belly: "#e8f0f8", accent: "#4fa8e0", ears: "antenna", tail: "none", extra: "none" },
    Spec { key: "alien", name: "外星宝宝", category: "奇幻", emoji: "👽", body: "#9be36b", belly: "#e0ffcf", accent: "#5fb83a", ears: "antenna", tail: "none", extra: "spots" },
];

pub fn all() -> &'static [Spec] {
    SPECS
}

pub fn exists(key: &str) -> bool {
    SPECS.iter().any(|s| s.key == key)
}

pub fn name_of(key: &str) -> &'static str {
    SPECS.iter().find(|s| s.key == key).map(|s| s.name).unwrap_or("宠物")
}

pub fn category_of(key: &str) -> &'static str {
    SPECS.iter().find(|s| s.key == key).map(|s| s.category).unwrap_or("萌宠")
}

/// 统一的 <svg> 外壳
pub fn wrap(inner: &str) -> String {
    format!(
        r##"<svg viewBox="0 0 120 120" xmlns="http://www.w3.org/2000/svg" class="pet-svg">{}</svg>"##,
        inner
    )
}

fn esc(v: &str) -> &str {
    v
}

pub fn svg(key: &str, stage: i32) -> String {
    let s = SPECS.iter().find(|s| s.key == key).unwrap_or(&SPECS[0]);
    if stage <= 0 {
        return wrap(&egg(s));
    }
    let inner = match s.key {
        "slime" => slime(s, stage),
        "snowman" => snowman(s, stage),
        "robot" => robot(s, stage),
        "starfish" => starfish(s, stage),
        _ => generic(s, stage),
    };
    wrap(&inner)
}

fn egg(s: &Spec) -> String {
    let (b, bl, ac) = (esc(s.body), esc(s.belly), esc(s.accent));
    format!(
        r##"<ellipse cx="60" cy="67" rx="30" ry="38" fill="{b}" stroke="{ac}" stroke-width="3"/>
<ellipse cx="60" cy="74" rx="19" ry="21" fill="{bl}" opacity=".8"/>
<path d="M42 56 l7 6 l-7 6 M72 50 l-7 6 l7 6 M52 86 l6 5 l-6 5" stroke="{ac}" stroke-width="2.6" fill="none" stroke-linecap="round" opacity=".75"/>
<circle cx="70" cy="70" r="4.5" fill="{ac}" opacity=".55"/><circle cx="48" cy="76" r="3" fill="{ac}" opacity=".5"/>
<path d="M60 29 L60 20" stroke="{ac}" stroke-width="3" stroke-linecap="round"/><circle cx="60" cy="17" r="4.5" fill="#ffd166"/>
<path d="M34 70 Q24 62 30 54" stroke="{ac}" stroke-width="2.6" fill="none" stroke-linecap="round" opacity=".6"/>"##,
        b = b, bl = bl, ac = ac
    )
}

fn generic(s: &Spec, stage: i32) -> String {
    let sc = match stage {
        1 => 0.76,
        2 => 0.92,
        _ => 1.0,
    };
    let (b, bl, ac) = (esc(s.body), esc(s.belly), esc(s.accent));
    let deco = match stage {
        1 => String::new(),
        2 => r##"<path d="M98 16 L100 22 L106 24 L100 26 L98 32 L96 26 L90 24 L96 22 Z" fill="#ffd166"/>"##.to_string(),
        _ => r##"<path d="M46 25 L48 11 L54 19 L60 8 L66 19 L72 11 L74 25 Z" fill="#ffd166" stroke="#f0a500" stroke-width="1.8" stroke-linejoin="round"/><circle cx="48" cy="9" r="2.4" fill="#ff8fab"/><circle cx="60" cy="6.5" r="2.4" fill="#6ec6ff"/><circle cx="72" cy="9" r="2.4" fill="#ff8fab"/><path d="M99 42 L101 48 L107 50 L101 52 L99 58 L97 52 L91 50 L97 48 Z" fill="#ffd166"/>"##.to_string(),
    };
    let tail = tail_svg(s.tail, b, bl, ac);
    let wings = match s.extra {
        "wing" => format!(
            r##"<path d="M44 72 Q12 52 16 90 Q28 100 46 90 Z" fill="{ac}" opacity=".9"/><path d="M76 72 Q108 52 104 90 Q92 100 74 90 Z" fill="{ac}" opacity=".9"/>"##,
            ac = ac
        ),
        "flame" => r##"<path d="M86 70 Q110 50 100 34 Q104 56 84 62 Z" fill="#ff7a45" opacity=".9"/>"##.to_string(),
        _ => String::new(),
    };
    let ears = ears_svg(s.ears, b, bl, ac);
    let back = match s.extra {
        "antler" => format!(
            r##"<path d="M48 34 L44 14 M44 23 L35 17 M44 19 L50 12 M72 34 L76 14 M76 23 L85 17 M76 19 L70 12" stroke="{ac}" stroke-width="4" stroke-linecap="round" fill="none"/>"##,
            ac = ac
        ),
        "spikes" => format!(
            r##"<path d="M32 44 L24 30 L40 36 Z M88 44 L96 30 L80 36 Z M24 66 L14 56 L28 56 Z M96 66 L106 56 L92 56 Z M28 88 L16 84 L30 78 Z M92 88 L104 84 L90 78 Z" fill="{ac}"/>"##,
            ac = ac
        ),
        "mane" => format!(r##"<circle cx="60" cy="54" r="31" fill="{ac}"/>"##, ac = ac),
        "wool" => format!(
            r##"<circle cx="38" cy="40" r="11" fill="{bl}"/><circle cx="60" cy="28" r="12" fill="{bl}"/><circle cx="82" cy="40" r="11" fill="{bl}"/><circle cx="34" cy="56" r="8" fill="{bl}"/><circle cx="86" cy="56" r="8" fill="{bl}"/>"##,
            bl = bl
        ),
        _ => String::new(),
    };
    let body_svg = if s.extra == "shell" {
        format!(
            r##"<ellipse cx="60" cy="84" rx="25" ry="21" fill="{b}"/><ellipse cx="60" cy="85" rx="24" ry="20" fill="{ac}"/><path d="M44 85 H76 M60 68 V102 M48 74 L72 96 M72 74 L48 96" stroke="{bl}" stroke-width="2" opacity=".55" fill="none"/>"##,
            b = b, ac = ac, bl = bl
        )
    } else {
        format!(
            r##"<ellipse cx="60" cy="84" rx="24" ry="20" fill="{b}"/><ellipse cx="60" cy="88" rx="14" ry="12" fill="{bl}"/>"##,
            b = b, bl = bl
        )
    };
    let feet = format!(
        r##"<ellipse cx="46" cy="104" rx="10" ry="6" fill="{b}"/><ellipse cx="74" cy="104" rx="10" ry="6" fill="{b}"/>"##,
        b = b
    );
    let head = if s.extra == "wool" {
        format!(
            r##"<circle cx="60" cy="52" r="23" fill="{b}"/><circle cx="48" cy="38" r="9" fill="{bl}"/><circle cx="60" cy="34" r="10" fill="{bl}"/><circle cx="72" cy="38" r="9" fill="{bl}"/>"##,
            b = b, bl = bl
        )
    } else {
        format!(r##"<circle cx="60" cy="52" r="23" fill="{b}"/>"##, b = b)
    };
    let front = extra_front(s.extra, b, bl, ac);
    let face = face_svg(s, stage);
    format!(
        r##"<g transform="translate(60 104) scale({sc}) translate(-60 -104)">{tail}{wings}{ears}{body}{feet}{back}{head}{front}{face}{deco}</g>"##,
        sc = sc, tail = tail, wings = wings, ears = ears, body = body_svg, feet = feet,
        back = back, head = head, front = front, face = face, deco = deco
    )
}

fn ears_svg(kind: &str, b: &str, bl: &str, ac: &str) -> String {
    match kind {
        "pointy" => format!(
            r##"<path d="M39 40 L42 14 L57 32 Z" fill="{b}"/><path d="M44 35 L45 22 L52 31 Z" fill="{bl}" opacity=".85"/><path d="M81 40 L78 14 L63 32 Z" fill="{b}"/><path d="M76 35 L75 22 L68 31 Z" fill="{bl}" opacity=".85"/>"##,
            b = b, bl = bl
        ),
        "round" => format!(
            r##"<circle cx="40" cy="34" r="10" fill="{b}"/><circle cx="80" cy="34" r="10" fill="{b}"/><circle cx="40" cy="34" r="5" fill="{ac}" opacity=".65"/><circle cx="80" cy="34" r="5" fill="{ac}" opacity=".65"/>"##,
            b = b, ac = ac
        ),
        "long" => format!(
            r##"<ellipse cx="45" cy="22" rx="6.5" ry="19" transform="rotate(-12 45 22)" fill="{b}"/><ellipse cx="75" cy="22" rx="6.5" ry="19" transform="rotate(12 75 22)" fill="{b}"/><ellipse cx="45" cy="23" rx="3" ry="12" transform="rotate(-12 45 23)" fill="{bl}"/><ellipse cx="75" cy="23" rx="3" ry="12" transform="rotate(12 75 23)" fill="{bl}"/>"##,
            b = b, bl = bl
        ),
        "floppy" => format!(
            r##"<ellipse cx="35" cy="48" rx="8" ry="16" transform="rotate(-18 35 48)" fill="{b}"/><ellipse cx="85" cy="48" rx="8" ry="16" transform="rotate(18 85 48)" fill="{b}"/><ellipse cx="35" cy="50" rx="4" ry="9" transform="rotate(-18 35 50)" fill="{ac}" opacity=".55"/><ellipse cx="85" cy="50" rx="4" ry="9" transform="rotate(18 85 50)" fill="{ac}" opacity=".55"/>"##,
            b = b, ac = ac
        ),
        "tiny" => format!(
            r##"<circle cx="41" cy="36" r="6" fill="{b}"/><circle cx="79" cy="36" r="6" fill="{b}"/><circle cx="41" cy="36" r="3" fill="{ac}" opacity=".6"/><circle cx="79" cy="36" r="3" fill="{ac}" opacity=".6"/>"##,
            b = b, ac = ac
        ),
        "horns" => format!(
            r##"<path d="M43 36 Q36 18 48 14 Q48 26 51 34 Z" fill="{ac}"/><path d="M77 36 Q84 18 72 14 Q72 26 69 34 Z" fill="{ac}"/><circle cx="40" cy="42" r="6" fill="{b}"/><circle cx="80" cy="42" r="6" fill="{b}"/>"##,
            b = b, ac = ac
        ),
        "fins" => format!(
            r##"<path d="M38 52 L18 40 L36 64 Z" fill="{ac}"/><path d="M82 52 L102 40 L84 64 Z" fill="{ac}"/>"##,
            ac = ac
        ),
        "antenna" => format!(
            r##"<path d="M52 34 Q46 20 40 14" stroke="{b}" stroke-width="4" fill="none" stroke-linecap="round"/><circle cx="40" cy="13" r="5" fill="{ac}"/><path d="M68 34 Q74 20 80 14" stroke="{b}" stroke-width="4" fill="none" stroke-linecap="round"/><circle cx="80" cy="13" r="5" fill="{ac}"/>"##,
            b = b, ac = ac
        ),
        "tuft" => format!(
            r##"<path d="M45 35 L43 18 L53 30 Z M56 31 L60 14 L64 31 Z M67 30 L77 18 L75 35 Z" fill="{ac}"/>"##,
            ac = ac
        ),
        _ => String::new(),
    }
}

fn tail_svg(kind: &str, b: &str, bl: &str, ac: &str) -> String {
    match kind {
        "fluff" => format!(
            r##"<ellipse cx="96" cy="78" rx="16" ry="14" fill="{b}"/><ellipse cx="104" cy="74" rx="9" ry="11" fill="{ac}"/>"##,
            b = b, ac = ac
        ),
        "thin" => format!(
            r##"<path d="M82 88 Q104 88 102 68 Q100 56 110 54" stroke="{b}" stroke-width="7" fill="none" stroke-linecap="round"/><circle cx="110" cy="54" r="5" fill="{ac}"/>"##,
            b = b, ac = ac
        ),
        "round" => format!(
            r##"<circle cx="95" cy="88" r="10" fill="{b}"/><circle cx="95" cy="88" r="5" fill="{ac}"/>"##,
            b = b, ac = ac
        ),
        "curl" => format!(
            r##"<path d="M82 86 Q104 88 100 72 Q96 60 106 58" stroke="{ac}" stroke-width="6" fill="none" stroke-linecap="round"/>"##,
            ac = ac
        ),
        "fin" => format!(
            r##"<path d="M82 80 Q104 64 108 82 Q98 96 82 90 Z" fill="{ac}"/>"##,
            ac = ac
        ),
        "tentacle" => format!(
            r##"<path d="M42 96 Q34 112 26 104 M60 100 Q60 114 52 112 M78 96 Q86 112 94 104 M88 92 Q104 102 102 110" stroke="{b}" stroke-width="7" fill="none" stroke-linecap="round"/>"##,
            b = b
        ),
        "pincer" => format!(
            r##"<circle cx="100" cy="72" r="11" fill="{b}"/><path d="M100 64 L112 60 L104 72 Z" fill="{ac}"/><circle cx="102" cy="92" r="10" fill="{b}"/><path d="M102 84 L114 82 L106 94 Z" fill="{ac}"/>"##,
            b = b, ac = ac
        ),
        "long" => format!(
            r##"<path d="M82 88 Q102 94 104 78 Q105 64 94 64 Q86 64 89 73" stroke="{b}" stroke-width="5.5" fill="none" stroke-linecap="round"/>"##,
            b = b
        ),
        "spike" => format!(
            r##"<path d="M82 92 L105 86 L95 80 L109 72 L86 74 Z" fill="{ac}"/>"##,
            ac = ac
        ),
        "lightning" => format!(
            r##"<path d="M84 80 L99 76 L93 86 L108 82 L96 98 L98 88 L83 92 Z" fill="#ffd166"/>"##,
        ),
        _ => String::new(),
    }
}

fn extra_front(extra: &str, b: &str, bl: &str, ac: &str) -> String {
    match extra {
        "stripes" => format!(
            r##"<path d="M41 78 Q60 70 79 78 M43 92 Q60 98 77 92" stroke="{ac}" stroke-width="5" fill="none" stroke-linecap="round" opacity=".85"/><path d="M51 34 L55 42 M60 31 L60 43 M69 34 L65 42" stroke="{ac}" stroke-width="3.2" stroke-linecap="round"/>"##,
            ac = ac
        ),
        "spots" => format!(
            r##"<circle cx="43" cy="80" r="5.5" fill="{ac}" opacity=".8"/><circle cx="75" cy="88" r="4.5" fill="{ac}" opacity=".8"/><circle cx="54" cy="96" r="3.5" fill="{ac}" opacity=".7"/><circle cx="70" cy="38" r="4" fill="{ac}" opacity=".7"/>"##,
            ac = ac
        ),
        "snout" => format!(
            r##"<ellipse cx="60" cy="63" rx="11" ry="8" fill="{bl}"/><circle cx="56" cy="63" r="2" fill="{ac}"/><circle cx="64" cy="63" r="2" fill="{ac}"/>"##,
            bl = bl, ac = ac
        ),
        "trunk" => format!(
            r##"<path d="M62 62 Q74 68 71 82 Q69 94 62 96" stroke="{b}" stroke-width="9" fill="none" stroke-linecap="round"/>"##,
            b = b
        ),
        "spout" => r##"<path d="M60 29 Q58 17 50 13 M60 29 Q62 17 70 13" stroke="#8fd3ff" stroke-width="4" fill="none" stroke-linecap="round"/><circle cx="47" cy="9" r="3" fill="#8fd3ff"/><circle cx="73" cy="9" r="3" fill="#8fd3ff"/>"##.to_string(),
        "fin" => format!(
            r##"<path d="M52 70 Q60 56 68 70 Z" fill="{ac}" opacity=".9"/>"##,
            ac = ac
        ),
        _ => String::new(),
    }
}

fn face_svg(s: &Spec, stage: i32) -> String {
    let (bl, ac) = (esc(s.belly), esc(s.accent));
    let eye_y: f32 = if s.extra == "snout" { 49.0 } else { 52.0 };
    let eye_r: f32 = if stage == 1 { 5.2 } else { 4.5 };
    let eyes = format!(
        r##"<circle cx="50" cy="{ey}" r="{er}" fill="#2d2438"/><circle cx="51.6" cy="{ey2}" r="1.6" fill="#fff"/><circle cx="70" cy="{ey}" r="{er}" fill="#2d2438"/><circle cx="71.6" cy="{ey2}" r="1.6" fill="#fff"/>"##,
        ey = eye_y, ey2 = eye_y - 1.6, er = eye_r
    );
    let blush = r##"<ellipse cx="40" cy="61" rx="5.5" ry="3.2" fill="#ff9eb5" opacity=".55"/><ellipse cx="80" cy="61" rx="5.5" ry="3.2" fill="#ff9eb5" opacity=".55"/>"##;
    let mouth = if s.extra == "beak" {
        format!(r##"<path d="M55 61 L60 70 L65 61 Z" fill="{ac}"/>"##, ac = ac)
    } else if s.extra == "trunk" {
        String::new()
    } else if s.extra == "snout" {
        format!(r##"<path d="M54 70 Q60 74 66 70" stroke="#2d2438" stroke-width="2" fill="none" stroke-linecap="round"/>"##)
    } else if s.extra == "spots" && s.key == "frog" {
        r##"<path d="M50 62 Q60 70 70 62" stroke="#2d2438" stroke-width="2.4" fill="none" stroke-linecap="round"/>"##.to_string()
    } else {
        format!(r##"<path d="M55 62 Q60 67 65 62" stroke="#2d2438" stroke-width="2.2" fill="none" stroke-linecap="round"/>"##)
    };
    let cheeks = if s.key == "frog" || s.key == "slime" {
        format!(r##"<ellipse cx="38" cy="62" rx="6.5" ry="3.6" fill="{bl}" opacity=".9"/><ellipse cx="82" cy="62" rx="6.5" ry="3.6" fill="{bl}" opacity=".9"/>"##, bl = bl)
    } else {
        String::new()
    };
    format!("{eyes}{blush}{cheeks}{mouth}")
}

// ---------------- 特殊造型 ----------------

fn slime(s: &Spec, stage: i32) -> String {
    let sc = match stage { 1 => 0.76, 2 => 0.92, _ => 1.0 };
    let (b, bl, ac) = (s.body, s.belly, s.accent);
    let deco = if stage >= 3 { r##"<path d="M46 25 L48 11 L54 19 L60 8 L66 19 L72 11 L74 25 Z" fill="#ffd166" stroke="#f0a500" stroke-width="1.8" stroke-linejoin="round"/>"## } else { "" };
    format!(
        r##"<g transform="translate(60 104) scale({sc}) translate(-60 -104)">
<path d="M24 104 Q21 68 60 44 Q99 68 96 104 Q60 111 24 104 Z" fill="{b}" opacity=".96"/>
<ellipse cx="44" cy="62" rx="11" ry="6" transform="rotate(-28 44 62)" fill="#fff" opacity=".5"/>
<circle cx="49" cy="68" r="5" fill="#2d2438"/><circle cx="50.8" cy="66.4" r="1.7" fill="#fff"/>
<circle cx="71" cy="68" r="5" fill="#2d2438"/><circle cx="72.8" cy="66.4" r="1.7" fill="#fff"/>
<ellipse cx="38" cy="78" rx="6" ry="3.4" fill="{bl}" opacity=".8"/><ellipse cx="82" cy="78" rx="6" ry="3.4" fill="{bl}" opacity=".8"/>
<path d="M54 78 Q60 84 66 78" stroke="#2d2438" stroke-width="2.2" fill="none" stroke-linecap="round"/>
<circle cx="58" cy="56" r="4" fill="{ac}" opacity=".35"/><circle cx="67" cy="60" r="2.6" fill="{ac}" opacity=".35"/>{deco}</g>"##,
        sc = sc, b = b, bl = bl, ac = ac, deco = deco
    )
}

fn snowman(s: &Spec, stage: i32) -> String {
    let sc = match stage { 1 => 0.74, 2 => 0.9, _ => 1.0 };
    let deco = if stage >= 3 { r##"<path d="M46 25 L48 11 L54 19 L60 8 L66 19 L72 11 L74 25 Z" fill="#ffd166" stroke="#f0a500" stroke-width="1.8" stroke-linejoin="round"/>"## } else { "" };
    format!(
        r##"<g transform="translate(60 104) scale({sc}) translate(-60 -104)">
<path d="M36 74 L12 62 M12 62 L6 56 M12 62 L10 70 M84 74 L108 62 M108 62 L114 56 M108 62 L110 70" stroke="#8a5527" stroke-width="3.5" stroke-linecap="round" fill="none"/>
<circle cx="60" cy="86" r="24" fill="#ffffff" stroke="#dbe9f7" stroke-width="2"/>
<circle cx="60" cy="52" r="20" fill="#ffffff" stroke="#dbe9f7" stroke-width="2"/>
<path d="M40 66 Q60 76 80 66 L80 73 Q60 83 40 73 Z" fill="#ff6b6b"/>
<circle cx="53" cy="48" r="3.2" fill="#2d2438"/><circle cx="67" cy="48" r="3.2" fill="#2d2438"/>
<path d="M60 52 L74 56 L60 59 Z" fill="{ac}"/>
<path d="M50 62 Q60 68 70 62" stroke="#2d2438" stroke-width="2" fill="none" stroke-linecap="round"/>
<circle cx="60" cy="82" r="3" fill="#5a3d7a"/><circle cx="60" cy="92" r="3" fill="#5a3d7a"/>
<ellipse cx="42" cy="78" rx="10" ry="6" fill="#8fd3ff" opacity=".85"/><ellipse cx="78" cy="78" rx="10" ry="6" fill="#8fd3ff" opacity=".85"/>{deco}</g>"##,
        sc = sc, ac = s.accent, deco = deco
    )
}

fn robot(s: &Spec, stage: i32) -> String {
    let sc = match stage { 1 => 0.78, 2 => 0.92, _ => 1.0 };
    let (b, bl, ac) = (s.body, s.belly, s.accent);
    let deco = if stage >= 3 { r##"<path d="M46 25 L48 11 L54 19 L60 8 L66 19 L72 11 L74 25 Z" fill="#ffd166" stroke="#f0a500" stroke-width="1.8" stroke-linejoin="round"/>"## } else { "" };
    format!(
        r##"<g transform="translate(60 104) scale({sc}) translate(-60 -104)">
<path d="M60 28 L60 16" stroke="{b}" stroke-width="4" stroke-linecap="round"/><circle cx="60" cy="14" r="5" fill="{ac}"/>
<rect x="38" y="74" width="44" height="32" rx="10" fill="{b}"/>
<rect x="48" y="82" width="24" height="15" rx="4" fill="{bl}"/>
<circle cx="54" cy="90" r="2.6" fill="#52d17c"/><circle cx="60" cy="90" r="2.6" fill="#ffd166"/><circle cx="66" cy="90" r="2.6" fill="#ff6b6b"/>
<rect x="34" y="28" width="52" height="40" rx="12" fill="{b}"/>
<rect x="41" y="37" width="38" height="22" rx="8" fill="#2d3b52"/>
<circle cx="52" cy="48" r="4.5" fill="#7fe3ff"/><circle cx="68" cy="48" r="4.5" fill="#7fe3ff"/>
<circle cx="53.4" cy="46.6" r="1.5" fill="#fff"/><circle cx="69.4" cy="46.6" r="1.5" fill="#fff"/>
<path d="M54 55 H66" stroke="#7fe3ff" stroke-width="2.4" stroke-linecap="round"/>
<rect x="30" y="42" width="6" height="12" rx="3" fill="{ac}"/><rect x="84" y="42" width="6" height="12" rx="3" fill="{ac}"/>{deco}</g>"##,
        sc = sc, b = b, bl = bl, ac = ac, deco = deco
    )
}

fn starfish(s: &Spec, stage: i32) -> String {
    let sc = match stage { 1 => 0.78, 2 => 0.92, _ => 1.0 };
    let (b, ac) = (s.body, s.accent);
    let deco = if stage >= 3 { r##"<path d="M46 25 L48 11 L54 19 L60 8 L66 19 L72 11 L74 25 Z" fill="#ffd166" stroke="#f0a500" stroke-width="1.8" stroke-linejoin="round"/>"## } else { "" };
    format!(
        r##"<g transform="translate(60 104) scale({sc}) translate(-60 -104)">
<path d="M60 24 L70 50 L98 54 L77 73 L83 101 L60 86 L37 101 L43 73 L22 54 L50 50 Z" fill="{b}" stroke="{ac}" stroke-width="2.5" stroke-linejoin="round"/>
<circle cx="51" cy="64" r="4.5" fill="#2d2438"/><circle cx="52.4" cy="62.6" r="1.5" fill="#fff"/>
<circle cx="69" cy="64" r="4.5" fill="#2d2438"/><circle cx="70.4" cy="62.6" r="1.5" fill="#fff"/>
<path d="M54 74 Q60 79 66 74" stroke="#2d2438" stroke-width="2.2" fill="none" stroke-linecap="round"/>
<circle cx="60" cy="42" r="3.5" fill="{ac}" opacity=".6"/><circle cx="44" cy="60" r="2.6" fill="{ac}" opacity=".5"/><circle cx="76" cy="60" r="2.6" fill="{ac}" opacity=".5"/><circle cx="50" cy="92" r="2.6" fill="{ac}" opacity=".5"/><circle cx="70" cy="92" r="2.6" fill="{ac}" opacity=".5"/>{deco}</g>"##,
        sc = sc, b = b, ac = ac, deco = deco
    )
}
