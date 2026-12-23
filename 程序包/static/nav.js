/* 全站统一顶部导航：换皮肤同时切换顶部导航与页面主体，并在页面间保持同一主题 */
(function () {
  const KEY = 'classpoints_nav_theme';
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

  document.addEventListener('DOMContentLoaded', function () {
    const mask = document.getElementById('donateMask');
    if (mask) {
      mask.addEventListener('click', function (e) {
        if (e.target === mask) window.closeDonate();
      });
    }
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Escape') window.closeDonate();
    });
  });

  init();
})();
