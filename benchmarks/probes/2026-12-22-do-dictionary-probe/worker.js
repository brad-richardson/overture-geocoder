// THROWAWAY probe. Rows are 12,288-byte slices of the dictionary file (the
// size of an average dictionary block), keyed by slice number, so the same
// bytes can be read from R2 by range and from the object by key.
import { DurableObject } from "cloudflare:workers";

const KEY = "index-v7-2026-12-16.0/terms-inline.dict";
const SLICE = 12288;
const TARGET_ROWS = 16667; // about 200 MB

export class DictProbe extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS blocks (id INTEGER PRIMARY KEY, data BLOB NOT NULL)");
  }
  async fetch(request) {
    const url = new URL(request.url);
    const sql = this.ctx.storage.sql;
    if (url.pathname === "/put") {
      const from = Number(url.searchParams.get("from"));
      const bytes = new Uint8Array(await request.arrayBuffer());
      let rows = 0;
      for (let at = 0; at + SLICE <= bytes.length && from + rows < TARGET_ROWS; at += SLICE, rows++) {
        sql.exec("INSERT OR REPLACE INTO blocks (id, data) VALUES (?, ?)", from + rows, bytes.slice(at, at + SLICE));
      }
      return Response.json({ rows });
    }
    if (url.pathname === "/get") {
      const ids = url.searchParams.get("ids").split(",").map(Number).slice(0, 64);
      const cursor = sql.exec(`SELECT data FROM blocks WHERE id IN (${ids.map(() => "?").join(",")})`, ...ids);
      const parts = [];
      for (const row of cursor) parts.push(new Uint8Array(row.data));
      const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
      let at = 0;
      for (const part of parts) { out.set(part, at); at += part.length; }
      return new Response(out, { headers: { "X-Rows-Read": String(cursor.rowsRead) } });
    }
    if (url.pathname === "/stats") {
      const rows = sql.exec("SELECT count(*) AS n FROM blocks").one().n;
      return Response.json({ rows, database_bytes: sql.databaseSize });
    }
    return new Response("not found", { status: 404 });
  }
}

function ids(seed, count, rows) {
  const out = [];
  let x = BigInt(seed) * 0x9E3779B97F4A7C15n + 1n;
  for (let i = 0; i < count; i++) {
    x = (x * 6364136223846793005n + 1442695040888963407n) & 0xFFFFFFFFFFFFFFFFn;
    out.push(Number((x >> 20n) % BigInt(rows)));
  }
  return out;
}

// `shift` moves R2 reads to a part of the file the load did not just read.
async function r2(env, id, shift) {
  const object = await env.INDEX_BUCKET.get(KEY, { range: { offset: shift + id * SLICE, length: SLICE } });
  return (await object.arrayBuffer()).byteLength;
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const number = (name, fallback, max) => Math.min(max, Math.max(1, Number(url.searchParams.get(name) ?? fallback)));
    const dict = env.DICT.get(env.DICT.idFromName("probe"));
    if (url.pathname === "/stats") return dict.fetch("https://do/stats");
    if (url.pathname === "/load") {
      const from = Number(url.searchParams.get("from") ?? 0);
      const count = number("count", 400, 400);
      if (from >= TARGET_ROWS) return Response.json({ rows: 0 });
      const object = await env.INDEX_BUCKET.get(KEY, { range: { offset: from * SLICE, length: count * SLICE } });
      return dict.fetch(`https://do/put?from=${from}`, { method: "POST", body: await object.arrayBuffer() });
    }
    if (url.pathname === "/time") {
      const target = url.searchParams.get("target") ?? "do";
      const k = number("k", 1, 48);
      const n = number("n", 20, 100);
      const wanted = ids(number("seed", 1, 1e15), k * n, TARGET_ROWS);
      const shift = Math.min(2_800_000_000, Math.max(0, Number(url.searchParams.get("shift") ?? 0)));
      const ms = [];
      let bytes = 0;
      for (let round = 0; round < n; round++) {
        const batch = wanted.slice(round * k, (round + 1) * k);
        const started = Date.now();
        if (target === "r2") {
          bytes += (await Promise.all(batch.map((id) => r2(env, id, shift)))).reduce((a, b) => a + b, 0);
        } else {
          const response = await dict.fetch(`https://do/get?ids=${batch.join(",")}`);
          bytes += (await response.arrayBuffer()).byteLength;
        }
        ms.push(Date.now() - started);
      }
      return Response.json({ target, k, n, bytes, ms, colo: request.cf?.colo });
    }
    return new Response("not found", { status: 404 });
  },
};
