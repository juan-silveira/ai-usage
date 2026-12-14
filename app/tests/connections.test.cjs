const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const test = require("node:test");
const vm = require("node:vm");
const translations = require("../../crates/core/locales/pt-BR.json");

async function preferences(windows = []) {
  const nodes = new Map();
  const node = (id) => {
    if (!nodes.has(id)) nodes.set(id, {
      dataset: {}, options: [], classList: { toggle() {} }, contains: () => false,
      querySelector: () => ({}), addEventListener(evt, fn) { this[evt] = fn; },
      showModal() { this.open = true; }, close() { this.open = false; },
    });
    return nodes.get(id);
  };
  const providers = { codex: { name: "Main", show: true }, "codex-2": { name: "A & B" }, "codex-3": { name: "Other" } };
  const settings = {
    providers, default_names: {}, widget: { providers: Object.keys(providers) }, mute: { mode: "off" },
    alert_session: [80], alert_weekly: [80], bar_format: "session_weekly", bar_reset: "off",
  };
  const actions = [];
  const invoke = async (command, args) => {
    switch (command) {
      case "get_settings": return settings;
      case "get_usage": return Object.keys(providers).map(provider => ({
        provider, status: provider === "codex-3" ? "no_credentials" : "ok", windows,
      }));
      case "get_connections": return Object.keys(providers).map(provider => ({
        provider, family: "codex", name: provider, cli_path: "codex",
      }));
      case "get_sessions": return [];
      case "get_update": return {};
      case "set_codex_remaining": actions.push([command, args.remaining]); return;
      case "remove_profile": delete providers[args.provider]; break;
      case "logout": break;
      default: return;
    }
    actions.push([command, args.provider]);
  };
  const context = vm.createContext({
    console, setInterval() {}, I18N: { locales: [], locale: "pt-BR" },
    t: (key, params) => (translations[key] || key).replace("{name}", params?.name).replace("{pct}", params?.pct),
    document: { getElementById: node, querySelectorAll: () => [], documentElement: node("root") },
    window: { addEventListener() {}, __TAURI__: { core: { invoke }, event: { listen() {} } } },
  });
  for (const file of ["profiles.js", "main.js"]) {
    vm.runInContext(readFileSync(join(__dirname, "../ui", file), "utf8"), context);
  }
  await new Promise(setImmediate);
  const click = (provider, act) => node("connections").click({
    target: { dataset: { act }, closest: () => ({ dataset: { provider } }) },
  });
  return { click, actions, node };
}

test("only added accounts offer removal, cancellation does nothing and confirmation targets the named account once", async () => {
  const { click, actions, node } = await preferences();
  const rows = node("connections").innerHTML.split('class="conn"').slice(1);
  assert.doesNotMatch(rows[0], /data-act="remove"/);
  assert.match(rows[1], /data-act="logout"/);
  assert.match(rows[1], /data-act="remove"/);
  assert.match(rows[2], /data-act="remove"/);
  await click("codex-2", "remove");
  assert.equal(node("remove-profile").open, true);
  assert.match(node("remove-message").textContent, /Codex 2 · A & B/);
  node("remove-cancel").click();
  assert.equal(node("remove-profile").open, false);
  assert.deepEqual(actions, []);
  await click("codex-2", "remove");
  await Promise.all([node("remove-confirm").click(), node("remove-confirm").click()]);
  assert.deepEqual(actions, [["remove_profile", "codex-2"]]);
  for (const id of ["connections", "widget-providers"]) {
    assert.doesNotMatch(node(id).innerHTML, /codex-2/);
    assert.match(node(id).innerHTML, /codex-3/);
  }
});

test("Codex remaining percentage switches across cards, tab and menu preview", async () => {
  const { actions, node } = await preferences([
    { key: "session", used_percent: 30 }, { key: "weekly", used_percent: 40 },
  ]);
  const select = node("codex-percent");
  assert.equal(select.value, "remaining");
  assert.match(node("providers").innerHTML, /60% restante/);
  assert.match(node("providers").innerHTML, /width:70%/);
  assert.match(node("tabs").innerHTML, />60%<\/span>/);
  assert.match(node("provider-bar").innerHTML, /70\/60%/);
  select.value = "used";
  await select.change();
  assert.deepEqual(actions, [["set_codex_remaining", false]]);
  assert.match(node("providers").innerHTML, /40% usado/);
  assert.match(node("tabs").innerHTML, />40%<\/span>/);
  assert.match(node("provider-bar").innerHTML, /30\/40%/);
});

test("disconnect keeps the named profile", async () => {
  const { click, actions, node } = await preferences();
  await click("codex-2", "logout");
  assert.deepEqual(actions, []);
  await click("codex-2", "logout-confirm");
  assert.deepEqual(actions, [["logout", "codex-2"]]);
  assert.match(node("connections").innerHTML, /A &#38; B/);
});
