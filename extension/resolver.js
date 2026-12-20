// Laeuft nur in Tabs, die Velo selbst geoeffnet hat: findet den Download-Knopf und klickt ihn.
// Erkennt Seiten am Aufbau, nie am Namen. Captchas werden nie angefasst: dann ist der
// Nutzer dran, danach geht es weiter. (Klassisches Skript, kein Modul.)

(() => {
  const DOWNLOAD = /download|herunterladen|runterladen|t[ée]l[ée]charg|descargar|scarica|baixar|pobierz|[iİ]ndir|скачать|下载|下載|ダウンロード|다운로드|\bget (?:file|link)\b/i;
  const AVOID =
    /premium|regist(?:er|r)|sign[ _-]?(?:up|in)\b|log[ _-]?in\b|anmelden|upgrade|pricing|checkout|\bbuy\b|kaufen|abuse|dmca|report|\bfaq\b|\bterms\b|privacy|how to|contact|history|\bapps?\b|extension|add-?on|app-?store|google play|captcha|robot|human|\bverify\b|delete|remove|l[öo]sch|entfern|cancel|abbrech|supprimer|annuler|eliminar|borrar|удалить|отмен|删除|刪除|取消/i;
  // Kennungen und Klassen sind technischer: "app-btn" ist kein Hinweis auf eine App
  const AVOID_HINT = /premium|regist(?:er|r)|login|signup|captcha|report|abuse|delete|remove|cancel/i;
  const FREE = /free|kostenlos|gratis|slow|regular|standard/i;
  const FILE = /\.(?:zip|rar|7z|tar|gz|tgz|bz2|xz|zst|iso|img|bin|exe|msi|msix|apk|dmg|deb|rpm|mp4|mkv|avi|mov|webm|m4v|ts|mp3|flac|wav|m4a|ogg|pdf|epub|cbz|torrent|\d{3}|r\d{2})(?=$|[?#\s)])/i;

  /** "Premium" im Dateinamen ist kein Kaufknopf. */
  const isAvoided = (s) => AVOID.test(s.replace(/\S+\.[a-z0-9]{2,4}(?=$|\s)/gi, ""));

  /** Restzeit aus einer Beschriftung ("Download in 12 seconds"), sonst 0. */
  function waitSeconds(text) {
    // "5 second wait" beschreibt nur, was nach dem Klick kommt
    text = text.replace(/\b\d{1,3}[\s-]*(?:s|sec|seconds?|sek|sekunden?)\s+(?:wait|delay|wartezeit)/gi, "");
    const m =
      /(?:wait|wart\w*|in|noch)\D{0,12}(\d{1,3})\s*(?:s|sec|sek|second|sekunde)/i.exec(text) ||
      /(?:wait|wart\w*)\D{0,12}(\d{1,3})\b/i.exec(text) ||
      /\b(\d{1,3})\s*(?:sec|sek|second|sekunde)/i.exec(text);
    return m ? Number(m[1]) : 0;
  }

  /** Bester Knopf aus einer Liste von Beschreibungen oder null. */
  function pickButton(list) {
    let best = null;
    let top = 0;
    for (const b of list) {
      const name = b.text || b.hint;
      if (b.disabled || b.w < 20 || b.h < 12 || b.clicks >= 3) continue;
      // Zahl steht seit 3 s still: kein Countdown
      if (waitSeconds(b.text) > 0 && !(b.still >= 3000)) continue;
      if (isAvoided(b.text) || AVOID_HINT.test(b.hint) || /premium|regist|login|pricing|checkout/i.test(b.href)) continue;
      const file = FILE.test(b.href);
      if (!b.sameSite && !file) continue; // Werbung fuehrt auf fremde Seiten
      const byText = DOWNLOAD.test(b.text);
      if (!byText && !DOWNLOAD.test(b.hint) && !file) continue;
      let s = 10;
      if (byText) s += 10;
      if (file) s += 8;
      if (FREE.test(name)) s += 6;
      if (b.inForm) s += 3;
      if (b.text.length > 60) s -= 8;
      s += Math.min(4, (b.w * b.h) / 4000);
      s -= b.clicks * 12;
      if (s > top) {
        top = s;
        best = b;
      }
    }
    return best;
  }

  globalThis.__veloResolverLogic = { pickButton, waitSeconds, isAvoided };

  // ---------- im Tab ----------

  const api = globalThis.browser ?? globalThis.chrome;
  if (typeof document === "undefined" || !api?.runtime?.sendMessage || globalThis.__veloResolver) return;
  globalThis.__veloResolver = true;

  const clicks = new WeakMap();
  const labels = new WeakMap(); // Knopf -> [Text, seit wann]
  const started = Date.now();
  let lastProgress = started;
  let lastWait = 0;
  let total = 0;
  let captchaSince = 0;
  let state = "";
  let stopped = false;

  const tell = (event) => {
    if (event === state && event !== "clicked") return Promise.resolve();
    if (event !== "clicked") state = event;
    if (event === "stuck") document.dispatchEvent(new CustomEvent("velo-manual"));
    return api.runtime.sendMessage({ type: "job", event }).catch(() => {});
  };

  /** Vor jedem Klick nachfragen. Ohne Antwort oder bei "stop" ist Schluss, auch fuer spaeter. */
  async function mayClick() {
    const r = await tell("clicked");
    if (!r || r.stop) halt();
    return !stopped;
  }

  const site = (host) => {
    const p = host.toLowerCase().split(".");
    if (/^[\d.]+$/.test(host) || host.includes(":")) return host;
    const n = p.length;
    return p.slice(n >= 3 && p[n - 1].length === 2 && p[n - 2].length <= 3 ? -3 : -2).join(".");
  };

  /** Im selben Tab oeffnen, mit Referer wie bei einem normalen Klick. */
  function follow(url) {
    const a = document.createElement("a");
    a.href = url;
    a.target = "_self";
    document.documentElement.append(a);
    a.click();
    a.remove();
  }

  // Pop-ups der Seite (siehe opener.js)
  const opened = new Set();
  document.addEventListener("velo-open", async (e) => {
    const url = e.detail;
    if (typeof url !== "string" || !/^https?:/i.test(url) || opened.has(url) || opened.size >= 8) return;
    opened.add(url);
    const u = new URL(url);
    if (/premium|regist|login|pricing|checkout/i.test(u.pathname)) return;
    const ok =
      site(u.hostname) === site(location.hostname) ||
      FILE.test(u.pathname) ||
      (await api.runtime.sendMessage({ type: "is-file", url }).catch(() => false));
    if (!ok) return; // Werbung
    lastProgress = Date.now();
    if (await mayClick()) follow(url);
  });

  function visible(node) {
    const r = node.getBoundingClientRect();
    const s = getComputedStyle(node);
    return r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none" && Number(s.opacity) > 0.05;
  }

  function describeNode(node) {
    const r = node.getBoundingClientRect();
    const href = node.tagName === "A" ? node.href || "" : "";
    let sameSite = true;
    if (/^https?:/i.test(href)) sameSite = site(new URL(href).hostname) === site(location.hostname);
    const label = node.innerText || node.value || node.getAttribute("aria-label") || node.title || "";
    const text = String(label).replace(/\s+/g, " ").trim().slice(0, 120);
    if (labels.get(node)?.[0] !== text) labels.set(node, [text, Date.now()]);
    return {
      node,
      text,
      still: Date.now() - labels.get(node)[1],
      hint: [node.id, node.getAttribute("class"), node.getAttribute("name")].filter(Boolean).join(" ").slice(0, 200),
      href,
      tag: node.tagName.toLowerCase(),
      w: r.width,
      h: r.height,
      disabled: !!node.disabled || node.getAttribute("aria-disabled") === "true" || /\bdisabled\b/.test(node.className?.toString?.() ?? ""),
      sameSite,
      clicks: clicks.get(node) ?? 0,
      inForm: !!node.closest("form"),
    };
  }

  /** Schutzseite vor der eigentlichen Seite ("Just a moment ..."), loest sich oft von selbst. */
  const challengePage = () => !!document.querySelector("#challenge-form, #challenge-running, #challenge-stage, script[src*='/challenge-platform/'][src*='chl_page']");

  /** Sichtbares, noch nicht geloestes Captcha? Unsichtbare Pruefungen zaehlen nicht. */
  function captchaOpen() {
    if (challengePage()) return true;
    const answers = [...document.querySelectorAll("[name='cf-turnstile-response'], [name='g-recaptcha-response'], [name='h-captcha-response']")];
    if (!answers.some((i) => i.value)) {
      // Per Skript eingesetzte Felder haben keine Klasse: dann zaehlt der Kasten um das Antwortfeld
      const boxes = answers.map((i) => i.parentElement).filter((n) => n && !["FORM", "BODY"].includes(n.tagName));
      for (const n of [...boxes, ...document.querySelectorAll(".cf-turnstile, .g-recaptcha, .h-captcha, [data-sitekey], iframe[src*='captcha'], iframe[src*='turnstile']")]) {
        const r = n.getBoundingClientRect();
        if (r.width >= 120 && r.height >= 40 && visible(n) && !n.closest(".grecaptcha-badge")) return true;
      }
    }
    // Bild-Captcha mit Eingabefeld: Nutzer tippt und schickt selbst ab
    return [...document.querySelectorAll("input")].some(
      (i) => !["hidden", "submit", "button", "checkbox", "radio"].includes(i.type) && /captcha|security.?code/i.test(`${i.name} ${i.id} ${i.placeholder}`) && visible(i),
    );
  }

  function tick() {
    const now = Date.now();
    if (captchaOpen()) {
      captchaSince ||= now;
      lastProgress = now;
      // Manche Pruefungen loesen sich nach kurzer Zeit von selbst
      if (now - captchaSince > (challengePage() ? 10_000 : 4000)) tell("captcha");
      return;
    }
    if (captchaSince) {
      captchaSince = 0;
      tell("working");
    }
    const nodes = [...document.querySelectorAll("a[href], button, input[type='submit'], input[type='button'], [role='button']")].filter(visible).map(describeNode);

    // Countdown laeuft noch: zaehlt als Fortschritt
    const wait = Math.max(0, ...nodes.map((n) => waitSeconds(n.text)), ...[...document.querySelectorAll("[id*='countdown'], [class*='countdown'], [id*='timer'], [class*='timer']")].filter(visible).map((n) => Number(/\d{1,3}/.exec(n.innerText || "")?.[0] ?? 0)));
    if (wait !== lastWait) {
      lastWait = wait;
      lastProgress = now;
    }
    const b = pickButton(nodes);
    if (b && total < 10 && now - (clicks.lastAt ?? 0) > 2500) {
      clicks.set(b.node, b.clicks + 1);
      clicks.lastAt = Infinity; // bis die Antwort da ist, kein zweiter Klick
      total++;
      if (b.clicks === 0) lastProgress = now;
      b.node.scrollIntoView({ block: "center" });
      // Erst vermerken, dann klicken: sonst sind Werbe-Tabs und Downloads nicht zuzuordnen
      // Velo prueft dabei auch, ob das VPN noch da ist
      mayClick().then((ok) => {
        clicks.lastAt = Date.now();
        if (!ok) return;
        // Neue Tabs sperrt der Pop-up-Blocker: im selben Tab bleiben
        if (b.node.target) b.node.target = "_self";
        if (b.node.form?.target) b.node.form.target = "_self";
        b.node.click();
      });
      return;
    }
    if (now - lastProgress > 60_000) tell("stuck");
  }

  const first = setTimeout(tick, 800);
  const timer = setInterval(tick, 1000);
  // Fertig oder VPN weg: nichts mehr anklicken
  function halt() {
    stopped = true;
    clearTimeout(first);
    clearInterval(timer);
    document.dispatchEvent(new CustomEvent("velo-close")); // Pop-ups wieder normal (opener.js)
  }
  api.runtime.onMessage.addListener((msg) => {
    if (msg === "velo-stop") halt();
  });
})();
