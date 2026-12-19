import { expect, mock, test } from 'claude-code/testing'

// Doble del buzón: ni binario ni procesos reales. Todo se mockea en el kit.
const RAIZ = '/fixture/proyecto'
const INBOX = '/fixture/proyecto-gestion/inbox'  // la gestión no cuelga del cwd
const BUZON = `${INBOX}/PM-prueba.md`
const ARGV = JSON.stringify(['/fixture/skill/bin/relay'])
const origen = { cwd: RAIZ, surface: null, isInteractive: true }

type Opciones = {
  sinRelay?: boolean
  buzon?: string | null  // lo que `relay quien` resuelve; null = sin buzón
  quienFalla?: boolean
  quienArgv?: unknown[][]
  mtime: () => number
  ids?: string[]
  closers?: string[]  // what `inbox read --closers` prints
  silenciosos?: string[]  // what `inbox read --silenciosos` prints
  argv: unknown[][]
  avisos: string[]
  estados?: string[]
  sesionEnv?: string
  sesionApi?: string  // lo que `$.session.id()` devuelve
  entornos?: unknown[]  // env de cada inbox read (el kit lo expone en e.init.env)
}

function preparar(on: any, o: Opciones) {
  const reloj = mock.clock(on)
  // Sin AGENT_RELAY_BUZON a propósito: el plugin ya no depende de esa variable.
  const entorno: Record<string, string> = {}
  if (!o.sinRelay) entorno.AGENT_RELAY_RELAY = ARGV
  if (o.sesionEnv) entorno.CLAUDE_CODE_SESSION_ID = o.sesionEnv
  mock.env(on, entorno)
  if (o.sesionApi) on('session.id', () => ({ value: o.sesionApi }))
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  on('classic.SessionStart', () => ({ value: {} }))
  on('classic.FileChanged', () => ({ value: {} }))
  on('turn.start', (_: any, e: any) => ({ turnId: e.turnId }))
  on('turn.complete', (_: any, e: any) => ({ text: e.answer }))
  on('fs.stat', () => ({
    value: { kind: 'file', size: 10, mtimeMs: o.mtime(), isLink: false },
  }))
  on('process.run', (_: any, e: any) => {
    if (e.argv.includes('quien')) {
      o.quienArgv?.push(e.argv)
      const buzon = o.buzon === undefined ? 'PM-prueba' : o.buzon
      return {
        value: {
          exitCode: o.quienFalla ? 1 : 0,
          stdout: o.quienFalla ? '' : JSON.stringify({ inbox: INBOX, buzon }),
          stderr: '', isStdoutTruncated: false, isStderrTruncated: false,
        },
      }
    }
    if (e.argv.includes('--closers')) {
      return {
        value: {
          exitCode: 0, stdout: (o.closers ?? []).join('\n'), stderr: '',
          isStdoutTruncated: false, isStderrTruncated: false,
        },
      }
    }
    if (e.argv.includes('--silenciosos')) {
      return {
        value: {
          exitCode: 0, stdout: (o.silenciosos ?? []).join('\n'), stderr: '',
          isStdoutTruncated: false, isStderrTruncated: false,
        },
      }
    }
    o.argv.push(e.argv)
    o.entornos?.push(e.init?.env ?? null)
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
    mtime: () => mtimeMs, argv, avisos, ids: ['M-1'], sesionApi: 'ses_1',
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
  // DESPERTAR-EN-BORDE: turn.complete calls the edge first, then the read.
  expect(argv).toHaveLength(3)
  expect(argv[0]).toEqual([
    '/fixture/skill/bin/relay', 'borde', INBOX, '--sesion', 'ses_1', '--estado', 'idle',
  ])
  expect(argv[1]).toContain(INBOX)
  expect(argv[2]).toContain(INBOX)
  expect(argv.every(a => a.every(x => typeof x === 'string' && !x.includes('../')))).toBe(true)
})

test('An answer that closed an obligation does not wake; it rides with the next one', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  let mtimeMs = 1000
  let ids = ['M-1']
  const reloj = preparar(on, {
    mtime: () => mtimeMs, argv, avisos, closers: ['M-1'],
    get ids() { return ids },
  } as Opciones)
  await $.session.start(origen)

  mtimeMs = 2000
  await cambio($, reloj)
  expect(avisos).toEqual([])

  ids = ['M-1', 'M-2']
  mtimeMs = 3000
  await cambio($, reloj)
  expect(avisos).toHaveLength(1)
  expect(avisos[0]).toContain('PM-prueba (M-2)')
  expect(avisos[0]).toContain('M-1 · from fixture')
})

test('A silent system notice alone does not wake', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  let mtimeMs = 1000
  const reloj = preparar(on, {
    mtime: () => mtimeMs, argv, avisos, ids: ['M-1'], silenciosos: ['M-1'],
  })
  await $.session.start(origen)

  mtimeMs = 2000
  await cambio($, reloj)
  expect(avisos).toEqual([])
})

test('With a silent notice and an encargo, the prompt names only the encargo', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  let mtimeMs = 1000
  let ids = ['M-1']
  const reloj = preparar(on, {
    mtime: () => mtimeMs, argv, avisos, silenciosos: ['M-1'],
    get ids() { return ids },
  } as Opciones)
  await $.session.start(origen)

  mtimeMs = 2000
  await cambio($, reloj)
  expect(avisos).toEqual([])

  ids = ['M-1', 'M-2']
  mtimeMs = 3000
  await cambio($, reloj)
  expect(avisos).toHaveLength(1)
  expect(avisos[0]).toContain('PM-prueba (M-2)')
  expect(avisos[0]).not.toContain('(M-1')
  expect(avisos[0]).toContain('M-1 · from fixture')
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
  expect(vigilado.watchPaths).toEqual([BUZON])
})

test('Candado 2: cwd en el checkout, watchPaths es solo el buzón de la gestión y quien recibe cwd y sesión', async ($, on) => {
  const argv: unknown[][] = []
  const quienArgv: unknown[][] = []
  const avisos: string[] = []
  preparar(on, { mtime: () => 1000, argv, avisos, quienArgv })
  await $.session.start(origen)
  const vigilado = await $.classic.SessionStart({
    source: 'startup', cwd: RAIZ, session_id: 'ses_1',
  })
  expect(vigilado.watchPaths).toEqual([`${INBOX}/PM-prueba.md`])
  expect(quienArgv.at(-1)).toEqual([
    '/fixture/skill/bin/relay', 'quien', RAIZ, '--sesion', 'ses_1',
  ])
})

test('Candado 2: un cambio en el buzón de otro no dispara inbox read', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  let mtimeMs = 1000
  const reloj = preparar(on, { mtime: () => mtimeMs, argv, avisos, ids: ['M-9'] })
  await $.session.start(origen)
  mtimeMs = 2000
  await $.classic.FileChanged({ file_path: `${INBOX}/PM-otro.md`, event: 'change' })
  await reloj.settle()
  expect(argv).toEqual([])
  expect(avisos).toEqual([])
  await cambio($, reloj)
  expect(argv).toHaveLength(1)
  expect(argv[0]).toContain(INBOX)
})

test('Candado 3: sin buzón resuelto no hay watchPaths y queda una línea de estado', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  const estados: string[] = []
  const reloj = preparar(on, { mtime: () => 1000, argv, avisos, estados, buzon: null })
  await $.session.start(origen)
  const vigilado = await $.classic.SessionStart({ source: 'startup', cwd: RAIZ })
  expect(vigilado.watchPaths).toEqual(undefined)
  expect(estados).toContain('buzón: sin buzón resuelto')
  await $.classic.FileChanged({ file_path: `${INBOX}/PM-prueba.md`, event: 'change' })
  await reloj.settle()
  expect(argv).toEqual([])
})

test('Candado 3: si quien falla tampoco vigila nada', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  const estados: string[] = []
  preparar(on, { mtime: () => 1000, argv, avisos, estados, quienFalla: true })
  await $.session.start(origen)
  const vigilado = await $.classic.SessionStart({ source: 'startup', cwd: RAIZ })
  expect(vigilado.watchPaths).toEqual(undefined)
  expect(estados).toContain('buzón: relay quien falló')
})

const quienEsperado = (ses: string) => [
  '/fixture/skill/bin/relay', 'quien', RAIZ, '--sesion', ses,
]

test('Candado env (a): session.start sin id usa CLAUDE_CODE_SESSION_ID y vigila el buzón', async ($, on) => {
  const quienArgv: unknown[][] = []
  const argv: unknown[][] = []
  let mtimeMs = 1000
  const reloj = preparar(on, {
    mtime: () => mtimeMs, argv, avisos: [], ids: ['M-1'], quienArgv, sesionEnv: 'abc',
  })
  await $.session.start(origen)
  expect(quienArgv.at(-1)).toEqual(quienEsperado('abc'))
  // vigila <inbox>/<buzón>.md: un cambio ahí dispara la lectura
  mtimeMs = 2000
  await cambio($, reloj)
  expect(argv).toHaveLength(1)
})

test('Candado env (b): classic.SessionStart sin id usa CLAUDE_CODE_SESSION_ID', async ($, on) => {
  const quienArgv: unknown[][] = []
  preparar(on, {
    mtime: () => 1000, argv: [], avisos: [], quienArgv, sesionEnv: 'abc',
  })
  await $.session.start(origen)
  // el kit rellena session_id con un uuid; vacío = el evento no trae id
  const vigilado = await $.classic.SessionStart({ source: 'startup', cwd: RAIZ, session_id: '' })
  expect(quienArgv.at(-1)).toEqual(quienEsperado('abc'))
  expect(vigilado.watchPaths).toEqual([BUZON])
})

test('Candado env (c): el id del evento gana sobre la variable', async ($, on) => {
  const quienArgv: unknown[][] = []
  preparar(on, {
    mtime: () => 1000, argv: [], avisos: [], quienArgv, sesionEnv: 'abc',
  })
  await $.session.start(origen)
  await $.classic.SessionStart({ source: 'startup', cwd: RAIZ, session_id: 'ses_evento' })
  expect(quienArgv.at(-1)).toEqual(quienEsperado('ses_evento'))
})

test('Candado API: sin id en el evento ni en el entorno, usa $.session.id()', async ($, on) => {
  const quienArgv: unknown[][] = []
  preparar(on, {
    mtime: () => 1000, argv: [], avisos: [], quienArgv, sesionApi: 'ses_api',
  })
  await $.session.start(origen)
  expect(quienArgv.at(-1)).toEqual(quienEsperado('ses_api'))
  const vigilado = await $.classic.SessionStart({ source: 'startup', cwd: RAIZ, session_id: '' })
  expect(quienArgv.at(-1)).toEqual(quienEsperado('ses_api'))
  expect(vigilado.watchPaths).toEqual([BUZON])
})

test('Candado sesión al leer: inbox read recibe AGENT_RELAY_SESION con el id de la sesión', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  const entornos: unknown[] = []
  let mtimeMs = 1000
  const reloj = preparar(on, {
    mtime: () => mtimeMs, argv, avisos, entornos, ids: ['M-1'], sesionEnv: 'ses_relay',
  })
  await $.session.start(origen)
  mtimeMs = 2000
  await cambio($, reloj)
  expect(argv).toHaveLength(1)
  expect(entornos.at(-1)).toMatchObject({
    AGENT_RELAY_SESION: 'ses_relay',
    AGENT_RELAY_BUZON: 'PM-prueba',
  })
})

test('BUZON-RERESUELVE: a session re-registered under another mailbox is woken by the new one', async ($, on) => {
  const argv: unknown[][] = []
  const avisos: string[] = []
  const o: Opciones = { mtime: () => 1000, argv, avisos, ids: ['M-7'], buzon: 'PO' }
  const reloj = preparar(on, o)
  await $.session.start(origen)
  // The registry now names another mailbox for this session (relay registrar --rol ...).
  o.buzon = 'claude'
  await $.turn.start({ text: 'trabajando', turnId: 't1' })
  await $.turn.complete({
    answer: 'OK', durationMs: 10, isAborted: false, turnId: 't1', reason: 'answer',
  })
  await reloj.settle()
  expect(argv.some(a => a.includes('claude') && a.includes('read'))).toBe(true)
  expect(avisos).toHaveLength(1)
  expect(avisos[0]).toContain('buzón claude (M-7)')
})
