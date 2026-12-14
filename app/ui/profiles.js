const PROVIDERS = {
  claude: { name: "Claude", icon: "icons/claude.png" },
  codex: { name: "Codex", icon: "icons/codex.png" },
};

const providerGroup = (id) => id.split("-")[0];
const providerIcon = (id) => PROVIDERS[providerGroup(id)]?.icon;
const profileNumber = (id) => id.split("-")[1] ?? "1";

function profileName(id) {
  const group = providerGroup(id);
  const name = PROVIDERS[group]?.name;
  if (!name) return id;
  return id === "claude" ? name : `${name} ${profileNumber(id)}`;
}
