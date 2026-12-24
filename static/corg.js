// Corg's own script: the choice between following the system, light and
// dark, opening the sidebar on a narrow screen, and putting a pasted or dropped
// file into the page's file entry. It is loaded in the head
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

  // Whether a file entry takes the file, by its "accept" list of types and
  // endings. An entry without a list takes every file.
  function accepts(entry, pasted) {
    var listed = (entry.getAttribute("accept") || "").toLowerCase().split(",");
    var name = pasted.name.toLowerCase();
    var type = pasted.type.toLowerCase();
    var any = true;
    for (var i = 0; i < listed.length; i++) {
      var one = listed[i].trim();
      if (!one) {
        continue;
      }
      any = false;
      if (one.charAt(0) === "." ? name.slice(-one.length) === one : one === type) {
        return true;
      }
    }
    return any;
  }

  // Puts the first of the files that the page's file entry takes into that
  // entry, as if the person had selected it, and says whether one was taken.
  // The person still presses the button. With several entries, the one in
  // the form that has the focus takes it.
  function take(given) {
    if (!given || given.length === 0 || typeof DataTransfer !== "function") {
      return false;
    }
    var entries = document.querySelectorAll('input[type="file"]');
    if (entries.length === 0) {
      return false;
    }
    var focused = document.activeElement ? document.activeElement.closest("form") : null;
    var entry = (focused && focused.querySelector('input[type="file"]')) || entries[0];
    var taken = null;
    for (var i = 0; i < given.length && !taken; i++) {
      if (accepts(entry, given[i])) {
        taken = given[i];
      }
    }
    if (!taken) {
      return false;
    }
    var files = new DataTransfer();
    files.items.add(taken);
    entry.files = files.files;
    entry.dispatchEvent(new Event("change", { bubbles: true }));
    entry.scrollIntoView({ block: "center" });
    entry.focus();
    return true;
  }

  // A copied image or PDF that is pasted anywhere on a page goes into the
  // page's file entry.
  document.addEventListener("paste", function (event) {
    if (event.clipboardData && take(event.clipboardData.files)) {
      event.preventDefault();
    }
  });

  // So does a file that is dropped anywhere on the page. While a file is
  // over a page that has a file entry, the entry is marked as the place it
  // goes to, and the browser does not open the file in place of the page.
  function carriesFiles(event) {
    var types = event.dataTransfer ? event.dataTransfer.types : null;
    if (!types || !document.querySelector('input[type="file"]')) {
      return false;
    }
    for (var i = 0; i < types.length; i++) {
      if (types[i] === "Files") {
        return true;
      }
    }
    return false;
  }

  document.addEventListener("dragover", function (event) {
    if (carriesFiles(event)) {
      event.preventDefault();
      event.dataTransfer.dropEffect = "copy";
      root.classList.add("dropping");
    }
  });

  document.addEventListener("dragleave", function (event) {
    // The pointer left the window, not only one part of the page.
    if (!event.relatedTarget) {
      root.classList.remove("dropping");
    }
  });

  document.addEventListener("drop", function (event) {
    root.classList.remove("dropping");
    if (carriesFiles(event)) {
      event.preventDefault();
      take(event.dataTransfer.files);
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
