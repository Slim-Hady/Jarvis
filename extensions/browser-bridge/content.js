/**
 * Jarvis Browser Bridge — Content Script
 * Inspects visible clickable controls & readable text in the active tab,
 * and executes in-page clicks, typing, and scrolling cleanly.
 *
 * Security invariant (FR-11 / ADR-BB-03): Password inputs (`type="password"`)
 * are strictly ignored and never inspected or filled.
 */
(() => {
  if (window.__jarvisBridgeLoaded) return;
  window.__jarvisBridgeLoaded = true;

  const api = typeof browser !== "undefined" ? browser : chrome;

  function isVisible(el) {
    if (!el || el.offsetParent === null) {
      const style = window.getComputedStyle(el);
      if (!style || style.display === "none" || style.visibility === "hidden" || style.opacity === "0") {
        return false;
      }
      if (style.position !== "fixed" && style.position !== "sticky") {
        return false;
      }
    }
    const rect = el.getBoundingClientRect();
    return rect.width >= 8 && rect.height >= 8 && rect.bottom >= 0 && rect.top <= window.innerHeight + 600;
  }

  function extractLabel(el) {
    const aria = el.getAttribute("aria-label") || "";
    const title = el.getAttribute("title") || "";
    const placeholder = el.getAttribute("placeholder") || "";
    const text = (el.innerText || el.textContent || "").replace(/\s+/g, " ").trim();
    const testId = el.getAttribute("data-testid") || "";

    let label = aria || text || title || placeholder;
    if (!label && testId) {
      // Friendly cleanup e.g. "AppTabBar_Profile_Link" -> "Profile"
      label = testId
        .replace(/^AppTabBar_/i, "")
        .replace(/_Link$|_Button$/i, "")
        .replace(/[_-]+/g, " ")
        .trim();
    }
    return label.slice(0, 80).trim();
  }

  function collectInteractiveElements() {
    const selector = [
      "a[href]",
      "button",
      "[role='button']",
      "[role='link']",
      "[role='tab']",
      "[role='menuitem']",
      "input:not([type='password']):not([type='hidden'])",
      "textarea",
      "select"
    ].join(",");

    const nodes = Array.from(document.querySelectorAll(selector));
    const items = [];
    const seen = new Set();

    for (const el of nodes) {
      if (el.tagName === "INPUT" && (el.type || "").toLowerCase() === "password") continue;
      if (!isVisible(el)) continue;

      const label = extractLabel(el);
      if (!label) continue;

      const key = `${el.tagName}:${label.toLowerCase()}`;
      if (seen.has(key)) continue;
      seen.add(key);

      items.push({
        el,
        index: items.length + 1,
        tag: el.tagName.toLowerCase(),
        label,
        role: el.getAttribute("role") || el.tagName.toLowerCase(),
        testId: (el.getAttribute("data-testid") || "").toLowerCase(),
        href: (el.getAttribute("href") || "").toLowerCase()
      });

      if (items.length >= 60) break;
    }

    return items;
  }

  function findBestElement(items, target, index) {
    if (typeof index === "number" && index >= 1 && index <= items.length) {
      return items[index - 1];
    }
    const q = String(target || "").trim().toLowerCase();
    if (!q) return null;

    // 1. Exact label match (e.g. "Profile" === "profile")
    let match = items.find((i) => i.label.toLowerCase() === q);
    if (match) return match;

    // 2. Clean navigation/testid match (e.g. X/Twitter AppTabBar_Profile_Link)
    match = items.find(
      (i) => i.testId.includes(q) && (i.testId.includes("tabbar") || i.testId.includes("nav") || i.role === "link")
    );
    if (match) return match;

    // 3. Word-boundary match in label
    const words = q.split(/\s+/).filter(Boolean);
    match = items.find((i) => {
      const lower = i.label.toLowerCase();
      return words.every((w) => lower.includes(w));
    });
    if (match) return match;

    // 4. Fallback substring match on testId or href
    return items.find((i) => i.testId.includes(q) || i.href.includes(q)) || null;
  }

  function readPageText(maxChars) {
    const raw = (document.body && document.body.innerText) || "";
    const cleaned = raw.replace(/\s+/g, " ").trim();
    return cleaned.slice(0, maxChars || 1800);
  }

  function handleMessage(msg) {
    if (!msg || !msg.cmd) return Promise.resolve({ ok: false, error: "Invalid message" });

    if (msg.cmd === "inspect_dom") {
      const items = collectInteractiveElements();
      return Promise.resolve({
        ok: true,
        data: {
          elements: items.slice(0, 45).map(({ index, tag, label, role }) => ({
            index,
            tag,
            label,
            role
          })),
          page_excerpt: readPageText(450)
        }
      });
    }

    if (msg.cmd === "read_page") {
      return Promise.resolve({
        ok: true,
        data: {
          title: document.title,
          url: window.location.href,
          text: readPageText(msg.args && msg.args.max_chars ? msg.args.max_chars : 2500)
        }
      });
    }

    if (msg.cmd === "click") {
      const items = collectInteractiveElements();
      const target = msg.args && msg.args.target;
      const index = msg.args && msg.args.index;
      const found = findBestElement(items, target, index);
      if (!found) {
        return Promise.resolve({
          ok: false,
          error: `Could not find a visible "${target || index}" button or link on this page.`
        });
      }
      found.el.scrollIntoView({ behavior: "smooth", block: "center" });
      found.el.focus();
      found.el.click();
      return Promise.resolve({
        ok: true,
        data: { clicked: found.label, tag: found.tag }
      });
    }

    if (msg.cmd === "type_text") {
      const text = String((msg.args && msg.args.text) || "");
      const target = (msg.args && msg.args.target) || "";
      const submit = Boolean(msg.args && msg.args.submit);

      const inputs = Array.from(
        document.querySelectorAll("input:not([type='password']):not([type='hidden']), textarea, [contenteditable='true']")
      ).filter(isVisible);

      let el = document.activeElement;
      const activeValid =
        el &&
        el !== document.body &&
        !(el.tagName === "INPUT" && (el.type || "").toLowerCase() === "password");

      if (target) {
        const q = target.toLowerCase();
        const found = inputs.find((inp) => extractLabel(inp).toLowerCase().includes(q));
        if (found) el = found;
      } else if (!activeValid) {
        el = inputs[0] || null;
      }

      if (!el || (el.tagName === "INPUT" && (el.type || "").toLowerCase() === "password")) {
        return Promise.resolve({ ok: false, error: "No editable text field found on this page." });
      }

      el.focus();
      if (el.isContentEditable) {
        el.textContent = text;
        el.dispatchEvent(new Event("input", { bubbles: true }));
      } else {
        el.value = text;
        el.dispatchEvent(new Event("input", { bubbles: true }));
        el.dispatchEvent(new Event("change", { bubbles: true }));
      }

      if (submit) {
        el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true }));
        if (el.form && typeof el.form.requestSubmit === "function") {
          el.form.requestSubmit();
        }
      }

      return Promise.resolve({ ok: true, data: { typed: text } });
    }

    if (msg.cmd === "scroll") {
      const dir = String((msg.args && msg.args.direction) || "down").toLowerCase();
      if (dir === "top") {
        window.scrollTo({ top: 0, behavior: "smooth" });
      } else if (dir === "bottom") {
        window.scrollTo({ top: document.body.scrollHeight, behavior: "smooth" });
      } else if (dir === "up") {
        window.scrollBy({ top: -Math.round(window.innerHeight * 0.75), behavior: "smooth" });
      } else {
        window.scrollBy({ top: Math.round(window.innerHeight * 0.75), behavior: "smooth" });
      }
      return Promise.resolve({ ok: true, data: { direction: dir } });
    }

    return Promise.resolve({ ok: false, error: `Unknown content command: ${msg.cmd}` });
  }

  api.runtime.onMessage.addListener((msg) => handleMessage(msg));
})();
