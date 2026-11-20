import { atom, read, update } from 'claude-code'
import type { Register } from 'claude-code'

import type { Avisados } from '../types'

const CADA_MS = 20_000

// El estado sobrevive a una recarga y separa los IDs de cada proyecto y buzón.
const avisados = atom({ plugin: 'buzon-relay', key: 'avisados' } as const, {} as Avisados, { shape: 'avisados-2' })

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    const buzon = (await $.env.get('AGENT_RELAY_BUZON'))?.trim()
    if (!buzon) return next(e)
    const { CLAUDE_PLUGIN_ROOT } = await $.process.hookEnv()
    if (!CLAUDE_PLUGIN_ROOT) return next(e)

    const contexto = JSON.stringify([e.cwd, buzon])
    const leer = ['python3', `${CLAUDE_PLUGIN_ROOT}/../../../scripts/relay.py`, 'inbox', 'read', e.cwd, buzon]
    let ocupado = false
    $.clock.every(CADA_MS, () => {
      if (ocupado) return
      ocupado = true
      void (async () => {
        try {
          const r = await $.process.run(leer, { cwd: e.cwd, timeoutMs: 15_000 })
          if (r.exitCode !== 0) return $.ui.status(`buzón: error al leer (${r.exitCode})`)
          const ids = [...r.stdout.matchAll(/^(M-\d+) /gm)].map(m => m[1] ?? '')
          $.ui.status(ids.length ? `buzón: ${ids.length} sin leer` : undefined)
          const vistos = (await read($, avisados))?.[contexto] ?? []
          const nuevos = ids.filter(id => !vistos.includes(id))
          if (!nuevos.length) return
          const resultado = await $.prompt.submit({
            text: `Llegaron mensajes nuevos al buzón ${buzon} (${nuevos.join(', ')}). Léelos y actúa:\n\n${r.stdout.slice(0, 3000)}`,
          })
          if (resultado.drop !== undefined) return
          await update($, avisados, previos => ({
            ...previos,
            [contexto]: [...(previos[contexto] ?? []), ...nuevos].slice(-500),
          }))
        } catch {
          $.ui.status('buzón: error al revisar avisos')
        } finally {
          ocupado = false
        }
      })()
    })
    return next(e)
  })
}
