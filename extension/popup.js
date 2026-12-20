import { tr, translatePage, trm } from "./i18n.js";
import { DEFAULTS } from "./lib.js";

const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);

translatePage(document);

async function load() {
  const s = { ...DEFAULTS, ...(await api.storage.local.get(DEFAULTS)) };
  $("takeover").checked = s.takeover;
  $("minSizeMB").value = s.minSizeMB;
  $("skipHosts").value = s.skipHosts;

  const r = await api.runtime.sendMessage({ type: "ping" });
  $("dot").className = "dot " + (r?.ok ? "ok" : "bad");
  $("state").textContent = r?.ok ? tr("verbunden · {version}", { version: api.runtime.getManifest().version }) : tr("nicht verbunden");
  if (!r?.ok) $("msg").textContent = trm(r?.error ?? "");
  // Host weg und VPN gewaehlt: ist Velo deinstalliert, hebt sonst niemand mehr die Sperre auf
  $("forget").hidden = !r?.gone;
}

$("forget").addEventListener("click", async () => {
  await api.runtime.sendMessage({ type: "vpn-vergessen" });
  load();
});

$("takeover").addEventListener("change", (e) => api.storage.local.set({ takeover: e.target.checked }));
$("minSizeMB").addEventListener("change", (e) => api.storage.local.set({ minSizeMB: Math.max(0, Number(e.target.value) || 0) }));
$("skipHosts").addEventListener("change", (e) => api.storage.local.set({ skipHosts: e.target.value.trim() }));

$("grab").addEventListener("click", async () => {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  $("msg").textContent = tr("sammle Links …");
  const r = await api.runtime.sendMessage({ type: "grab-page", tab: { id: tab.id, url: tab.url } });
  $("msg").textContent = r?.ok ? (r.info ? tr("{what} an Velo geschickt", { what: trm(r.info) }) : tr("An Velo geschickt")) : r?.error ? trm(r.error) : tr("Fehler");
  if (r?.ok) setTimeout(() => window.close(), 900);
});

load();
