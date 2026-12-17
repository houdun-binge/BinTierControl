/* 首屏防闪：在主样式表生效前把已保存的主题写到根元素上。
 * 逻辑与 src/theme.ts 的 readStored 保持一致；跟随系统时不写属性，
 * 让 CSS 的 prefers-color-scheme 媒体查询自己生效。 */
(function () {
  try {
    var v = localStorage.getItem('bintier.theme') || localStorage.getItem('bintier-theme');
    if (v === 'light' || v === 'dark') document.documentElement.setAttribute('data-theme', v);
  } catch (e) {
    /* 存储被禁用时按跟随系统处理 */
  }
})();