const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

async function widget() {
  const nodes = new Map();
  const node = (id) => {
    if (!nodes.has(id)) nodes.set(id, {
      innerHTML: "", classList: { toggle() {} },
      getBoundingClientRect: () => ({ width: 250, height: 110 }),
    });
    return nodes.get(id);
  };
  const events = new Map();
  const mouse = new Map();
  let drags = 0;
  const ids = Array.from({ length: 25 }, (_, i) => i ? `codex-${i + 1}` : "codex");
  const settings = {
    providers: Object.fromEntries(ids.map((id, i) => [id, { name: `Team ${i + 1}` }])),
    alert_session: [80], alert_weekly: [80], theme: "dark",
    widget: { providers: ids, sessions: "hidden", opacity: 0.85 },
  };
  const usage = ids.map((provider, index) => ({
    provider, display_name: `Codex ${index + 1}`, status: "ok",
    windows: [{ key: "session", used_percent: 10 + index * 2 }],
  }));
  const context = vm.createContext({
    console, setInterval() {}, requestAnimationFrame: (callback) => callback(), t: (key) => key,
    document: {
      body: { classList: { contains: () => false } },
      getElementById: node,
      addEventListener: (name, callback) => mouse.set(name, callback),
      documentElement: { dataset: {}, style: { setProperty() {}, removeProperty() {} } },
    },
    window: { __TAURI__: {
      core: { invoke: async (command) => ({ get_usage: usage, get_sessions: [], get_settings: settings })[command] },
      event: { listen: async (name, callback) => events.set(name, callback) },
      window: { getCurrentWindow: () => ({ startDragging: async () => { drags++; } }) },
    } },
  });
  for (const file of ["profiles.js", "widget.js"]) {
    vm.runInContext(readFileSync(join(__dirname, "../ui", file), "utf8"), context);
  }
  await new Promise(setImmediate);
  return { node, mouse, events, settings, drags: () => drags };
}

test("widget uses all saved account names and reflects renames safely", async () => {
  const ui = await widget();
  for (let n = 1; n <= 25; n++) {
    assert.match(ui.node("rows").innerHTML, new RegExp(`>Team ${n}<`));
  }
  ui.settings.providers["codex-25"].name = "<Team & new>";
  ui.events.get("settings-updated")({ payload: ui.settings });
  assert.match(ui.node("rows").innerHTML, /&#60;Team &#38; new&#62;/);
  assert.doesNotMatch(ui.node("rows").innerHTML, /<Team & new>/);
});

test("Codex inverts both bars and numbers, keeping severity based on usage and Claude unchanged", async () => {
  const ui = await widget();
  ui.settings.widget.providers.push("claude");
  ui.events.get("settings-updated")({ payload: ui.settings });
  const usage = [
    { provider: "codex", status: "ok", windows: [{ key: "weekly", used_percent: 40 }] },
    { provider: "codex-2", status: "ok", windows: [
      { key: "session", used_percent: 0 }, { key: "weekly", used_percent: 100 },
    ] },
    { provider: "codex-25", status: "ok", windows: [{ key: "weekly", used_percent: 90 }] },
    { provider: "claude", status: "ok", windows: [{ key: "session", used_percent: 30 }] },
  ];
  ui.events.get("usage-updated")({ payload: usage });
  const html = () => ui.node("rows").innerHTML;
  const widths = () => [...html().matchAll(/width:(\d+)%/g)].map(m => Number(m[1]));
  const values = () => [...html().matchAll(/class="pct[^"]*">(\d+)%/g)].map(m => Number(m[1]));
  assert.deepEqual(widths(), [60, 100, 0, 10, 30]);
  assert.deepEqual(values(), widths());
  assert.match(html(), /fill warn" style="display:block;width:10%/);
  assert.match(html(), /pct danger">0%/);
  ui.events.get("settings-updated")({ payload: { ...ui.settings, codex_remaining: false } });
  assert.deepEqual(widths(), [40, 0, 100, 90, 30]);
  assert.deepEqual(values(), widths());
  assert.equal(usage[0].windows[0].used_percent, 40);
});

test("normal mouse drag starts moving without a preferences mode", async () => {
  const ui = await widget();
  let prevented = false;
  ui.mouse.get("mousedown")({
    button: 0, detail: 1, target: { closest: () => ui.node("widget") },
    preventDefault: () => { prevented = true; },
  });
  assert.equal(ui.drags(), 1);
  assert.equal(prevented, true);
  ui.mouse.get("mousedown")({ button: 2, detail: 1 });
  assert.equal(ui.drags(), 1);
});
