/* 第六轮界面层：在第五轮页面上切到第三套皮肤 lang=f（纯 Fluent，无舞台元素）。必须在 app.js 之前运行，让它读到这个参数。 */
(function () {
  'use strict';
  if (!/(^|[#&])lang=/.test(location.hash)) location.hash = (location.hash ? location.hash + '&' : '#') + 'lang=f';
})();
