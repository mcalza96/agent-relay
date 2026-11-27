import { expect, mock, test } from 'claude-code/testing'

// Doble del buzón: ni relay.py ni procesos reales. Todo se mockea en el kit.
const RAIZ = '/fixture/proyecto'
const BUZON = `${RAIZ}/inbox/PM-prueba.md`
const ARGV = JSON.stringify(['python3', '/fixture/skill/scripts/relay.py'])
const origen = { cwd: RAIZ, surface: null, isInteractive: true }

type Opciones = {
  sinRelay?: boolean
  buzon?: string | undefined
  mtime: () => number
  ids?: string[]
  argv: unknown[][]
  avisos: string[]
  estados?: string[]
}

function preparar(on: any, o: Opciones) {
  const reloj = mock.clock(on)
  const entorno: Record<string, string> = {
    AGENT_RELAY_BUZON: o.buzon === undefined ? 'PM-prueba' : o.buzon,
  }
  if (!o.sinRelay) entorno.AGENT_RELAY_RELAY = ARGV
  mock.env(on, entorno)
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  on('classic.SessionStart', () => ({ value: {} }))
  on('classic.FileChanged', () => ({ value: {} }))
  on('turn.start', (_: any, e: any) => ({ turnId: e.turnId }))
  on('turn.complete', (_: any, e: any) => ({ text: e.answer }))
  on('fs.stat', () => ({
    value: { kind: 'file', size: 10, mtimeMs: o.mtime(), isLink: false },
  }))
  on('process.run', (_: any, e: any) => {
    o.argv.push(e.argv)
    const ids = o.ids ?? []
    const cuerpo = ids.map(id => `${id} · from fixture`).join('\n')
    return {
      value: {
        exitCode: 0, stdout: cuerpo, stderr: '',
        isStdoutTruncated: false, isStderrTruncated: false,
      },
    }
  })
  on('prompt.submit', (_: any, e: any) => {
    o.avisos.push(e.text)
    return { text: e.text }
  })
  on('ui.status', (_: any, e: any) => {
    o.estados?.push(String(e.text))
    return { value: undefined }
  })
  return reloj
}

const cambio = async ($: any, reloj: any) => {
  await $.classic.FileChanged({ file_path: BUZON, event: 'change' })
  await reloj.settle()
}

test('Candado nuevo: buzón sin cambios, N vueltas del evento sin lanzar procesos', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  const reloj = preparar(on, { mtime: () => 1000, argv, avisos })
  await $.session.start(origen)
  for (let i = 0; i < 8; i++) await cambio($, reloj)
  expect(argv).toEqual([])
  expect(avisos).toEqual([])
})

test('Avisa una vez por id, no inyecta durante un turno y no repite lo leído', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  let mtimeMs = 1000
  const reloj = preparar(on, {
    mtime: () => mtimeMs, argv, avisos, ids: ['M-1'],
  })
  await $.session.start(origen)

  mtimeMs = 2000
  await $.turn.start({ text: 'trabajando', turnId: 't1' })
  await cambio($, reloj)
  expect(avisos).toEqual([])

  await $.turn.complete({
    answer: 'OK', durationMs: 10, isAborted: false, turnId: 't1', reason: 'answer',
  })
  await reloj.settle()
  expect(avisos).toHaveLength(1)
  expect(avisos[0]).toContain('PM-prueba (M-1)')

  mtimeMs = 3000
  await cambio($, reloj)
  expect(avisos).toHaveLength(1)
  expect(argv).toHaveLength(2)
  expect(argv.every(a => a.every(x => typeof x === 'string' && !x.includes('../')))).toBe(true)
})

test('Sin AGENT_RELAY_RELAY no hace nada', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  const estados: string[] = []
  const reloj = preparar(on, {
    sinRelay: true, mtime: () => 1000, argv, avisos, estados,
  })
  await $.session.start(origen)
  await cambio($, reloj)
  expect(argv).toEqual([])
  expect(avisos).toEqual([])
  expect(estados).toContain('buzón: sin AGENT_RELAY_RELAY')

  const vigilado = await $.classic.SessionStart({ source: 'clear', cwd: RAIZ })
  expect(vigilado.watchPaths).toEqual(undefined)
})

test('P0: declara watchPaths del buzón para despertar por evento', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  preparar(on, { mtime: () => 1000, argv, avisos })
  await $.session.start(origen)
  const vigilado = await $.classic.SessionStart({ source: 'clear', cwd: RAIZ })
  expect(vigilado.watchPaths).toEqual([
    `${RAIZ}/inbox`, BUZON,
  ])
})
