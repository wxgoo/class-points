/* 顶部导航「手机扫码进站」弹窗：局域网内手机扫码打开本站点 */
(function () {
  const CSS = `
  .sqr-mask{position:fixed;inset:0;z-index:99999;display:flex;align-items:center;justify-content:center;
    background:rgba(40,25,70,.52);backdrop-filter:blur(3px);padding:16px;font-family:"Comic Sans MS","Microsoft YaHei",sans-serif}
  .sqr-card{position:relative;background:#fff;border:5px solid #ffd6e8;border-radius:26px;padding:22px 26px 20px;
    text-align:center;box-shadow:0 14px 40px rgba(0,0,0,.25);max-width:360px;width:100%;color:#4a3b6b}
  .sqr-close{position:absolute;top:8px;right:12px;border:none;background:transparent;font-size:26px;
    color:#9b8db0;cursor:pointer;line-height:1}
  .sqr-close:hover{color:#ff6b9d}
  .sqr-title{margin:0 0 6px;font-size:21px;color:#ff6b9d;font-weight:bold}
  .sqr-sub{margin:0 0 14px;font-size:13px;color:#7d6f96;line-height:1.5}
  .sqr-img{width:230px;height:230px;border:2px solid #f0e4f7;border-radius:14px;background:#fff;display:block;margin:0 auto}
  .sqr-url-box{margin:14px 0 10px;padding:9px 12px;background:#fff7fb;border:2px dashed #ffc2d9;border-radius:12px;
    display:flex;align-items:center;gap:8px;justify-content:center;flex-wrap:wrap}
  .sqr-url{font-family:Consolas,Monaco,monospace;font-size:14px;font-weight:bold;color:#5a3d7a;word-break:break-all}
  .sqr-copy{border:none;border-radius:999px;padding:6px 14px;background:#ff6b9d;color:#fff;font-size:13px;
    font-weight:bold;cursor:pointer;font-family:inherit}
  .sqr-copy:hover{background:#f0558a}
  .sqr-tip{margin:8px 0 0;font-size:12px;color:#9b8db0;line-height:1.6}
  .sqr-err{color:#d9534f;font-size:13px;margin:12px 0}
  `;
  let overlay = null;

  function ensureStyle() {
    if (document.getElementById('sqr-style')) return;
    const s = document.createElement('style');
    s.id = 'sqr-style';
    s.textContent = CSS;
    document.head.appendChild(s);
  }

  function onKey(e) {
    if (e.key === 'Escape') close();
  }

  function close() {
    if (overlay) { overlay.remove(); overlay = null; }
    document.removeEventListener('keydown', onKey);
  }

  function showSiteQr() {
    ensureStyle();
    close();
    overlay = document.createElement('div');
    overlay.className = 'sqr-mask';
    overlay.innerHTML =
      '<div class="sqr-card" role="dialog" aria-label="手机扫码打开站点">' +
      '<button class="sqr-close" type="button" title="关闭">&times;</button>' +
      '<h3 class="sqr-title">📲 手机扫码打开站点</h3>' +
      '<p class="sqr-sub">手机与电脑连接同一局域网，扫码即可打开积分榜</p>' +
      '<img class="sqr-img" alt="站点二维码">' +
      '<div class="sqr-url-box"><span class="sqr-url">加载中...</span>' +
      '<button class="sqr-copy" type="button">复制地址</button></div>' +
      '<p class="sqr-tip">打不开时请检查手机与电脑是否同网段、防火墙是否放行；<br>实际地址以安装目录 ip.txt 为准</p>' +
      '</div>';
    document.body.appendChild(overlay);
    overlay.addEventListener('click', function (e) {
      if (e.target === overlay || e.target.classList.contains('sqr-close')) close();
    });
    document.addEventListener('keydown', onKey);

    const urlEl = overlay.querySelector('.sqr-url');
    const imgEl = overlay.querySelector('.sqr-img');
    const copyBtn = overlay.querySelector('.sqr-copy');

    fetch('/api/site_url', { cache: 'no-store' })
      .then(function (r) { if (!r.ok) throw new Error('HTTP ' + r.status); return r.text(); })
      .then(function (u) {
        urlEl.textContent = u.trim();
        imgEl.src = '/api/qr/site?t=' + Date.now();
        copyBtn.onclick = function () {
          const text = urlEl.textContent;
          const done = function () {
            copyBtn.textContent = '已复制 ✓';
            setTimeout(function () { copyBtn.textContent = '复制地址'; }, 1600);
          };
          if (navigator.clipboard && navigator.clipboard.writeText) {
            navigator.clipboard.writeText(text).then(done).catch(fallback);
          } else fallback();
          function fallback() {
            const ta = document.createElement('textarea');
            ta.value = text;
            ta.style.position = 'fixed';
            ta.style.opacity = '0';
            document.body.appendChild(ta);
            ta.select();
            try { document.execCommand('copy'); done(); } catch (err) {}
            ta.remove();
          }
        };
      })
      .catch(function () {
        urlEl.textContent = '获取地址失败';
        imgEl.outerHTML = '<div class="sqr-err">二维码加载失败，请刷新页面重试</div>';
        copyBtn.disabled = true;
      });
  }

  window.showSiteQr = showSiteQr;
})();
