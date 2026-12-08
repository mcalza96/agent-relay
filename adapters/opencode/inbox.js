// opencode (v2) plugin: every PM turn starts with its own unread messages from inbox/.
// Install: `relay install` creates an entrypoint; this implementation stays in the skill.
//
// It appends `relay inbox pending --titulo <título> --sesion <id>` to the user's message right
// before the model call. Python resuelve la identidad en buzon_propio(): AGENT_RELAY_BUZON,
// el último buzón que esa sesión leyó con `relay inbox read`, o el título si nombra un buzón
// exacto; sin identidad conocida no imprime nada, así ninguna sesión ve buzones ajenos. The line is
// not stored in the session, so it neither grows the history nor shows up after it was acked.
// Dev sessions (subagents, with a parentID) never get it. A failed nudge leaves one line in
// `.nudge.log` with the reason instead of staying silent: a plugin must never block a turn. After every `opencode upgrade`, run scripts/opencode_inbox_smoke.sh.
//
// El plugin no lanza procesos (PLUGIN-NO-LANZA, FONDO-A-EVENTOS): ni devs ni reap, y sin reloj.
// El despertar por correo nuevo lo lanza `inbox.send` (DESPERTAR-POR-EVENTO); al quedar inactivo,
// `relay mandate nudge --send` solo deja un mensaje y ese evento despierta.
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { raizGestion } from "../lib/gestion.js";
import { relayCmdPara } from "../lib/relay.js";

export function crear(PROJECT) {
// The mailbox is read from the project config on every use, never once at load: the service outlives a
// move of the mailbox, and on 2026-11-05 a path fixed at 11:55 kept writing to the old folder and
// recreated it every minute after the config changed at 12:54, while nobody watched the new one.
const root = () => join(raizGestion(PROJECT), "inbox");
const SCRIPTS = dirname(fileURLToPath(new URL("../../scripts/relay.py", import.meta.url)));
const RELAY = process.env.RELAY_PY || join(SCRIPTS, "relay.py");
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

// MANDATO-OPENCODE (owner 2026-12-07): an idle PM with a live mandate gets its next work as an
// [encargo], which wakes it like any message; the core stops after the same list three times.
// MANDATO-EMPUJE-OPENCODE: the SDK idle hook is `experimental.idle` on `session.hook`
// (opencode fires `trigger("session", "experimental.idle", {sessionID, background})` and its own
// goal plugin reads the same shape). `background` is the list of running background items, and
// an empty list is truthy in JS, so the guard checks `.length`: `[]` means idle.
function nudge(title, sessionID) {
  try {
    const [cmd, ...args] = relayCmdPara(PROJECT, RELAY, "mandate", "nudge", "--inbox", root(), "--to", title, "--send");
    execFileSync(cmd, args, { encoding: "utf8", timeout: 5000 });
  } catch (e) {
    // A failed send leaves one line with the reason; the turn is never blocked. Own log next to
    // the mailbox, never `.bloqueos.log`: an unknown rule there counts as unparsed in firmas.
    try {
      const r = root();
      if (!existsSync(r)) return;
      const limpio = String(title).replace(/"/g, "'");
      const reason = String((e && e.stderr) || (e && e.message) || e).replace(/\s+/g, " ").slice(0, 200);
      appendFileSync(join(r, ".nudge.log"), `${new Date().toISOString()} ${sessionID} "mandate nudge --to ${limpio}" ${reason}\n`, "utf8");
    } catch {}
  }
}

return {
  id: "scrum-kanban-agents.inbox",
  setup: async (api) => {
    // FONDO-A-EVENTOS parte 5: sin reloj. El despertar lo lanza `inbox.send`; terminado e
    // inactividad del dev los vigila su drenador (`scripts/drenador_dev.py`).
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
    await api.session.hook("experimental.idle", async (req) => {
      try {
        if (req?.background?.length) return; // its own background work will wake it
        const session = await api.session.get({ sessionID: req.sessionID });
        if (session?.parentID || !session?.title) return; // devs are one-shot
        nudge(session.title, req.sessionID);
      } catch {}
    });
  },
};

}
export default crear(process.cwd());
