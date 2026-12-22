// Limits by visitor, without keeping anyone's address.
export const json = (body, status = 200) => Response.json(body, { status, headers: { "cache-control": "no-store" } });

/** Only this site's own pages may send things. */
export const sameSite = request => request.headers.get("origin") === new URL(request.url).origin;

const today = () => Math.floor(Date.now() / 86_400_000);

async function visitor(db, request) {
  const day = today();
  await db.batch([
    db.prepare("DELETE FROM salts WHERE day < ?").bind(day),
    db.prepare("DELETE FROM hits WHERE day < ?").bind(day),
    db.prepare("INSERT OR IGNORE INTO salts (day, salt) VALUES (?, ?)").bind(day, crypto.randomUUID()),
  ]);
  const { salt } = await db.prepare("SELECT salt FROM salts WHERE day = ?").bind(day).first();
  let ip = request.headers.get("cf-connecting-ip") ?? "local";
  // one home has a whole block of IPv6 addresses
  if (ip.includes(":")) ip = ip.split(":").slice(0, 4).join(":");
  const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(salt + ip));
  return { day, who: [...new Uint8Array(hash)].map(b => b.toString(16).padStart(2, "0")).join("") };
}

/** Notes that this visitor did `what` to `ref`. False when they already have, or are over the limit. */
export async function allow(db, request, what, ref, each, everyone) {
  const { day, who } = await visitor(db, request);
  const { mine, all } = await db
    .prepare("SELECT COUNT(CASE WHEN who = ? THEN 1 END) AS mine, COUNT(*) AS \"all\" FROM hits WHERE day = ? AND what = ?")
    .bind(who, day, what).first();
  if (mine >= each || all >= everyone) return false;
  const { meta } = await db.prepare("INSERT OR IGNORE INTO hits (day, who, what, ref) VALUES (?, ?, ?, ?)").bind(day, who, what, ref).run();
  return meta.changes > 0;
}
