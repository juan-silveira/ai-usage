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
    sound_needs_input: true, sound_permission: true, sound_done: true, sound_subagent_done: false,
    sound_tones: { permission: "bell", subagent_done: "soft" },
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
      case "set_sound_enabled": actions.push([command, args.sound, args.enabled]); return;
      case "set_sound_tone": actions.push([command, args.sound, args.tone]); return;
      case "preview_sound": actions.push([command, args.sound]); return;
      case "set_codex_remaining": actions.push([command, args.remaining]); return;
      case "remove_profile": delete providers[args.provider]; break;
      case "logout": break;
      default: return;
    }
    actions.push([command, args.provider]);
  };
  const controls = { "select.tone": [], "[data-preview]": [] };
  for (const sound of ["permission", "subagent_done"]) {
    const tone = node("tone-" + sound);
    tone.dataset.sound = sound;
    controls["select.tone"].push(tone);
    const preview = node("preview-" + sound);
    preview.dataset.preview = sound;
    controls["[data-preview]"].push(preview);
  }
  const context = vm.createContext({
    console, setInterval() {}, I18N: { locales: [], locale: "pt-BR" },
    t: (key, params) => (translations[key] || key).replace("{name}", params?.name).replace("{pct}", params?.pct),
    document: { getElementById: node, querySelectorAll: (selector) => controls[selector] ?? [], documentElement: node("root") },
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

test("subagent completions and permission requests have independent switches, tones and previews", async () => {
  const { node, actions } = await preferences();
  const html = readFileSync(join(__dirname, "../ui/index.html"), "utf8");
  for (const sound of ["subagent_done", "permission"]) {
    const id = "sound-" + sound.replaceAll("_", "-");
    assert.ok(html.includes(`id="${id}"`));
    assert.ok(html.includes(`data-sound="${sound}"`));
    assert.ok(html.includes(`data-preview="${sound}"`));
    const toggle = node(id);
    assert.equal(toggle.checked, sound === "permission");
    toggle.checked = !toggle.checked;
    await toggle.change();
    const tone = node("tone-" + sound);
    assert.equal(tone.value, sound === "permission" ? "bell" : "soft");
    tone.value = "pulse";
    await tone.change();
    await node("preview-" + sound).click();
    assert.deepEqual(actions.splice(0), [
      ["set_sound_enabled", sound, toggle.checked],
      ["set_sound_tone", sound, "pulse"],
      ["preview_sound", sound],
    ]);
    assert.equal(node("sound-done").checked, true);
    assert.equal(node("sound-needs-input").checked, true);
  }
});

test("disconnect keeps the named profile", async () => {
  const { click, actions, node } = await preferences();
  await click("codex-2", "logout");
  assert.deepEqual(actions, []);
  await click("codex-2", "logout-confirm");
  assert.deepEqual(actions, [["logout", "codex-2"]]);
  assert.match(node("connections").innerHTML, /A &#38; B/);
});
