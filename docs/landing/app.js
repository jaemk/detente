// The landing page's install tabs and copy buttons.
(function () {
  var tabs = Array.from(document.querySelectorAll("[role=tab]"));

  function select(tab) {
    tabs.forEach(function (t) {
      var on = t === tab;
      t.setAttribute("aria-selected", String(on));
      t.tabIndex = on ? 0 : -1;
      document.getElementById(t.getAttribute("aria-controls")).hidden = !on;
    });
  }

  tabs.forEach(function (tab, i) {
    tab.addEventListener("click", function () { select(tab); });
    tab.addEventListener("keydown", function (e) {
      var step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      var next = tabs[(i + step + tabs.length) % tabs.length];
      select(next);
      next.focus();
    });
  });

  // Where the clipboard is refused, a selected text field and the old copy command.
  function copyBySelecting(text) {
    var field = document.createElement("textarea");
    field.value = text;
    field.style.position = "fixed";
    field.style.opacity = "0";
    document.body.appendChild(field);
    field.select();
    var copied = document.execCommand("copy");
    field.remove();
    return copied;
  }

  document.querySelectorAll("button.copy").forEach(function (button) {
    var timer;
    function say(copied) {
      button.textContent = copied ? "Copied" : "Not copied";
      clearTimeout(timer);
      timer = setTimeout(function () { button.textContent = "Copy"; }, 1500);
    }
    button.addEventListener("click", function () {
      var text = button.dataset.copy;
      var written = navigator.clipboard ? navigator.clipboard.writeText(text) : Promise.reject();
      written.then(
        function () { say(true); },
        function () { say(copyBySelecting(text)); button.focus(); }
      );
    });
  });
})();
