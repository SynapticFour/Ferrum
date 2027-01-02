// SPDX-License-Identifier: Apache-2.0
// Loaded by cBioPortal itself, by its setting custom_js_urls (README.md). In its tables cBioPortal
// shows a column of one's own as plain text. This turns the text that add_reads_links.py wrote,
// "[Show reads](address)", into a link, and nothing else: only for the folder this file lies in.
(() => {
  "use strict";
  const viewer = document.currentScript.src.replace(/[^/]*$/, "");
  const text = /^\[([^\]]{1,40})\]\((\S+)\)$/;

  // React keeps the text it wrote and uses the same cell for another row after sorting. So the text
  // is hidden and not taken away, and the link follows it.
  function change(cell) {
    const found = cell.childElementCount === 0 && text.exec(cell.textContent.trim());
    const address = found && found[2].startsWith(viewer + "#reads=") ? found[2] : "";
    const next = cell.nextElementSibling;
    const old = next && next.matches("a[data-reads]") ? next : null;
    if (address === (old ? old.href : "")) return;
    if (old) old.remove();
    cell.style.display = address ? "none" : "";
    if (!address) return;
    const a = document.createElement("a");
    Object.assign(a, { href: address, target: "_blank", rel: "noopener noreferrer", textContent: found[1] });
    a.dataset.reads = "1";
    cell.after(a);
  }

  const look = () => document.querySelectorAll("td div").forEach(change);
  let waiting = false;
  new MutationObserver(() => {
    if (waiting) return;
    waiting = true;
    requestAnimationFrame(() => { waiting = false; look(); });
  }).observe(document.documentElement, { childList: true, subtree: true, characterData: true });
})();
