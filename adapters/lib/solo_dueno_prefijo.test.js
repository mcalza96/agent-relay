// SOLO-DUENO-CON-PREFIJO: `relay away on`, `relay maqueta aprobar` y
// `relay dev_worktree mergear` son solo del dueño, también detrás de otro
// comando que ejecuta (`env`, `sudo`, `bash -c`, …). Nombrarlos sin
// ejecutarlos (`echo`, un texto entre comillas) no se bloquea.
import { strict as assert } from "node:assert";
import test from "node:test";
import {
  enforceAwayOwnerOnly, enforceMaquetaAprobarSoloDueno, enforceMergearSoloPo,
  isAwayOn, isMaquetaAprobar, isMergearCommand,
} from "./shell_guard.js";

const COMANDOS = [
  {
    es: isAwayOn,
    args: "away on /buzon-inventado --until 23:59",
    otraAccion: "relay away off /buzon-inventado",
  },
  {
    es: isMaquetaAprobar,
    args: "maqueta aprobar /gestion-inventada maquetas/ejemplo-inventado.html",
    otraAccion: "relay maqueta estado /gestion-inventada",
  },
  {
    es: isMergearCommand,
    args: "dev_worktree mergear /buzon-inventado --pedido INVENTADO-1",
    otraAccion: "relay dev_worktree estado /buzon-inventado",
  },
];

// Cada plantilla construye la orden completa a partir de `<args>` tras relay.
const FORMAS_BLOQUEADAS = [
  args => `relay ${args}`,
  args => `VAR_INVENTADA=1 relay ${args}`,
  args => `python3 relay.py ${args}`,
  args => `python relay.py ${args}`,
  args => `/ruta/inventada/relay ${args}`,
  args => `env relay ${args}`,
  args => `env -i A_INVENTADA=1 B_INVENTADA=2 relay ${args}`,
  args => `env --unset=FOO_INVENTADA relay ${args}`,
  args => `env -u FOO_INVENTADA relay ${args}`,
  args => `command relay ${args}`,
  args => `command -p relay ${args}`,
  args => `exec relay ${args}`,
  args => `exec -a nombre-inventado relay ${args}`,
  args => `sudo relay ${args}`,
  args => `sudo -u alguien-inventado relay ${args}`,
  args => `sudo --user=alguien-inventado relay ${args}`,
  args => `sudo -n -u alguien-inventado relay ${args}`,
  args => `nohup relay ${args}`,
  args => `nice relay ${args}`,
  args => `nice -n 10 relay ${args}`,
  args => `nice -n10 relay ${args}`,
  args => `nice --adjustment=10 relay ${args}`,
  args => `time relay ${args}`,
  args => `time -p relay ${args}`,
  args => `timeout 5 relay ${args}`,
  args => `timeout --foreground 5 relay ${args}`,
  args => `timeout -k 2 -s KILL 5 relay ${args}`,
  args => `timeout --kill-after=2 --signal=KILL 5 relay ${args}`,
  args => `env FOO_INVENTADA=1 sudo -u alguien-inventado nice -n 10 timeout 5 relay ${args}`,
  args => `sudo env relay ${args}`,
  args => `env python3 relay.py ${args}`,
  args => `cd /tmp-inventado && env relay ${args}`,
  args => `bash -c "relay ${args}"`,
  args => `sh -c 'relay ${args}'`,
  args => `bash -c "env sudo relay ${args}"`,
  args => `env bash -c "relay ${args}"`,
  args => `bash -c "echo aviso-inventado && relay ${args}"`,
  args => `if true; then relay ${args}; fi`,
  args => `for i in 1; do relay ${args}; done`,
  args => `{ relay ${args}; }`,
  args => `xargs relay ${args}`,
  args => `setsid relay ${args}`,
  args => `env -S "relay ${args}"`,
  args => `env -u FOO_INVENTADA -S "relay ${args}"`,
  args => `env -C /dir-inventada -S "relay ${args}"`,
  args => `env -iS "relay ${args}"`,
  args => `env -C /dir-inventada --split-string="relay ${args}"`,
  args => `env -S relay ${args}`,
  args => `env -Srelay ${args}`,
  args => `env --split-string relay ${args}`,
  args => `env FOO_INVENTADA=1 -S "relay ${args}"`,
  args => `python3 -u relay.py ${args}`,
  args => `python3 -- relay.py ${args}`,
  args => `timeout 5 -- relay ${args}`,
  args => `sudo echo relay ${args}`,
  args => `env echo relay ${args}`,
  args => `timeout 5 echo relay ${args}`,
  args => `command -v relay ${args}`,
];

const FORMAS_PERMITIDAS = [
  args => `echo relay ${args}`,
  args => `echo "relay ${args}"`,
  args => `grep "relay ${args}" archivo-inventado.txt`,
  args => `grep -n "relay ${args}" archivo-inventado.txt`,
  args => `git commit -m "relay ${args}"`,
  args => `git commit -m 'nota inventada: relay ${args}'`,
  args => `bash -c "echo relay ${args}"`,
  args => `echo then relay ${args}`,
  args => `env -u FOO_INVENTADA -S "echo relay ${args}"`,
];

test("los_tres_comandos_reservados_se_reconocen_tras_prefijos", () => {
  for (const { es, args } of COMANDOS) {
    for (const forma of FORMAS_BLOQUEADAS) {
      const orden = forma(args);
      assert.equal(es(orden), true, orden);
    }
  }
});

test("nombrar_los_tres_comandos_sin_ejecutarlos_no_se_bloquea", () => {
  for (const { es, args, otraAccion } of COMANDOS) {
    for (const forma of FORMAS_PERMITIDAS) {
      const orden = forma(args);
      assert.equal(es(orden), false, orden);
    }
    assert.equal(es(otraAccion), false, otraAccion);
  }
});

test("los_mensajes_y_reglas_de_bloqueo_no_cambian", () => {
  const evento = command => ({
    tool: "shell", sessionID: "sesion-dev-inventada", input: { command },
  });
  assert.throws(
    () => enforceAwayOwnerOnly("/no/existe", evento("env relay away on /buzon-inventado")),
    /away-owner-only/,
  );
  assert.throws(
    () => enforceMaquetaAprobarSoloDueno("/no/existe",
      evento("sudo relay maqueta aprobar /gestion-inventada maquetas/ejemplo-inventado.html")),
    /maqueta-aprobar-solo-dueno/,
  );
  const antes = process.env.AGENT_RELAY_BUZON;
  process.env.AGENT_RELAY_BUZON = "PM-assistant-inventado";
  try {
    assert.throws(
      () => enforceMergearSoloPo("/no/existe",
        evento("timeout 5 relay dev_worktree mergear /buzon-inventado"), null),
      /mergear-solo-po/,
    );
  } finally {
    if (antes === undefined) delete process.env.AGENT_RELAY_BUZON;
    else process.env.AGENT_RELAY_BUZON = antes;
  }
});
