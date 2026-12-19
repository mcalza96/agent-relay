import { atom, read, update } from 'claude-code'
import type { Register } from 'claude-code'

import type { Avisados } from '../types'

// IDs ya avisados por (raíz, buzón): sobreviven a un reload. Lo que se leyó y
// marcó durante un turno no vuelve como prompt al terminar (AVISOS-VIEJOS).
const avisados = atom(
  { plugin: 'buzon-relay', key: 'avisados' } as const,
  {} as Avisados,
  { shape: 'avisados-r3' },
)

// Turno del hilo principal en curso: no se inyecta nada mientras dura.
let enTurno = false

// IDENTIDAD-AGENTE: token acuñado por relay para esta sesión (sobrevive a
// `/clear`). Se lee una vez por evento y viaja a cada comando hijo.
let tokenAgente: string | undefined

type Revisar = (ruta: string) => Promise<void>
let revisar: Revisar | null = null
let raizInbox: string | null = null
let rutaBuzon: string | null = null
// BUZON-RERESUELVE: the mailbox is asked again on every idle edge. A session
// whose role changed after it started (re-registered under another mailbox)
// otherwise watched its old mailbox for the rest of its life.
let reresolver: (() => Promise<void>) | null = null
// DESPERTAR-EN-BORDE: el borde de inactividad se llama en `turn.complete`,
// antes de revisar el buzón; lo arma `session.start` con la sesión y el buzón.
let borde: (() => Promise<void>) | null = null

type Quien = { inbox: string; buzon: string | null }

// `sesion_turno` y `exigir_registro` leen estas variables cuando el puerto no
// tiene reloj: el plugin conoce la sesión y el buzón y se los pasa al delegado.
function entorno(sesion: string | undefined, buzon?: string | null) {
  return {
    ...(sesion ? { AGENT_RELAY_SESION: sesion } : {}),
    ...(buzon ? { AGENT_RELAY_BUZON: buzon } : {}),
    ...(tokenAgente ? { AGENT_RELAY_AGENTE: tokenAgente } : {}),
  }
}

async function leerToken($: any): Promise<void> {
  tokenAgente = (await $.env.get('AGENT_RELAY_AGENTE'))?.trim() || undefined
}

// IDENTIDAD-POR-REGISTRO: el plugin no adivina rutas. `relay quien` (el núcleo)
// dice la carpeta de buzones y el buzón de esta sesión; sin respuesta, no vigila.
async function argvDe($: any): Promise<string[] | null> {
  const relay = (await $.env.get('AGENT_RELAY_RELAY'))?.trim()
  if (!relay) return null
  try {
    const valor: unknown = JSON.parse(relay)
    const argv = Array.isArray(valor)
      ? valor.filter((x): x is string => typeof x === 'string')
      : []
    return argv.length ? argv : null
  } catch {
    return null
  }
}

async function quien(
  $: any, argv: string[], cwd: string, sesion: string | undefined,
): Promise<Quien | null> {
  const orden = [...argv, 'quien', cwd, ...(sesion ? ['--sesion', sesion] : [])]
  try {
    const r = await $.process.run(orden, { cwd, timeoutMs: 15_000, env: entorno(sesion) })
    if (r.exitCode !== 0) return null
    const d: unknown = JSON.parse(r.stdout)
    if (!d || typeof d !== 'object') return null
    const { inbox, buzon } = d as Record<string, unknown>
    if (typeof inbox !== 'string' || !inbox) return null
    return {
      inbox: inbox.replace(/\/+$/, ''),
      buzon: typeof buzon === 'string' && buzon ? buzon : null,
    }
  } catch {
    return null
  }
}

// El evento puede no traer id (session.start, classic.SessionStart). Orden:
// id del evento, `$.session.id()` y, como último respaldo, la variable
// CLAUDE_CODE_SESSION_ID (en el proceso principal de Claude Code no existe).
async function idSesion($: any, e: any): Promise<string | undefined> {
  const delEvento = [e?.sessionId, e?.session_id].find(x => typeof x === 'string' && x)
  if (delEvento) return delEvento as string
  try {
    const api = (await $.session.id())?.trim?.()
    if (api) return api
  } catch {
    // sin id de API: sigue al respaldo del entorno
  }
  return (await $.env.get('CLAUDE_CODE_SESSION_ID'))?.trim() || undefined
}

export const register: Register = on => {
  on('turn.start', async ($, e, next) => {
    if (e.agentId === undefined) enTurno = true
    return next(e)
  })
  on('turn.complete', async ($, e, next) => {
    if (e.agentId === undefined) {
      enTurno = false
      // Lo que llegó durante el turno se atiende al quedar inactiva, sin reloj:
      // primero se reresuelve el buzón, luego el borde entrega lo pendiente en
      // el núcleo y al final se revisa la ruta vigente.
      void (async () => {
        if (reresolver) await reresolver()
        if (borde) await borde().catch(() => undefined)
        if (revisar && rutaBuzon) await revisar(rutaBuzon)
      })()
    }
    return next(e)
  })

  // P0 (2.1.332): el plugin expone `classic.FileChanged`. Vigilamos el buzón
  // por evento, sin reloj y sin lanzar procesos mientras no cambia.
  on('classic.SessionStart', async ($, e, next) => {
    const r = (await next(e)) ?? {}
    await leerToken($)
    const argv = await argvDe($)
    if (!argv) return r
    const q = await quien($, argv, e.cwd.replace(/[\\/]+$/, ''), await idSesion($, e))
    if (!q?.buzon) {
      $.ui.status(q ? 'buzón: sin buzón resuelto' : 'buzón: relay quien falló')
      return r
    }
    return { ...r, watchPaths: [...(r.watchPaths ?? []), `${q.inbox}/${q.buzon}.md`] }
  })

  on('session.start', async ($, e, next) => {
    revisar = null
    borde = null
    raizInbox = null
    rutaBuzon = null
    reresolver = null
    if (!e.isInteractive) return next(e)  // una sesión -p ya la despierta el driver

    await leerToken($)
    const argv = await argvDe($)
    if (!argv) {
      $.ui.status('buzón: sin AGENT_RELAY_RELAY')
      return next(e)
    }

    const sesion = await idSesion($, e)
    const q = await quien($, argv, e.cwd.replace(/[\\/]+$/, ''), sesion)
    if (!q?.buzon) {
      $.ui.status(q ? 'buzón: sin buzón resuelto' : 'buzón: relay quien falló')
      return next(e)
    }
    raizInbox = q.inbox
    let rutaInicial = `${q.inbox}/${q.buzon}.md`
    rutaBuzon = rutaInicial
    // Línea base: sin correo nuevo no se lanza ningún proceso.
    let ultimoMtime = (await $.fs.stat(rutaInicial).catch(() => undefined))?.mtimeMs ?? 0
    let ocupado = false
    let raizFija = q.inbox
    let buzon = q.buzon
    const cwd = e.cwd.replace(/[\\/]+$/, '')
    reresolver = async () => {
      const nuevo = await quien($, argv, cwd, sesion)
      if (!nuevo?.buzon) return
      const ruta = `${nuevo.inbox}/${nuevo.buzon}.md`
      if (ruta === rutaInicial) return
      raizFija = nuevo.inbox
      buzon = nuevo.buzon
      rutaInicial = ruta
      rutaBuzon = ruta
      raizInbox = nuevo.inbox
      ultimoMtime = 0  // the new mailbox's unread mail is read at once
      $.ui.status(`buzón: ahora ${buzon}`)
    }

    // El borde de inactividad: el núcleo decide y entrega lo pendiente.
    // Fail-open: un fallo del comando nunca frena el turno.
    borde = async () => {
      if (!sesion) return
      await $.process.run([...argv, 'borde', raizFija, '--sesion', sesion, '--estado', 'idle'], {
        cwd, timeoutMs: 15_000, env: entorno(sesion, buzon),
      })
    }

    revisar = async (ruta: string) => {
      if (ocupado || enTurno) return
      if (ruta !== rutaInicial) return  // el único archivo que dispara la lectura
      const st = await $.fs.stat(ruta).catch(() => undefined)
      if (!st || st.mtimeMs === ultimoMtime) return
      ultimoMtime = st.mtimeMs
      ocupado = true
      try {
        const root = raizFija
        const r = await $.process.run([...argv, 'inbox', 'read', root, buzon], {
          cwd: e.cwd, timeoutMs: 15_000, env: entorno(sesion, buzon),
        })
        if (r.exitCode !== 0) {
          $.ui.status(`buzón: error al leer (${r.exitCode})`)
          return
        }
        const ids = [...r.stdout.matchAll(/^(M-\d+) /gm)].map(m => m[1] ?? '')
        $.ui.status(ids.length ? `buzón: ${ids.length} sin leer` : undefined)
        const clave = `${root}|${buzon}`
        const vistos = (await read($, avisados))?.[clave] ?? []
        // An answer that already closed an obligation is recorded, not woken on:
        // it shows up with the next message that does need action.
        const c = await $.process.run([...argv, 'inbox', 'read', root, buzon, '--closers'], {
          cwd: e.cwd, timeoutMs: 15_000, env: entorno(sesion, buzon),
        })
        const cierran = c.exitCode === 0 ? c.stdout.split('\n').map(l => l.trim()) : []
        // A silent system notice does not wake either: the core decides by
        // class mode (`--silenciosos`); it stays unread for the next wake.
        const s = await $.process.run([...argv, 'inbox', 'read', root, buzon, '--silenciosos'], {
          cwd: e.cwd, timeoutMs: 15_000, env: entorno(sesion, buzon),
        })
        const silenciosos = s.exitCode === 0 ? s.stdout.split('\n').map(l => l.trim()) : []
        const nuevos = ids.filter(
          id => !vistos.includes(id) && !cierran.includes(id) && !silenciosos.includes(id),
        )
        if (!nuevos.length || enTurno) return
        // Marca antes de submit: un prompt droppado no se repite.
        await update($, avisados, previos => ({
          ...previos,
          [clave]: [...(previos[clave] ?? []), ...nuevos].slice(-500),
        }))
        void $.prompt.submit({
          text: `Llegaron mensajes nuevos al buzón ${buzon} (${nuevos.join(', ')}). Léelos y actúa:\n\n${r.stdout.slice(0, 3000)}`,
        })
      } catch {
        $.ui.status('buzón: error al revisar avisos')
      } finally {
        ocupado = false
      }
    }
    return next(e)
  })

  on('classic.FileChanged', async ($, e, next) => {
    if (revisar && e.event !== 'unlink' && e.file_path) void revisar(e.file_path)
    const r = await next(e)
    // After a re-resolve the watch list follows the current mailbox.
    if (rutaBuzon && e.file_path && e.file_path !== rutaBuzon) {
      return { ...(r ?? {}), watchPaths: [rutaBuzon] }
    }
    return r
  })
}
