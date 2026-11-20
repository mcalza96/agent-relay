import { expect, mock, test } from 'claude-code/testing'

const raizMod = '/fixture/fuentes/adapters/claude/buzon-relay'
const origen = { cwd: '/fixture/proyecto con espacios', surface: null, isInteractive: false }
const correo = {
  exitCode: 0,
  stdout: 'M-1 · from fixture\n  Mensaje de prueba',
  stderr: '',
  isStdoutTruncated: false,
  isStderrTruncated: false,
}

test('reintenta después de drop y deja de avisar cuando el prompt entra', async ($, on) => {
  const reloj = mock.clock(on)
  mock.env(on, { AGENT_RELAY_BUZON: 'PM-prueba' })
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('process.hookEnv', () => ({ value: { CLAUDE_PLUGIN_ROOT: raizMod } }))
  on('ui.status', () => ({ value: undefined }))

  const lecturas: unknown[] = []
  on('process.run', (_, e) => {
    lecturas.push([e.argv, e.init?.cwd])
    return { value: correo }
  })
  const avisos: string[] = []
  on('prompt.submit', (_, e) => {
    avisos.push(e.text)
    return avisos.length === 1 ? { drop: '' } : { text: e.text }
  })

  await $.session.start(origen)
  await reloj.advance(20_000)
  expect(avisos).toHaveLength(1)
  await reloj.advance(20_000)
  expect(avisos).toHaveLength(2)
  expect(avisos[1]).toBe(avisos[0])
  expect(avisos[0]).toContain('PM-prueba (M-1)')
  await reloj.advance(20_000)
  expect(avisos).toHaveLength(2)
  expect(lecturas).toEqual(Array.from({ length: 3 }, () => [
    ['python3', raizMod + '/../../../scripts/relay.py', 'inbox', 'read', origen.cwd, 'PM-prueba'],
    origen.cwd,
  ]))
})

test('separa el mismo ID por proyecto y buzón y se omite sin buzón', async ($, on) => {
  const reloj = mock.clock(on)
  let buzon: string | undefined
  let lecturas = 0
  on('env.get', () => ({ value: buzon }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('process.hookEnv', () => ({ value: { CLAUDE_PLUGIN_ROOT: raizMod } }))
  on('ui.status', () => ({ value: undefined }))
  on('process.run', () => {
    lecturas++
    return { value: correo }
  })
  const avisos: string[] = []
  on('prompt.submit', (_, e) => {
    avisos.push(e.text)
    return { text: e.text }
  })

  await $.session.start(origen)
  await reloj.advance(20_000)
  expect(lecturas).toBe(0)

  buzon = 'PM-prueba'
  await $.session.start(origen)
  await reloj.advance(20_000)
  expect(avisos).toHaveLength(1)

  await $.session.start({ ...origen, cwd: '/fixture/otro-proyecto' })
  await reloj.advance(20_000)
  expect(avisos).toHaveLength(2)
  expect(avisos[1]).toBe(avisos[0])

  buzon = 'PM-otro'
  await $.session.start(origen)
  await reloj.advance(20_000)
  expect(avisos).toHaveLength(3)
  expect(avisos[2]).toContain('PM-otro (M-1)')
})
