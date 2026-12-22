// Reads a Chaos Keys code the way Sniddl does (src/setups.rs) and writes a clean one back.
// Codes come from strangers, so nothing in them is kept as it is.
const TAG = "SNIDDL1-";
const MAX_CODE = 40_000;
const MAX_RULES = 60;
const MAX_COMBO = 4;
const KINDS = { bits: 100, money: 5, sub: 0, gift: 1, raid: 10, follow: 0, points: 0 };

const range = (a, b) => Array.from({ length: b - a + 1 }, (_, i) => a + i);
// The same list as `allowed` in src/setups.rs: no Windows, menu, sleep, browser or media keys
const ALLOWED = new Set([
  1, 2, 4, 5, 6, 8, 9, 0x0d, 0x14, 0x1b, ...range(0x20, 0x28), 0x2d, 0x2e, ...range(0x30, 0x39), ...range(0x41, 0x5a),
  ...range(0x60, 0x87), 0x90, 0x91, ...range(0xa0, 0xa5), ...range(0xba, 0xc0), ...range(0xdb, 0xdf), 0xe2,
]);
const MOUSE = new Set([1, 2, 4, 5, 6]);
const NAMES = {
  1: "Left click", 2: "Right click", 4: "Middle click", 5: "Mouse 4", 6: "Mouse 5", 8: "Backspace", 9: "Tab", 0x0d: "Enter",
  0x14: "Caps Lock", 0x1b: "Esc", 0x20: "Space", 0x21: "Page Up", 0x22: "Page Down", 0x23: "End", 0x24: "Home", 0x25: "Left",
  0x26: "Up", 0x27: "Right", 0x28: "Down", 0x2d: "Insert", 0x2e: "Delete", 0x6a: "Num *", 0x6b: "Num +", 0x6c: "Num Enter",
  0x6d: "Num -", 0x6e: "Num .", 0x6f: "Num /", 0x90: "Num Lock", 0x91: "Scroll Lock", 0xa0: "Left Shift", 0xa1: "Right Shift",
  0xa2: "Left Ctrl", 0xa3: "Right Ctrl", 0xa4: "Left Alt", 0xa5: "Right Alt", 0xba: ";", 0xbb: "=", 0xbc: ",", 0xbd: "-", 0xbe: ".",
  0xbf: "/", 0xc0: "`", 0xdb: "[", 0xdc: "\\", 0xdd: "]", 0xde: "'", 0xdf: "OEM 8", 0xe2: "\\",
};
const keyName = vk =>
  NAMES[vk] ?? (vk >= 0x70 && vk <= 0x87 ? `F${vk - 0x6f}` : vk >= 0x60 && vk <= 0x69 ? `Num ${vk - 0x60}` : String.fromCharCode(vk));

/** Plain text on one line: no control or invisible characters. */
export const clean = (s, max) =>
  typeof s === "string" ? [...s.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, "")].slice(0, max).join("").trim() : "";

const num = (v, lo, hi, or) => (typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : or);

function readRule(r, id) {
  if (!r || typeof r !== "object") return null;
  const kind = r.kind ?? "bits";
  if (!Object.hasOwn(KINDS, kind)) return null;
  const keys = [r.vk, ...(Array.isArray(r.more) ? r.more.map(e => e?.vk) : [])].filter(Boolean).slice(0, MAX_COMBO);
  if (!keys.length || !keys.every(vk => ALLOWED.has(vk))) return null;
  const more = keys.slice(1).map(vk => ({ vk, key: keyName(vk) }));
  return {
    id,
    on: r.on !== false && kind !== "points",
    name: clean(r.name, 40),
    kind,
    min: num(r.min, 0, 1e6, KINDS[kind]),
    vk: keys[0],
    key: keyName(keys[0]),
    ...(more.length && { more }),
    then: r.then === true,
    gap: num(r.gap, 0, 10, 1),
    hold: num(r.hold, 0, 30, 0),
    again: r.again === true,
    cooldown: Math.round(num(r.cooldown, 0, 3600, 5)),
  };
}

function price({ kind, min }) {
  const n = Math.round(min);
  if (kind === "bits") return min > 0 ? `${n} bit${n === 1 ? "" : "s"}` : "Any bits";
  if (kind === "money") return min > 0 ? `Tip of ${+min.toFixed(2)}+` : "Any tip";
  if (kind === "gift") return min > 1 ? `${n} gift subs` : "Gift sub";
  if (kind === "raid") return min > 1 ? `Raid of ${n}+` : "Raid";
  return { sub: "Sub", follow: "Follow", points: "Channel points" }[kind];
}

/** The game in a code, or null when it isn't a whole Sniddl code with at least one usable rule. */
export function readCode(text) {
  if (typeof text !== "string" || text.length > MAX_CODE * 2) return null;
  const code = text.replace(/[\s`]/g, "");
  if (code.length > MAX_CODE || !code.startsWith(TAG)) return null;
  let g;
  try {
    const bytes = Uint8Array.from(atob(code.slice(TAG.length)), c => c.charCodeAt(0));
    g = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  } catch {
    return null;
  }
  if (!g || typeof g !== "object" || !Array.isArray(g.rules)) return null;
  const rules = g.rules.slice(0, MAX_RULES).map((r, i) => readRule(r, i + 1)).filter(Boolean);
  if (!rules.length) return null;
  const exe = typeof g.exe === "string" && !/[/\\:]/.test(g.exe) ? clean(g.exe, 80) : "";
  return { id: 0, name: clean(g.name, 40), window: clean(g.window, 80), ...(exe && { exe }), rules };
}

export function writeCode(game) {
  let bin = "";
  for (const b of new TextEncoder().encode(JSON.stringify(game))) bin += String.fromCharCode(b);
  return TAG + btoa(bin).replace(/=+$/, "");
}

/** What to show for a game: each rule's name, what sets it off and what it presses. */
export function describe(game) {
  return game.rules.map(r => {
    let keys = [r.key, ...(r.more ?? []).map(e => e.key)].join(r.then ? " → " : " + ");
    if (r.again) keys += ` again and again for ${+(r.hold || 3).toFixed(1)} s`;
    else if (r.hold > 0) keys += ` for ${+r.hold.toFixed(1)} s`;
    return { name: r.name, when: price(r), keys };
  });
}

export const clicks = game => game.rules.some(r => [r.vk, ...(r.more ?? []).map(e => e.vk)].some(vk => MOUSE.has(vk)));

const LINK = /https?:|www\.|\b[\w-]+\.(com|net|org|gg|tv|io|co|ru|xyz|link|me|ly|shop|site|app|live)\b/i;
export const hasLink = (...names) => names.some(s => LINK.test(s));

/** A code people uploaded, from its GitHub issue. Null for anything that shouldn't be shown. */
export function fromIssue(issue) {
  const game = readCode(String(issue?.body ?? "").match(/SNIDDL1-[\w+/=]+/)?.[0]);
  const title = clean(issue?.title, 60);
  if (!game || !game.name || !title || issue.pull_request) return null;
  // three people gave it a thumbs down
  if (issue.reactions?.["-1"] >= 3) return null;
  if (hasLink(title, game.name, ...game.rules.map(r => r.name))) return null;
  return { game, title, author: clean(issue.user?.login, 40), url: String(issue.html_url ?? "") };
}
