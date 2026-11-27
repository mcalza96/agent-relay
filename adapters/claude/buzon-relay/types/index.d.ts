export type Avisados = Record<string, string[]>

declare module 'claude-code' {
  interface PluginState {
    'buzon-relay': { avisados: Shaped<Avisados> }
  }
}
