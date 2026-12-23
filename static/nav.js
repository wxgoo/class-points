/* 全站统一顶部导航：换皮肤并在页面间保持同一主题 */
(function () {
  const KEY = 'classpoints_nav_theme';
  const THEMES = ['cloud', 'rainbow', 'star', 'lollipop', 'whale', 'rocket'];

  function apply(theme) {
    const nav = document.getElementById('cartoonNav');
    if (!nav) return;
    nav.dataset.theme = THEMES.indexOf(theme) >= 0 ? theme : 'lollipop';
  }

  function init() {
    let saved = null;
    try { saved = localStorage.getItem(KEY); } catch (e) {}
    apply(saved || 'lollipop');
  }

  window.randomTheme = function () {
    const nav = document.getElementById('cartoonNav');
    if (!nav) return;
    const others = THEMES.filter(function (t) { return t !== nav.dataset.theme; });
    const next = others[Math.floor(Math.random() * others.length)];
    apply(next);
    try { localStorage.setItem(KEY, next); } catch (e) {}
  };

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
  else init();
})();
