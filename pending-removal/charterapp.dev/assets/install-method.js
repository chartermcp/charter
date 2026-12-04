(function () {
  var COOKIE = "charter_install";
  var MAX_AGE = 31536000;
  var METHODS = ["script", "brew", "container"];

  function readCookie() {
    var parts = document.cookie.split(";");
    for (var i = 0; i < parts.length; i++) {
      var part = parts[i].trim();
      if (part.indexOf(COOKIE + "=") === 0) {
        var value = part.slice(COOKIE.length + 1);
        if (METHODS.indexOf(value) !== -1) return value;
      }
    }
    return null;
  }

  function writeCookie(method) {
    document.cookie =
      COOKIE +
      "=" +
      method +
      "; Path=/; Max-Age=" +
      MAX_AGE +
      "; SameSite=Lax";
  }

  function selectMethod(method) {
    if (METHODS.indexOf(method) === -1) method = "script";
    writeCookie(method);

    var tabs = document.querySelectorAll('[role="tab"][data-install-method]');
    for (var t = 0; t < tabs.length; t++) {
      var tab = tabs[t];
      var on = tab.getAttribute("data-install-method") === method;
      tab.setAttribute("aria-selected", on ? "true" : "false");
      tab.tabIndex = on ? 0 : -1;
    }

    var panels = document.querySelectorAll("[data-install-panel]");
    for (var p = 0; p < panels.length; p++) {
      var panel = panels[p];
      panel.hidden = panel.getAttribute("data-install-method") !== method;
    }

    var leads = document.querySelectorAll("[data-install-lead]");
    for (var l = 0; l < leads.length; l++) {
      var lead = leads[l];
      lead.hidden = lead.getAttribute("data-install-method") !== method;
    }
  }

  function onTabClick(event) {
    var tab = event.target.closest('[role="tab"][data-install-method]');
    if (!tab) return;
    event.preventDefault();
    selectMethod(tab.getAttribute("data-install-method"));
    tab.focus();
  }

  function onTabKeydown(event) {
    var tab = event.target.closest('[role="tab"][data-install-method]');
    if (!tab) return;
    var list = tab.closest('[role="tablist"]');
    if (!list) return;
    var tabs = Array.prototype.slice.call(
      list.querySelectorAll('[role="tab"][data-install-method]')
    );
    var index = tabs.indexOf(tab);
    if (index < 0) return;

    var next = -1;
    if (event.key === "ArrowRight" || event.key === "ArrowDown") {
      next = (index + 1) % tabs.length;
    } else if (event.key === "ArrowLeft" || event.key === "ArrowUp") {
      next = (index - 1 + tabs.length) % tabs.length;
    } else if (event.key === "Home") {
      next = 0;
    } else if (event.key === "End") {
      next = tabs.length - 1;
    } else {
      return;
    }

    event.preventDefault();
    var method = tabs[next].getAttribute("data-install-method");
    selectMethod(method);
    tabs[next].focus();
  }

  function init() {
    var root = document.querySelector("[data-install-tabs]");
    if (!root) return;

    var fromCookie = readCookie();
    if (fromCookie) selectMethod(fromCookie);

    document.addEventListener("click", onTabClick);
    document.addEventListener("keydown", onTabKeydown);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }
})();
