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

  init();
})();
