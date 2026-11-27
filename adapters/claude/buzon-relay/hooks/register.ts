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

type Revisar = (ruta: string) => Promise<void>
let revisar: Revisar | null = null
let raizInbox: string | null = null
let rutaBuzon: string | null = null

export const register: Register = on => {
  on('turn.start', async ($, e, next) => {
    if (e.agentId === undefined) enTurno = true
    return next(e)
  })
  on('turn.complete', async ($, e, next) => {
    if (e.agentId === undefined) {
      enTurno = false
      // Lo que llegó durante el turno se atiende al quedar inactiva, sin reloj.
      if (revisar && rutaBuzon) void revisar(rutaBuzon)
    }
    return next(e)
  })

  // P0 (2.1.332): el plugin expone `classic.FileChanged`. Vigilamos el buzón
  // por evento, sin reloj y sin lanzar procesos mientras no cambia.
  on('classic.SessionStart', async ($, e, next) => {
    const r = (await next(e)) ?? {}
    if (!(await $.env.get('AGENT_RELAY_RELAY'))?.trim()) return r
    const raiz = e.cwd.replace(/[\\/]+$/, '')
    const buz = (await $.env.get('AGENT_RELAY_BUZON'))?.trim()
    const rutas = [`${raiz}/inbox`]
    if (buz) rutas.push(`${raiz}/inbox/${buz}.md`)
    return { ...r, watchPaths: [...(r.watchPaths ?? []), ...rutas] }
  })

  on('session.start', async ($, e, next) => {
    revisar = null
    raizInbox = null
    rutaBuzon = null
    if (!e.isInteractive) return next(e)  // una sesión -p ya la despierta el driver

    const relay = (await $.env.get('AGENT_RELAY_RELAY'))?.trim()
    if (!relay) {
      $.ui.status('buzón: sin AGENT_RELAY_RELAY')
      return next(e)
    }
    let argv: string[]
    try {
      const valor: unknown = JSON.parse(relay)
      argv = Array.isArray(valor)
        ? valor.filter((x): x is string => typeof x === 'string')
        : []
    } catch {
      return next(e)
    }
    if (!argv.length) return next(e)

    const raiz = e.cwd.replace(/[\\/]+$/, '')
    raizInbox = `${raiz}/inbox`
    const buz = (await $.env.get('AGENT_RELAY_BUZON'))?.trim()
    const rutaInicial = buz ? `${raizInbox}/${buz}.md` : null
    rutaBuzon = rutaInicial
    // Línea base: sin correo nuevo no se lanza ningún proceso.
    let ultimoMtime = rutaInicial
      ? (await $.fs.stat(rutaInicial).catch(() => undefined))?.mtimeMs ?? 0
      : 0
    let ocupado = false
    const raizFija = raizInbox

    revisar = async (ruta: string) => {
      if (ocupado || enTurno) return
      if (!ruta.startsWith(`${raizInbox}/`) || !ruta.endsWith('.md')) return
      rutaBuzon = ruta
      const st = await $.fs.stat(ruta).catch(() => undefined)
      if (!st || st.mtimeMs === ultimoMtime) return
      ultimoMtime = st.mtimeMs
      ocupado = true
      try {
        const buzon = ruta.slice(ruta.lastIndexOf('/') + 1).replace(/\.md$/, '')
        const root = raizFija.slice(0, raizFija.lastIndexOf('/'))
        const r = await $.process.run([...argv, 'inbox', 'read', root, buzon], {
          cwd: e.cwd, timeoutMs: 15_000,
        })
        if (r.exitCode !== 0) {
          $.ui.status(`buzón: error al leer (${r.exitCode})`)
          return
        }
        const ids = [...r.stdout.matchAll(/^(M-\d+) /gm)].map(m => m[1] ?? '')
        $.ui.status(ids.length ? `buzón: ${ids.length} sin leer` : undefined)
        const clave = `${root}|${buzon}`
        const vistos = (await read($, avisados))?.[clave] ?? []
        const nuevos = ids.filter(id => !vistos.includes(id))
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
    return next(e)
  })
}
