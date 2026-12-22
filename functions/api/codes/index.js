import { clean, clicks, describe, readCode, searchText, writeCode } from "../../../lib/code.js";
import { allow, json, sameSite } from "../../../lib/limit.js";

const PAGE = 20;

// GET /api/codes?q=valorant+drop&page=0
export async function onRequestGet({ request, env }) {
  const url = new URL(request.url);
  const words = searchText(clean(url.searchParams.get("q") ?? "", 80)).split(/\s+/).filter(Boolean).slice(0, 8);
  const page = Math.min(500, Math.max(0, parseInt(url.searchParams.get("page"), 10) || 0));
  const where = ["hidden = 0", ...words.map(() => "instr(search, ?) > 0")].join(" AND ");
  const [found, games] = await env.DB.batch([
    env.DB.prepare(`SELECT id, game, title, author, code, rules, clicks FROM codes WHERE ${where} ORDER BY created DESC, id LIMIT ? OFFSET ?`)
      .bind(...words, PAGE + 1, page * PAGE),
    env.DB.prepare("SELECT game FROM codes WHERE hidden = 0 GROUP BY lower(game) ORDER BY COUNT(*) DESC, lower(game) LIMIT 10"),
  ]);
  const codes = found.results.slice(0, PAGE).map(c => ({ ...c, rules: JSON.parse(c.rules), clicks: !!c.clicks }));
  return json({ codes, more: found.results.length > PAGE, games: games.results.map(g => g.game) });
}

const LINK = /https?:|www\.|\b[\w-]+\.(com|net|org|gg|tv|io|co|ru|xyz|link|me|ly|shop|site|app|live)\b/i;

// POST /api/codes {code, game, title, author}
export async function onRequestPost({ request, env }) {
  if (!sameSite(request)) return json({ error: "Codes can only be uploaded on sniddl.com." }, 403);
  if (Number(request.headers.get("content-length")) > 100_000) return json({ error: "That code is too long." }, 413);
  const body = await request.json().catch(() => null);
  if (!body || typeof body !== "object") return json({ error: "Something went wrong. Try again." }, 400);

  const game = readCode(body.code);
  if (!game) return json({ error: "That isn't a complete Sniddl code. In Sniddl, click Share under your game's rules, then paste all of it here." }, 400);
  game.name = clean(body.game, 40) || game.name;
  const title = clean(body.title, 60);
  const author = clean(body.author, 30);
  if (!game.name) return json({ error: "Which game is it for?" }, 400);
  if (!title) return json({ error: "Give your code a name, so people can find it." }, 400);
  if (/^sniddl\b/i.test(author)) return json({ error: "Pick another name for yourself: that one is ours." }, 400);
  const names = game.rules.map(r => r.name);
  if ([game.name, title, author, ...names].some(s => LINK.test(s))) return json({ error: "Names can't have links in them." }, 400);

  const code = writeCode(game);
  const same = await env.DB.prepare("SELECT hidden FROM codes WHERE code = ?").bind(code).first();
  if (same) return json({ error: same.hidden ? "This code was reported and taken down." : "Someone already uploaded this exact code." }, 409);

  const id = crypto.randomUUID();
  if (!(await allow(env.DB, request, "save", id, 5, 300))) return json({ error: "That's enough codes for today. Try again tomorrow." }, 429);
  const { meta } = await env.DB
    .prepare("INSERT OR IGNORE INTO codes (id, game, title, author, code, rules, clicks, search, created) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
    .bind(id, game.name, title, author, code, JSON.stringify(describe(game)), clicks(game) ? 1 : 0, searchText(game.name, title, author, ...names), Date.now())
    .run();
  return meta.changes ? json({ id }, 201) : json({ error: "Someone already uploaded this exact code." }, 409);
}
