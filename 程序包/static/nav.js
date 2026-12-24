/* 全站统一顶部导航：换皮肤同时切换顶部导航与页面主体，并在页面间保持同一主题 */
(function () {
  const KEY = 'classpoints_nav_theme';
  const TOKEN_KEY = 'cp_admin_token';
  const THEMES = ['cloud', 'rainbow', 'star', 'lollipop', 'whale', 'rocket'];

  function apply(theme) {
    const t = THEMES.indexOf(theme) >= 0 ? theme : 'lollipop';
    if (document.body) document.body.dataset.theme = t;
    const nav = document.getElementById('cartoonNav');
    if (nav) nav.dataset.theme = t;
  }

  function init() {
    let saved = null;
    try { saved = localStorage.getItem(KEY); } catch (e) {}
    apply(saved || 'lollipop');
  }

  window.randomTheme = function () {
    const cur = document.body ? document.body.dataset.theme : '';
    const others = THEMES.filter(function (t) { return t !== cur; });
    const next = others[Math.floor(Math.random() * others.length)];
    apply(next);
    try { localStorage.setItem(KEY, next); } catch (e) {}
  };

  window.showDonate = function () {
    const mask = document.getElementById('donateMask');
    if (mask) mask.style.display = 'flex';
  };
  window.closeDonate = function () {
    const mask = document.getElementById('donateMask');
    if (mask) mask.style.display = 'none';
  };
  window.toggleDonateQr = function (img) {
    if (!img) return;
    const zoomed = img.dataset.zoom === '1';
    img.dataset.zoom = zoomed ? '0' : '1';
    img.style.width = zoomed ? '' : 'min(320px,76vw)';
    img.style.height = zoomed ? '' : 'min(320px,76vw)';
  };

  // ---------- Gitee 远程升级 ----------
  let upgradeInfo = null;
  function setStatus(text, cls) {
    const el = document.getElementById('upgradeStatus');
    if (!el) return;
    el.textContent = text;
    el.className = 'upgrade-status' + (cls ? ' ' + cls : '');
  }
  function getToken() {
    try { return sessionStorage.getItem(TOKEN_KEY) || ''; } catch (e) { return ''; }
  }
  function setToken(t) {
    try { sessionStorage.setItem(TOKEN_KEY, t); } catch (e) {}
  }

  window.showUpgrade = function () {
    const mask = document.getElementById('upgradeMask');
    if (mask) mask.style.display = 'flex';
    window.checkUpgrade(false);
  };
  window.closeUpgrade = function () {
    const mask = document.getElementById('upgradeMask');
    if (mask) mask.style.display = 'none';
  };

  window.checkUpgrade = async function (force) {
    const btn = document.getElementById('upgradeDoBtn');
    const latest = document.getElementById('upgradeLatest');
    const notes = document.getElementById('upgradeNotes');
    if (btn) btn.disabled = true;
    if (latest) latest.textContent = '检查中…';
    setStatus('正在连接 Gitee 检查最新版本…', '');
    try {
      const r = await fetch('/api/upgrade/check' + (force ? '?force=1' : ''), { cache: 'no-store' });
      const j = await r.json();
      upgradeInfo = j;
      if (!j.ok) {
        if (latest) latest.textContent = '获取失败';
        setStatus((j.error || '无法连接 Gitee') + '；可点击下方「Gitee Release」手动下载。', 'error');
        if (notes) notes.textContent = '';
        return;
      }
      if (latest) latest.textContent = 'v' + j.latest;
      if (j.need_update) {
        setStatus('发现新版本 v' + j.latest + '，点击下方「立即升级」自动下载并安装（学生数据保留）。', 'ok');
        if (btn) btn.disabled = false;
      } else {
        setStatus('当前已是最新版本 v' + j.current + '，无需升级。', 'ok');
        if (btn) btn.disabled = true;
      }
      if (notes) {
        notes.textContent = (j.release_name ? '【' + j.release_name + '】\n' : '') + (j.body || '').trim();
      }
    } catch (e) {
      setStatus('检查失败：' + e.message + '；请确认网络可访问 Gitee。', 'error');
      if (latest) latest.textContent = '获取失败';
    }
  };

  window.upgradeLogin = async function () {
    const input = document.getElementById('upgradePwd');
    const pwd = input ? input.value : '';
    if (!pwd) { setStatus('请输入管理密码。', 'error'); return; }
    try {
      const r = await fetch('/api/admin/login', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ password: pwd })
      });
      if (!r.ok) { setStatus('管理密码错误，请重试。', 'error'); return; }
      const j = await r.json();
      setToken(j.token);
      if (input) input.value = '';
      const auth = document.getElementById('upgradeAuth');
      if (auth) auth.style.display = 'none';
      window.doUpgrade();
    } catch (e) {
      setStatus('登录失败：' + e.message, 'error');
    }
  };

  window.doUpgrade = async function () {
    const btn = document.getElementById('upgradeDoBtn');
    const auth = document.getElementById('upgradeAuth');
    if (!upgradeInfo || !upgradeInfo.need_update) return;
    const token = getToken();
    if (btn) btn.disabled = true;
    setStatus('正在从 Gitee 下载安装包并启动升级，请稍候…', '');
    try {
      const headers = {};
      if (token) headers['X-Admin-Token'] = token;
      const r = await fetch('/api/upgrade/install', { method: 'POST', headers: headers });
      if (r.status === 401) {
        if (auth) auth.style.display = 'flex';
        setStatus('升级需要管理员权限，请输入管理密码后继续。', 'error');
        return;
      }
      const j = await r.json();
      if (!j.ok) {
        setStatus('升级失败：' + (j.message || '未知错误'), 'error');
        return;
      }
      if (auth) auth.style.display = 'none';
      setStatus(j.message || '已开始升级，服务将自动重启。', 'ok');
      // 服务重启后版本变化即自动刷新页面
      let tries = 0;
      const timer = setInterval(async function () {
        tries++;
        try {
          const cr = await fetch('/api/upgrade/check?force=1', { cache: 'no-store' });
          const cj = await cr.json();
          if (cj.ok && cj.current === upgradeInfo.latest) {
            clearInterval(timer);
            setStatus('升级完成，正在刷新页面…', 'ok');
            setTimeout(function () { location.reload(); }, 1200);
          }
        } catch (e) {}
        if (tries >= 20) clearInterval(timer);
      }, 2000);
    } catch (e) {
      setStatus('升级请求失败：' + e.message, 'error');
    }
  };

  // ---------- 班级切换（所有页面顶部导航共用） ----------
  function escHtml(s) {
    return String(s == null ? '' : s).replace(/[&<>"']/g, function (c) {
      return ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c];
    });
  }
  async function initClassSwitch() {
    const nav = document.getElementById('cartoonNav');
    if (!nav) return;
    try {
      const d = await (await fetch('/api/classes', { cache: 'no-store' })).json();
      if (!d || !d.classes || !d.classes.length) return;
      const sel = document.createElement('select');
      sel.id = 'navClassSel';
      sel.className = 'nav-class';
      sel.title = '切换班级（各班名单与积分独立）';
      sel.innerHTML = d.classes.map(function (c) {
        return '<option value="' + c.id + '"' + (c.id === d.current_id ? ' selected' : '') + '>🏫 ' + escHtml(c.name) + '（' + c.student_count + '人）</option>';
      }).join('') + '<option value="__new__">＋ 新建班级…</option>';
      sel.addEventListener('change', async function () {
        const cur = String(d.current_id);
        if (sel.value === '__new__') {
          const name = prompt('请输入新班级名称（如：五年级三班）');
          if (!name || !name.trim()) { sel.value = cur; return; }
          try {
            const r = await fetch('/api/classes', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name: name.trim() }) });
            if (!r.ok) { alert('新建班级失败：名称已存在或不能为空'); sel.value = cur; return; }
            const j = await r.json();
            await fetch('/api/classes/' + j.id + '/switch', { method: 'POST' });
            location.reload();
          } catch (e) { alert('新建班级失败：' + e.message); sel.value = cur; }
          return;
        }
        try {
          const r = await fetch('/api/classes/' + sel.value + '/switch', { method: 'POST' });
          if (r.ok) { location.reload(); } else { alert('切换班级失败'); sel.value = cur; }
        } catch (e) { alert('切换班级失败：' + e.message); sel.value = cur; }
      });
      nav.insertBefore(sel, nav.firstChild);
    } catch (e) {}
  }

  // ---------- 锁屏保护（手动 + 无操作自动锁屏） ----------
  const LOCK_TOKEN_KEY = 'cp_lock_token';
  let lockHoldUntil = 0;
  let autoLockMin = 0, idleTimer = null;
  function showLockMask() {
    const mask = document.getElementById('lockMask');
    if (mask) mask.style.display = 'flex';
    const pwd = document.getElementById('lockPwd');
    if (pwd) { pwd.value = ''; setTimeout(function () { pwd.focus(); }, 50); }
    const msg = document.getElementById('lockMsg');
    if (msg) msg.textContent = '';
  }
  function hideLockMask() {
    const mask = document.getElementById('lockMask');
    if (mask) mask.style.display = 'none';
  }
  window.showLock = async function () {
    lockHoldUntil = Date.now() + 4000;
    try {
      await fetch('/api/lock', { method: 'POST' });
      try { sessionStorage.removeItem(LOCK_TOKEN_KEY); } catch (e) {}
    } catch (e) {}
    showLockMask();
  };
  window.checkLockStatus = async function () {
    try {
      const r = await fetch('/api/lock/status', { cache: 'no-store' });
      const j = await r.json();
      const mask = document.getElementById('lockMask');
      if (j.locked) {
        if (mask && mask.style.display !== 'flex') showLockMask();
      } else if (mask && mask.style.display === 'flex' && Date.now() > lockHoldUntil) {
        // 其他页面已解锁：同步隐藏遮罩
        hideLockMask();
      }
    } catch (e) {}
  };
  window.doUnlock = async function () {
    const input = document.getElementById('lockPwd');
    const msg = document.getElementById('lockMsg');
    const pwd = input ? input.value.trim() : '';
    if (!pwd) { if (msg) msg.textContent = '请输入解锁密码'; return; }
    try {
      const r = await fetch('/api/lock/verify', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ password: pwd })
      });
      if (!r.ok) {
        if (msg) msg.textContent = '密码不正确，请重试';
        if (input) input.value = '';
        return;
      }
      const j = await r.json();
      try { sessionStorage.setItem(LOCK_TOKEN_KEY, j.token); } catch (e) {}
      lockHoldUntil = 0;
      hideLockMask();
      if (input) input.value = '';
      scheduleIdle();
    } catch (e) {
      if (msg) msg.textContent = '解锁失败：' + e.message;
    }
  };

  // 自动锁屏：无操作 N 分钟后自动上锁（0 = 关闭）
  function scheduleIdle() {
    if (idleTimer) { clearTimeout(idleTimer); idleTimer = null; }
    if (!autoLockMin) return;
    idleTimer = setTimeout(async function () {
      const mask = document.getElementById('lockMask');
      if (mask && mask.style.display === 'flex') { scheduleIdle(); return; }
      lockHoldUntil = Date.now() + 4000;
      try {
        await fetch('/api/lock', { method: 'POST' });
        try { sessionStorage.removeItem(LOCK_TOKEN_KEY); } catch (e) {}
      } catch (e) {}
      showLockMask();
      const msg = document.getElementById('lockMsg');
      if (msg) msg.textContent = '已无操作 ' + autoLockMin + ' 分钟，自动锁屏';
      scheduleIdle();
    }, autoLockMin * 60000);
  }
  async function loadAutoLockSetting() {
    try {
      const s = await (await fetch('/api/settings', { cache: 'no-store' })).json();
      autoLockMin = Number(s.auto_lock_minutes) || 0;
      scheduleIdle();
    } catch (e) {}
  }

  document.addEventListener('DOMContentLoaded', function () {
    ['donateMask', 'upgradeMask'].forEach(function (id) {
      const mask = document.getElementById(id);
      if (mask) {
        mask.addEventListener('click', function (e) {
          if (e.target === mask) mask.style.display = 'none';
        });
      }
    });
    const pwd = document.getElementById('upgradePwd');
    if (pwd) {
      pwd.addEventListener('keydown', function (e) {
        if (e.key === 'Enter') window.upgradeLogin();
      });
    }
    const lockPwd = document.getElementById('lockPwd');
    if (lockPwd) {
      lockPwd.addEventListener('keydown', function (e) {
        if (e.key === 'Enter') window.doUnlock();
      });
    }
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Escape') {
        const lm = document.getElementById('lockMask');
        if (lm && lm.style.display === 'flex') return; // 锁屏时禁止 Esc 关闭
        window.closeDonate();
        window.closeUpgrade();
      }
    });
    // 任意操作重置自动锁屏计时
    ['pointerdown', 'keydown', 'wheel', 'touchstart'].forEach(function (ev) {
      document.addEventListener(ev, function () { if (autoLockMin) scheduleIdle(); }, true);
    });
    initClassSwitch();
    loadAutoLockSetting();
  });

  init();
  window.checkLockStatus();
  setInterval(function () { window.checkLockStatus(); }, 8000);
})();
