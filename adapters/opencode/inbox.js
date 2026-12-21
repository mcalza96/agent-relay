// opencode (v2) plugin: idle PM turns get their open commitments injected,
// and finished turns are measured. Install: `relay install` creates an
// entrypoint; this implementation stays in the skill.
//
// Dev sessions (subagents, with a parentID) never get injects. A failed
// nudge leaves one line in `.nudge.log` with the reason instead of staying
// silent: a plugin must never block a turn. After every `opencode upgrade`,
// run scripts/opencode_inbox_smoke.sh.
//
// El plugin no lanza procesos (PLUGIN-NO-LANZA, FONDO-A-EVENTOS): ni devs ni reap, y sin reloj.
// El despertar por correo nuevo lo lanza `inbox.send` (DESPERTAR-POR-EVENTO); al quedar inactivo,
// el plugin pregunta `relay compromiso mios` y inyecta el siguiente paso (COMPROMISO-C2).
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { raizGestion } from "../lib/gestion.js";
import { relayCmdPara } from "../lib/relay.js";

export function crear(PROJECT) {
// The mailbox is read from the project config on every use, never once at load: the service outlives a
// move of the mailbox, and on 2026-11-05 a path fixed at 11:55 kept writing to the old folder and
// recreated it every minute after the config changed at 12:54, while nobody watched the new one.
const root = () => join(raizGestion(PROJECT), "inbox");
const BIN = fileURLToPath(new URL("../../bin/relay", import.meta.url));
const RELAY = process.env.RELAY_PY || BIN;

// IDENTIDAD-AGENTE: el título de una sesión puede llevar el token acuñado
// (`PM-x · agente:<token>`, opencode serve comparte un proceso y no hay
// entorno por sesión). El buzón es siempre la primera ficha del título.
export function buzonDelTitulo(titulo) {
  return String(titulo || "").split(" · ")[0].trim();
}

// COMPROMISO-C2: an idle session asks one thing — its open commitments
// and their next action (`relay compromiso mios`) — and gets that answer
// injected as a synthetic message. `experimental.idle` is the SDK hook
// name (opencode fires it with `{sessionID, background}`; `background`
// is a list, so `[]` means idle and the guard checks `.length`).
// Returns the inject via ("synthetic"/"prompt"), or null when nothing
// is owed or the inject is unavailable.
async function pushCommitments(api, sessionID, title) {
  let out;
  try {
    const [cmd, ...args] = relayCmdPara(PROJECT, RELAY, "compromiso", "mios", root(), "--buzon", title, "--empuje");
    out = execFileSync(cmd, args, { encoding: "utf8", timeout: 5000 }).trim();
  } catch (e) {
    // A failed read leaves one line with the reason; the turn is never blocked. Own log next to
    // the mailbox, never `.bloqueos.log`: an unknown rule there counts as unparsed in firmas.
    try {
      const r = root();
      if (!existsSync(r)) return null;
      const limpio = String(title).replace(/"/g, "'");
      const reason = String((e && e.stderr) || (e && e.message) || e).replace(/\s+/g, " ").slice(0, 200);
      appendFileSync(join(r, ".nudge.log"), `${new Date().toISOString()} ${sessionID} "compromiso mios --buzon ${limpio}" ${reason}\n`, "utf8");
    } catch {}
    return null;
  }
  if (!out) return null;
  return injectTurnEnd(api, sessionID, out);
}

// DESPERTAR-EN-BORDE: the idle edge hands back the mail a busy wake left
// pending. The core decides and delivers (`relay borde`); the plugin only
// reports that this session went inactive, before `compromiso mios`.
// Fail-open: a failed call never blocks the turn.
function borde(projectDir, relayPy, root, sessionID) {
  try {
    const [cmd, ...args] = relayCmdPara(
      projectDir, relayPy, "borde", root, "--sesion", sessionID, "--estado", "idle",
    );
    return execFileSync(cmd, args, { encoding: "utf8", timeout: 15000 }).trim();
  } catch {
    return "";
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
// compromiso mios push only runs when turn-end did not keep the turn.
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
// The core reads the holder's open commitments (COMPROMISO-C2), so the
// consult carries `--to` (this session's mailbox) and `--inbox`.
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
      return { status: "block", reason: parsed.reason };
    }
    if (parsed && typeof parsed.systemMessage === "string" && parsed.systemMessage) {
      return { status: "tope", systemMessage: parsed.systemMessage };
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
    // inactividad del dev los vigila el motor.
    await api.session.hook("context", async (req) => {
      try {
        const last = req.messages?.at(-1);
        if (last?.role !== "user" || !Array.isArray(last.content)) return; // once per turn
        turnEndPushed.delete(req.sessionID); // a new turn may be pushed again
        // MAPA-COMPACTACION: a dev session (subagent: parentID) that
        // compacted gets the code map of what it already changed, once,
        // injected as a synthetic turn. The adapter only forwards this
        // turn event; the core probes the harness store for the
        // compaction, runs `[mapa] compactacion` over the worktree diff,
        // records the delivery and prints the section (nothing when
        // owed nothing). PM sessions get theirs through the wake anchor.
        // Fail-silent: a failed consulta never blocks the turn.
        const sesion = await api.session.get({ sessionID: req.sessionID }).catch(() => null);
        if (sesion?.parentID) {
          try {
            const [cmd, ...args] = relayCmdPara(
              PROJECT, RELAY, "mapa-compactacion", root(), "--sesion", req.sessionID, "--worktree", PROJECT,
            );
            const out = execFileSync(cmd, args, { encoding: "utf8", timeout: 20000 }).trim();
            if (out) {
              const via = await injectTurnEnd(api, req.sessionID, out);
              if (via) measure(root(), req.sessionID, "push", `mapa-compactacion:${via}`);
            }
          } catch {}
        }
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
        if (session.title.startsWith("dev ")) {
          measure(root(), sid, "idle-no-push", "dev");
          return; // one-shot root dev: no idle push, stopped or otherwise (DETENER-ABORTA-SESION)
        }
        // The edge first: deliver what a busy wake left pending. Then the
        // turn-end policy and the commitment push, as before.
        borde(PROJECT, RELAY, root(), sid);
        const stopActive = turnEndPushed.has(sid);
        const lastText = await readLastAssistant(api, sid);
        if (!lastText) {
          const via = await pushCommitments(api, sid, buzonDelTitulo(session.title));
          if (via) {
            turnEndPushed.add(sid);
            measure(root(), sid, "push", `compromiso:${via}`);
          } else {
            measure(root(), sid, "idle-no-push", "no-message");
          }
          return;
        }
        const consulted = checkTurnEnd(PROJECT, RELAY, lastText, stopActive, buzonDelTitulo(session.title), root());
        if (consulted.status === "block" && !stopActive) {
          const via = await injectTurnEnd(api, sid, consulted.reason);
          if (via) {
            turnEndPushed.add(sid);
            measure(root(), sid, "push", `injected:${via}`);
            return; // the turn continues; the compromiso push waits for the next idle
          }
          measure(root(), sid, "push", "injected:failed");
          return;
        }
        // Turn-end did not keep the turn: ask the open commitments once.
        // Skipped when this turn already injected (stopActive), so an
        // idle retry never pushes twice.
        if (!stopActive) {
          const via = await pushCommitments(api, sid, buzonDelTitulo(session.title));
          if (via) {
            turnEndPushed.add(sid);
            measure(root(), sid, "push", `compromiso:${via}`);
            return;
          }
        }
        if (consulted.status === "error") measure(root(), sid, "idle-no-push", "core-error");
        else if (consulted.status === "tope") measure(root(), sid, "idle-no-push", "tope");
        else if (stopActive || consulted.status === "block") {
          measure(root(), sid, "idle-no-push", "already-pushed");
        } else measure(root(), sid, "idle-no-push", "no-promise");
      } catch {}
    });
  },
};

}
export default crear(process.cwd());
