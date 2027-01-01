// PROTOTYPE lookup service. See wrangler.toml.
//
// A row is one CHUNK-byte piece of one file: (file, chunk) -> bytes. The
// search asks for byte ranges, many per call; the object cuts them out of the
// pieces. An object answers only for the index version it was loaded from,
// and only once the load has been checked complete.
import { DurableObject } from "cloudflare:workers";

const CHUNK = 12288;
// New files go at the end: a row is keyed by a file's place in this list.
const FILES = ["terms-inline.dict", "fuzzy.bin", "areas.bin", "locality.bin", "pointers.bin", "names.bin"];
// The loader may write this much more than the files hold before it refuses.
const WRITE_CAP = 1.05;
const MAX_RANGES = 256;

export class Lookup extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)");
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS blocks (file INTEGER NOT NULL, chunk INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (file, chunk)) WITHOUT ROWID",
    );
    this.meta = Object.fromEntries(this.sql.exec("SELECT key, value FROM meta").toArray().map((row) => [row.key, row.value]));
    this.failing = null; // test switch, in memory only
  }

  set(key, value) {
    this.sql.exec("INSERT OR REPLACE INTO meta (key, value) VALUES (?, ?)", key, String(value));
    this.meta[key] = String(value);
  }

  // The files this object holds: all of them, or the ones named when it was
  // set up (`files=a,b` on /init). One object holds 10 GB, so a large index
  // is spread over two: the typo file in one, the rest in the other.
  files() {
    return this.meta.files ? this.meta.files.split(",") : FILES;
  }

  expected(file) {
    return Math.ceil(Number(this.meta[`size:${file}`]) / CHUNK);
  }

  async fetch(request) {
    const url = new URL(request.url);
    const version = url.searchParams.get("v");
    switch (url.pathname) {
      case "/get":
        return this.get(version, await request.json());
      case "/init": {
        if (this.meta.complete === "1") return Response.json({ error: "already complete" }, { status: 409 });
        if (this.meta.version && this.meta.version !== version) return Response.json({ error: "other version" }, { status: 409 });
        const only = url.searchParams.get("files");
        if (only) {
          if (only.split(",").some((file) => !FILES.includes(file))) return Response.json({ error: "unknown file" }, { status: 400 });
          this.set("files", only);
        }
        let rows = 0;
        for (const file of this.files()) {
          const head = await this.env.INDEX_BUCKET.head(version + file);
          if (!head) return Response.json({ error: `missing ${file}` }, { status: 404 });
          this.set(`size:${file}`, head.size);
          rows += Math.ceil(head.size / CHUNK);
        }
        // A test object holds only part of the files (to time a far region).
        if (url.searchParams.get("test") === "1") this.set("test", 1);
        this.set("version", version);
        this.set("expected_rows", rows);
        if (!this.meta.rows_written) this.set("rows_written", 0);
        return Response.json(this.stats());
      }
      case "/load":
        return this.load(version, url.searchParams.get("file"), Number(url.searchParams.get("from")), Number(url.searchParams.get("count")));
      case "/reopen": {
        // Adds files that joined the list after this object was completed.
        // Until "complete" is called again it answers "not loaded" and the
        // search reads R2.
        if (this.meta.version !== version) return Response.json({ error: "other version" }, { status: 409 });
        let added = 0;
        for (const file of this.files()) {
          if (this.meta[`size:${file}`]) continue;
          const head = await this.env.INDEX_BUCKET.head(version + file);
          if (!head) return Response.json({ error: `missing ${file}` }, { status: 404 });
          this.set(`size:${file}`, head.size);
          added += Math.ceil(head.size / CHUNK);
        }
        if (added > 0) {
          this.set("expected_rows", Number(this.meta.expected_rows) + added);
          this.set("complete", 0);
        }
        return Response.json(this.stats());
      }
      case "/complete": {
        for (const [at, file] of this.meta.test === "1" ? [] : FILES.entries()) {
          if (!this.files().includes(file)) continue;
          const have = this.sql.exec("SELECT count(*) AS n FROM blocks WHERE file = ?", at).one().n;
          if (have !== this.expected(file)) return Response.json({ error: `${file}: ${have} of ${this.expected(file)} rows` }, { status: 409 });
        }
        this.set("complete", 1);
        return Response.json(this.stats());
      }
      case "/stats":
        return Response.json(this.stats());
      case "/fail": // test switch: "error", "slow" or "" (off); forgotten when the object restarts
        this.failing = url.searchParams.get("mode") || null;
        return Response.json({ failing: this.failing });
      case "/wipe":
        await this.ctx.storage.deleteAll();
        this.meta = {};
        return Response.json({ wiped: true });
    }
    return new Response("not found", { status: 404 });
  }

  stats() {
    return { ...this.meta, rows: this.sql.exec("SELECT count(*) AS n FROM blocks").one().n, database_bytes: this.sql.databaseSize, failing: this.failing };
  }

  async load(version, file, from, count) {
    const at = FILES.indexOf(file);
    if (at < 0 || !this.files().includes(file) || this.meta.version !== version || this.meta.complete === "1") return Response.json({ error: "not loadable" }, { status: 409 });
    const last = Math.min(from + Math.min(count, 400), this.expected(file));
    if (!(from >= 0) || from >= last) return Response.json({ rows: 0 });
    const have = this.sql.exec("SELECT count(*) AS n FROM blocks WHERE file = ? AND chunk >= ? AND chunk < ?", at, from, last).one().n;
    if (have === last - from) return Response.json({ rows: 0, skipped: have });
    // The hard cap: whatever the caller does, no more than the files hold plus 5%.
    const written = Number(this.meta.rows_written);
    if (written + (last - from) > Math.floor(Number(this.meta.expected_rows) * WRITE_CAP)) {
      return Response.json({ error: "write cap reached", rows_written: written }, { status: 429 });
    }
    this.set("rows_written", written + (last - from));
    const object = await this.env.INDEX_BUCKET.get(version + file, { range: { offset: from * CHUNK, length: (last - from) * CHUNK } });
    const bytes = new Uint8Array(await object.arrayBuffer());
    for (let chunk = from; chunk < last; chunk++) {
      const start = (chunk - from) * CHUNK;
      this.sql.exec("INSERT OR REPLACE INTO blocks (file, chunk, data) VALUES (?, ?, ?)", at, chunk, bytes.slice(start, Math.min(start + CHUNK, bytes.length)));
    }
    return Response.json({ rows: last - from });
  }

  // Body: [[file name, offset, length], ...]. Answer: the ranges end to end,
  // their lengths in X-Lengths.
  async get(version, ranges) {
    if (this.failing === "error") return new Response("failing on purpose", { status: 500 });
    if (this.failing === "slow") await scheduler.wait(3000);
    if (this.meta.complete !== "1" || this.meta.version !== version) return new Response("not loaded for this index", { status: 409 });
    const parts = [];
    let rowsRead = 0;
    for (const [file, offset, length] of ranges.slice(0, MAX_RANGES)) {
      const at = FILES.indexOf(file);
      if (at < 0 || !(offset >= 0) || !(length > 0) || length > 4 * 1024 * 1024) return new Response("bad range", { status: 400 });
      // A file this object was never loaded with: let R2 answer.
      const size = Number(this.meta[`size:${file}`] ?? 0);
      if (!size) return new Response("file not loaded", { status: 409 });
      const first = Math.floor(offset / CHUNK);
      const last = Math.floor((offset + length - 1) / CHUNK);
      const cursor = this.sql.exec("SELECT data FROM blocks WHERE file = ? AND chunk >= ? AND chunk <= ? ORDER BY chunk", at, first, last);
      const joined = new Uint8Array((last - first + 1) * CHUNK);
      let filled = 0;
      for (const row of cursor) {
        joined.set(new Uint8Array(row.data), filled);
        filled += row.data.byteLength;
      }
      rowsRead += cursor.rowsRead;
      const skip = offset - first * CHUNK;
      const part = joined.subarray(Math.min(skip, filled), Math.min(skip + length, filled));
      // Anything but the whole range (cut only by the end of the file) means rows are missing.
      if (part.length !== Math.max(0, Math.min(length, size - offset))) return new Response("rows missing", { status: 500 });
      parts.push(part);
    }
    const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
    let at = 0;
    for (const part of parts) {
      out.set(part, at);
      at += part.length;
    }
    return new Response(out, { headers: { "X-Lengths": parts.map((part) => part.length).join(","), "X-Rows-Read": String(rowsRead) } });
  }
}

// Loading and testing only, behind a token; the search reaches the object
// through its binding, not through this door. `name` picks the object (the
// index version, or a test name); `hint` places a new one in another region.
export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (!env.ADMIN_TOKEN || request.headers.get("X-Admin-Token") !== env.ADMIN_TOKEN) return new Response("not found", { status: 404 });
    const name = url.searchParams.get("name") ?? url.searchParams.get("v");
    if (!name) return new Response("name?", { status: 400 });
    const hint = url.searchParams.get("hint");
    const stub = env.LOOKUP.get(env.LOOKUP.idFromName(name), hint ? { locationHint: hint } : undefined);
    if (url.pathname === "/time") {
      // Time calls to the object from here: n calls of k ranges each.
      const k = Math.min(64, Number(url.searchParams.get("k") ?? 1));
      const n = Math.min(60, Number(url.searchParams.get("n") ?? 20));
      const rows = Number(url.searchParams.get("rows") ?? 1000);
      const ms = [];
      let x = Number(url.searchParams.get("seed") ?? 1);
      for (let call = 0; call < n; call++) {
        const ranges = [];
        for (let i = 0; i < k; i++) {
          x = (x * 1103515245 + 12345) % 2147483648;
          ranges.push(["areas.bin", (x % rows) * CHUNK, CHUNK]);
        }
        const started = Date.now();
        const response = await stub.fetch(`https://lookup/get?v=${encodeURIComponent(url.searchParams.get("v"))}`, { method: "POST", body: JSON.stringify(ranges) });
        await response.arrayBuffer();
        ms.push(Date.now() - started);
      }
      return Response.json({ ms, colo: request.cf?.colo });
    }
    return stub.fetch(new Request(`https://lookup${url.pathname}${url.search}`, { method: "POST", body: request.method === "POST" ? request.body : "[]" }));
  },
};
