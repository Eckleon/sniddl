import { allow, json, sameSite } from "../../../lib/limit.js";

const HIDE_AT = 3;

// POST /api/codes/report {id}: a code disappears once three visitors have reported it
export async function onRequestPost({ request, env }) {
  if (!sameSite(request)) return json({ error: "Not from this site." }, 403);
  const { id } = (await request.json().catch(() => null)) ?? {};
  const known = typeof id === "string" && (await env.DB.prepare("SELECT 1 FROM codes WHERE id = ? AND hidden = 0").bind(id).first());
  if (!known) return json({ error: "That code is already gone." }, 404);
  if (await allow(env.DB, request, "report", id, 10, 1000)) {
    await env.DB.batch([
      env.DB.prepare("INSERT INTO reports (code_id, n) VALUES (?, 1) ON CONFLICT (code_id) DO UPDATE SET n = n + 1").bind(id),
      env.DB.prepare("UPDATE codes SET hidden = 1 WHERE id = ? AND id NOT LIKE 'sniddl-%' AND (SELECT n FROM reports WHERE code_id = ?) >= ?").bind(id, id, HIDE_AT),
    ]);
  }
  return json({ ok: true });
}
