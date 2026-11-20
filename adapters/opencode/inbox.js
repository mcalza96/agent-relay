// opencode (v2) plugin: every PM turn starts with its own unread messages from inbox/.
// Install: scripts/install.py creates an entrypoint; this implementation stays in the skill.
//
// It appends `relay inbox pending --titulo <título> --sesion <id>` to the user's message right
// before the model call. Python resuelve la identidad en buzon_propio(): AGENT_RELAY_BUZON,
// el último buzón que esa sesión leyó con `relay inbox read`, o el título si nombra un buzón
// exacto; sin identidad conocida no imprime nada, así ninguna sesión ve buzones ajenos. The line is
// not stored in the session, so it neither grows the history nor shows up after it was acked.
// Dev sessions (subagents, with a parentID) never get it. Any failure is ignored: a plugin must
// never block a turn. After every `opencode upgrade`, run scripts/opencode_inbox_smoke.sh.
//
// It also wakes idle PMs: it watches inbox/ and, on any change to a mailbox, starts the
// dispatcher for it. `relay despertar` reads the mailbox→driver registry and calls that harness's
// driver; with no registered session, no driver, or a desktop-app session, it logs one line
// and does nothing (`relay inbox check` catches the unread mail: hook+check, no new mechanisms).
// It runs here because the service outlives every turn; a waker started from a PM's shell command
// left no trace in a real run. The dispatcher decides whether there is anything new to wake for.
//
// Lanzador: el PM deja `relay inbox lanzar --pm PM-x --ticket CAL-n --prompt <ruta>`
// que escribe en `inbox/.lanzar/`. El plugin observa esa carpeta y arranca la sesión del dev con
// `opencode run`. Vive en el servicio (igual que wake.py) porque un hijo del shell del PM no
// sobrevive al turno. Tope: 10 devs en la máquina, sin tope por PM (documentado en lanzar.py).
import { execFileSync, spawn } from "node:child_process";
import { watch } from "node:fs";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { raizGestion } from "../lib/gestion.js";
import { relayCmdPara } from "../lib/relay.js";

export function createInbox(PROJECT) {
// The mailbox is read from .scrum.toml on every use, never once at load: the service outlives a
// move of the mailbox, and on 2026-11-05 a path fixed at 11:55 kept writing to the old folder and
// recreated it every minute after .scrum.toml changed at 12:54, while nobody watched the new one.
const root = () => join(raizGestion(PROJECT), "inbox");
const SCRIPTS = dirname(fileURLToPath(new URL("../../scripts/relay.py", import.meta.url)));
const RELAY = process.env.RELAY_PY || join(SCRIPTS, "relay.py");
const LANZAR = join(SCRIPTS, "../adapters/opencode/lanzar.py");
const timers = new Map();
let lanzarTimer = null;

function wake(file) {
  const m = /^([A-Za-z0-9][A-Za-z0-9._-]*)\.md$/.exec(file ?? "");
  if (!m) return;
  clearTimeout(timers.get(m[1])); // one write fires several events
  timers.set(m[1], setTimeout(() => {
    timers.delete(m[1]);
    try {
      const [cmd, ...args] = relayCmdPara(PROJECT, RELAY, "despertar", root(), m[1]);
      spawn(cmd, args, { detached: true, stdio: "ignore" }).unref();
    } catch {}
  }, 2000));
}

function run(cmd, ...args) {
  if (!existsSync(root())) return; // a stale mailbox: never recreate it
  try { spawn(cmd, args, { detached: true, stdio: "ignore" }).unref(); } catch {}
}

function lanzarKick() {
  if (lanzarTimer) clearTimeout(lanzarTimer);
  lanzarTimer = setTimeout(() => {
    lanzarTimer = null;
    run("python3", LANZAR, root(), "--repo", PROJECT);
  }, 800);
}

function pending(title, sessionID) {
  try {
    const [cmd, ...args] = relayCmdPara(PROJECT, RELAY, "inbox", "pending", root());
    if (title) args.push("--titulo", title); // la regla «existe un buzón con ese nombre» vive en Python
    if (sessionID) args.push("--sesion", sessionID); // la identidad por sesión vive en Python (buzon_propio)
    return execFileSync(cmd, args, { encoding: "utf8", timeout: 3000 }).trim();
  } catch {
    return "";
  }
}

return {
  id: "scrum-kanban-agents.inbox",
  setup: async (api) => {
    // Watch the mailbox and its launch queue; every minute re-read .scrum.toml and re-arm the
    // watchers if the mailbox moved. A folder that does not exist is not watched or written.
    let armed = null, watchers = [];
    const arm = () => {
      const r = root();
      if (r === armed) return;
      for (const w of watchers) try { w.close(); } catch {}
      watchers = [];
      armed = existsSync(r) ? r : null;
      if (!armed) return;
      try { watchers.push(watch(r, (_, file) => { wake(file); if (file === ".lanzar") lanzarKick(); })); } catch {}
      const qdir = join(r, ".lanzar");
      try { if (existsSync(qdir)) watchers.push(watch(qdir, () => lanzarKick())); } catch {}
      lanzarKick(); // a queue left from before the restart or the move
    };
    arm();
    setInterval(() => {
      arm();
      run("python3", LANZAR, root(), "--repo", PROJECT);   // the retry re-evaluates freed caps
      try {
        const [cmd, ...args] = relayCmdPara(PROJECT, RELAY, "despertar", "--reap", PROJECT);
        run(cmd, ...args); // the app repo, never the mailbox: its commits carry the candados
      } catch {}
    }, 60_000);
    await api.session.hook("context", async (req) => {
      try {
        const last = req.messages?.at(-1);
        if (last?.role !== "user" || !Array.isArray(last.content)) return; // once per turn
        const session = await api.session.get({ sessionID: req.sessionID });
        if (session?.parentID) return; // a one-shot dev
        const text = pending(session?.title, req.sessionID);
        if (text) last.content.push({ type: "text", text });
      } catch {}
    });
  },
};

}
export default createInbox(process.cwd());
