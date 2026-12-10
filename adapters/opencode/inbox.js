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

// TURN-END-OPENCODE-VIVO (owner 2026-12-09): every idle outcome leaves one
// line in `<inbox>/.turn-end.log` (date, session, push or idle-no-push,
// injected yes/no, via synthetic/prompt), so a live `experimental.idle` is
// provable by counting lines instead of guessing. Same line shape as
// `.bloqueos.log` (`date sid "cmd" rule [extra]`), but its own file: only
// guard rules belong in `.bloqueos.log`, anything else pollutes its firmas.
const TURN_END_LOG = ".turn-end.log";

// One line per idle outcome; never creates the mailbox folder. Fail-silent:
// measurement must never block a turn.
function measure(root, sessionID, event, extra = "") {
  try {
    if (!existsSync(root)) return;
    const linea =
      `${new Date().toISOString()} ${sessionID} "turn-end" ${event}${extra ? " " + extra : ""}\n`;
    appendFileSync(join(root, TURN_END_LOG), linea, "utf8");
  } catch {}
}
// TURN-END-OPENCODE (owner 2026-12-09): an idle PM whose closing message
// promises work with nothing running keeps the turn. The core decides
// (`relay turn-end` reads stdin JSON, no transcript_path); on
// `decision: block` the reason is injected as a synthetic message, which the
// loop treats as new input and keeps the turn. Order: turn-end first, the
// mandate nudge only runs when turn-end did not keep the turn.
function textOfMessage(msg) {
  if (typeof msg?.content === "string") return msg.content;
  // The `session.context` shape (opencode v2 plugin SDK): a user message
  // carries its text at the top level, an assistant one in content parts.
  if ((msg?.role ?? msg?.type) === "user" && typeof msg?.text === "string") return msg.text;
  const content = Array.isArray(msg?.content) ? msg.content : msg?.data?.content;
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  const parts = [];
  for (const p of content) {
    if (typeof p === "string") parts.push(p);
    else if (p && typeof p === "object") {
      if (typeof p.text === "string" && (p.type === "text" || !p.type)) parts.push(p.text);
    }
  }
  return parts.join("\n");
}

function lastAssistantText(messages) {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if ((m?.role ?? m?.type) !== "assistant") continue;
    const t = textOfMessage(m).trim();
    if (t) return t;
  }
  return "";
}

async function readLastAssistant(api, sessionID) {
  try {
    let messages = null;
    // The v2 plugin SDK reads the transcript with `session.context`; there is
    // no `session.messages` (opencode 2.3.1 exposes hook, list, create, get,
    // remove, switchAgent, switchModel, prompt, generate, command, compact,
    // synthetic, interrupt, update, move, wait, context, instructions). `get`
    // returns the session info without messages, so asking it first always
    // came back empty and the turn never pushed. The legacy `messages` shape
    // stays as a fallback for other harnesses.
    if (typeof api?.session?.context === "function") {
      const res = await api.session.context({ sessionID });
      messages = Array.isArray(res) ? res : (res?.messages ?? res?.data ?? null);
    }
    if (!messages && typeof api?.session?.messages === "function") {
      const res = await api.session.messages({ sessionID });
      messages = Array.isArray(res) ? res : (res?.messages ?? res?.data ?? null);
    }
    if (!messages) {
      const session = await api.session.get({ sessionID });
      if (Array.isArray(session?.messages)) messages = session.messages;
      else if (Array.isArray(session?.data?.messages)) messages = session.data.messages;
    }
    if (!Array.isArray(messages)) return "";
    return lastAssistantText(messages);
  } catch {
    return "";
  }
}

// Fail-open: any error (or empty output, or unparsable JSON) lets the turn close.
// TURN-END-PENDIENTES: the core also reads the PM's own pending list, so the
// consult carries `--to` (this session's mailbox) and `--inbox`, like the
// mandate nudge. A pendientes block also reports its count (`pendientes`),
// and the cap answers `systemMessage` with `tope` instead of a decision.
function checkTurnEnd(projectDir, relayPy, text, stopActive, to, inbox) {
  try {
    const [cmd, ...args] = relayCmdPara(projectDir, relayPy, "turn-end", "--to", to, "--inbox", inbox);
    const payload = JSON.stringify({ last_assistant_message: text, stop_hook_active: !!stopActive });
    const out = execFileSync(cmd, args, { encoding: "utf8", timeout: 5000, input: payload }).trim();
    if (!out) return { status: "pass" };
    let parsed;
    try {
      parsed = JSON.parse(out);
    } catch {
      return { status: "error" };
    }
    if (parsed && parsed.decision === "block" && typeof parsed.reason === "string" && parsed.reason) {
      const n = typeof parsed.pendientes === "number" ? parsed.pendientes : 0;
      return { status: "block", reason: parsed.reason, pendientes: n };
    }
    if (parsed && typeof parsed.systemMessage === "string" && parsed.systemMessage) {
      return { status: "tope", systemMessage: parsed.systemMessage, tope: parsed.tope };
    }
    return { status: "pass" };
  } catch {
    return { status: "error" };
  }
}

async function injectTurnEnd(api, sessionID, reason) {
  try {
    if (typeof api?.session?.synthetic === "function") {
      await api.session.synthetic({ sessionID, text: reason });
      return "synthetic";
    }
    if (typeof api?.session?.prompt === "function") {
      await api.session.prompt({ sessionID, text: reason });
      return "prompt";
    }
    return null;
  } catch {
    return null;
  }
}

return {
  id: "scrum-kanban-agents.inbox",
  setup: async (api) => {
    // One turn-end push per turn: after an inject, the next idle of the same
    // turn reports stop_hook_active so the core lets it close (and a retry
    // never injects twice). A new user message starts a new turn.
    const turnEndPushed = new Set();
    // FONDO-A-EVENTOS parte 5: sin reloj. El despertar lo lanza `inbox.send`; terminado e
    // inactividad del dev los vigila su drenador (`scripts/drenador_dev.py`).
    await api.session.hook("context", async (req) => {
      try {
        const last = req.messages?.at(-1);
        if (last?.role !== "user" || !Array.isArray(last.content)) return; // once per turn
        turnEndPushed.delete(req.sessionID); // a new turn may be pushed again
        const session = await api.session.get({ sessionID: req.sessionID });
        if (session?.parentID) return; // a one-shot dev
        const text = pending(session?.title, req.sessionID);
        if (text) last.content.push({ type: "text", text });
      } catch {}
    });
    await api.session.hook("experimental.idle", async (req) => {
      try {
        const sid = req.sessionID;
        if (req?.background?.length) {
          measure(root(), sid, "idle-no-push", "background");
          return; // its own background work will wake it
        }
        const session = await api.session.get({ sessionID: sid });
        if (session?.parentID || !session?.title) {
          measure(root(), sid, "idle-no-push", session?.parentID ? "dev" : "no-title");
          return; // devs are one-shot
        }
        const stopActive = turnEndPushed.has(sid);
        const lastText = await readLastAssistant(api, sid);
        if (!lastText) {
          measure(root(), sid, "idle-no-push", "no-message");
          nudge(session.title, sid);
          return;
        }
        const consulted = checkTurnEnd(PROJECT, RELAY, lastText, stopActive, session.title, root());
        if (consulted.status === "block" && !stopActive) {
          const via = await injectTurnEnd(api, sid, consulted.reason);
          if (via) {
            turnEndPushed.add(sid);
            const que = consulted.pendientes > 0
              ? `pendientes:${consulted.pendientes} injected:${via}`
              : `injected:${via}`;
            measure(root(), sid, "push", que);
            return; // the turn continues; the mandate nudge waits for the next idle
          }
          measure(root(), sid, "push", "injected:failed");
          return;
        }
        // The dedup guard (stopActive) or the core let the turn close this time.
        if (consulted.status === "error") measure(root(), sid, "idle-no-push", "core-error");
        else if (consulted.status === "tope" && consulted.tope === "pendientes") {
          measure(root(), sid, "idle-no-push", "tope-pendientes");
        } else if (stopActive || consulted.status === "block") {
          measure(root(), sid, "idle-no-push", "already-pushed");
        } else measure(root(), sid, "idle-no-push", "no-promise");
        nudge(session.title, sid);
      } catch {}
    });
  },
};

}
export default crear(process.cwd());
