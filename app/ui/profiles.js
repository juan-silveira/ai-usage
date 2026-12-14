const PROVIDERS = {
  claude: { name: "Claude", icon: "icons/claude.png" },
  codex: { name: "Codex", icon: "icons/codex.png" },
};

const providerGroup = (id) => id.split("-")[0];
const providerIcon = (id) => PROVIDERS[providerGroup(id)]?.icon;
const profileNumber = (id) => id.split("-")[1] ?? "1";

// Select the most consumed window and evaluate alerts before converting for display.
let codexRemaining = true;
function displayPercent(id, used) {
  return codexRemaining && providerGroup(id) === "codex" ? 100 - used : used;
}

function codexPercentText(pct) {
  return t(codexRemaining ? "percent.left_value" : "percent.used_value", { pct: pct.toFixed(0) });
}

function profileName(id) {
  const group = providerGroup(id);
  const name = PROVIDERS[group]?.name;
  if (!name) return id;
  return id === "claude" ? name : `${name} ${profileNumber(id)}`;
}
