// Corg's own script: the choice between following the system, light and
// dark, and opening the sidebar on a narrow screen. It is loaded in the head
// without "defer", so the choice is applied before the first paint.
(function () {
  "use strict";
  var root = document.documentElement;
  var KEY = "corg-theme";
  root.classList.add("js");

  function remembered() {
    try {
      var theme = localStorage.getItem(KEY);
      return theme === "light" || theme === "dark" ? theme : "system";
    } catch (error) {
      return "system";
    }
  }

  function apply(theme) {
    if (theme === "system") {
      root.removeAttribute("data-theme");
    } else {
      root.setAttribute("data-theme", theme);
    }
    var buttons = document.querySelectorAll("[data-theme-choice]");
    for (var i = 0; i < buttons.length; i++) {
      var chosen = buttons[i].getAttribute("data-theme-choice") === theme;
      buttons[i].setAttribute("aria-pressed", chosen ? "true" : "false");
    }
  }

  function closeSidebar(shell) {
    shell.removeAttribute("data-sidebar");
    var toggle = shell.querySelector(".sidebar-toggle");
    if (toggle) {
      toggle.setAttribute("aria-expanded", "false");
    }
  }

  apply(remembered());
  // The page's buttons do not exist yet when this first runs, and htmx
  // replaces them when it swaps in the next page.
  document.addEventListener("DOMContentLoaded", function () {
    apply(remembered());
  });
  document.addEventListener("htmx:afterSettle", function () {
    apply(remembered());
  });

  document.addEventListener("click", function (event) {
    var target = event.target instanceof Element ? event.target : null;
    if (!target) {
      return;
    }
    var choice = target.closest("[data-theme-choice]");
    if (choice) {
      var theme = choice.getAttribute("data-theme-choice");
      try {
        if (theme === "system") {
          localStorage.removeItem(KEY);
        } else {
          localStorage.setItem(KEY, theme);
        }
      } catch (error) {
        // The choice still holds for this page.
      }
      apply(theme);
      return;
    }
    var shell = document.getElementById("shell");
    if (!shell) {
      return;
    }
    var toggle = target.closest(".sidebar-toggle");
    if (toggle) {
      if (shell.getAttribute("data-sidebar") === "open") {
        closeSidebar(shell);
      } else {
        shell.setAttribute("data-sidebar", "open");
        toggle.setAttribute("aria-expanded", "true");
        var first = shell.querySelector(".sidebar a");
        if (first) {
          first.focus();
        }
      }
    } else if (target.closest(".scrim")) {
      closeSidebar(shell);
    }
  });

  document.addEventListener("keydown", function (event) {
    var shell = document.getElementById("shell");
    if (event.key === "Escape" && shell && shell.getAttribute("data-sidebar") === "open") {
      closeSidebar(shell);
      var toggle = shell.querySelector(".sidebar-toggle");
      if (toggle) {
        toggle.focus();
      }
    }
  });
})();
