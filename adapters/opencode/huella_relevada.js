// SESION-RELEVADA cache fingerprint for the opencode harness.
// Self-registering side-effect module, imported by `guard.js` so the shared
// guard (`lib/shell_guard.js`) holds no harness, database or registry names.
// Stat on the registry (never read: the verdict always comes from
// `inbox relevada`), mailbox names, the v2 row and indexed transcript
// counters. Two stats plus indexed reads (~ms); any doubt means no
// fingerprint and the query runs as before.
import { readdirSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { join } from "node:path";
import { setHuellaRelevada } from "../lib/shell_guard.js";

let _DbSync;
function huellaRelevada(root, sessionID) {
  let registry;
  try {
    const reg = statSync(join(root, ".pm-sessions.json"));
    registry = `${reg.mtimeMs}:${reg.size}`;
  } catch (e) {
    if (e?.code !== "ENOENT") return null;
    registry = "no-registry";
  }
  const boxes = readdirSync(root).filter(n => n.endsWith(".md")).sort().join(",");
  const dbPath = (process.env.OPENCODE_DB || "").trim() ||
    join(homedir(), ".local", "share", "opencode", "opencode.db");
  const st = statSync(dbPath);
  if (_DbSync === undefined) {
    try {
      _DbSync = createRequire(import.meta.url)("node:sqlite").DatabaseSync;
    } catch {
      _DbSync = null;
    }
  }
  if (!_DbSync) return null;
  const db = new _DbSync(dbPath, { readOnly: true });
  try {
    const row = db.prepare("select parent_id, title, directory, time_archived from session_v2 where id = ?").get(sessionID);
    const agg = db.prepare("select count(*) as n, max(time_created) as mx from session_message where session_id = ?").get(sessionID);
    if (!agg) return null;
    return [registry, boxes, st.mtimeMs, st.size,
      JSON.stringify(row ?? null), agg.n, agg.mx].join("|");
  } finally {
    db.close();
  }
}
setHuellaRelevada(huellaRelevada);
