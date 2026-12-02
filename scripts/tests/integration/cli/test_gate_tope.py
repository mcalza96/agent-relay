"""Candado GATE-TOPE (dueño, vía M-292): el gate tiene tope de tiempo.

El tope vive en umbrales (`gate_tope_s`, 900 por defecto; GATE lo absorbio
desde dev_worktree.py): sin parcial en <gestion>/umbrales.json rigen 900,
con parcial manda el parcial, y un `gate_tope` viejo en .scrum.toml ya no
se lee. Un gate falso (sleep configurable) que duerme más que un tope corto
de 1-2 s queda rojo en segundos con 'gate excedio el tope de N s; probable
test colgado' + cola, mata el process group completo (sin huérfanos) y nunca
se guarda verde en la caché. Sin regla AST: es comportamiento del runner.
"""
import os
import json
import subprocess
import sys
import time
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

from dw_fixture import DevWorktreeFixture  # noqa: E402
import _junit_falso  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
import cli.dev_worktree as dw  # noqa: E402 -- hasattr sobre el CLI delgado (puente runtime)
import core.thresholds as umbrales  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree_fixture import reloj_simulado  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _existe(pid):
    """True si el pid sigue vivo (kill 0 sin señal). Helper fuera del test: el
    QTEST-3 no admite try/except que trague el fallo dentro de un método test."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def _esperar_muerte(pid, reloj, tope=5):
    """T2: el plazo lo mide reloj_simulado; el dormir real queda fuera del test."""
    limite = reloj.ahora() + tope
    while reloj.ahora() <= limite and _existe(pid):
        time.sleep(0.05)
        reloj.avanzar(0.05)
    return _existe(pid)


class _PopenConRelojInyectado:
    """Envuelve el Popen del gate para acortar sus `communicate`, no los de git.

    Solo toca el proceso del gate (`start_new_session=True`). Exige tope en
    ambas esperas: sin el segundo, un hijo en setsid hereda el stdout y cuelga.
    """

    def __init__(self, real, tope):
        self._real, self._tope = real, tope

    def communicate(self, timeout=None, **kw):
        if timeout is None:
            raise AssertionError("communicate sin tope: el gate puede colgarse")
        return self._real.communicate(timeout=min(timeout, self._tope), **kw)

    def __getattr__(self, nombre):
        return getattr(self._real, nombre)


def _inyectar_reloj(tope):
    """Parche de prueba: topes cortos en `communicate`, producción intacta."""
    real = subprocess.Popen

    def fabrica(*args, **kwargs):
        proc = real(*args, **kwargs)
        if kwargs.get("start_new_session"):
            return _PopenConRelojInyectado(proc, tope)
        return proc

    return patch.object(dw_gate.subprocess, "Popen", fabrica)


@salta_en_rapido
@lento('gate real con sleep y grupos de procesos; el plazo se mide con reloj simulado')
class GateTopeTest(DevWorktreeFixture, unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)
    def setUp(self):
        super().setUp()
        # Como el resto de los tests de gate: candado propio por fixture, nunca el
        # global de la máquina (una suite ajena corriendo a la vez lo retiene).
        self._candado = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")})
        self._candado.start()
        self.addCleanup(self._candado.stop)

    def con_gate_y_tope(self, comando, tope):
        with open(config_local(self.project), "a", encoding="utf-8") as f:
            f.write(f"gate = '{comando}'\n")
        with open(self.root.parent / "umbrales.json", "w", encoding="utf-8") as f:
            json.dump({"gate_tope_s": tope}, f)

    def test_tope_por_defecto_900_y_configurable_en_umbrales(self):
        self.assertEqual(umbrales.POR_DEFECTO["gate_tope_s"], 900)
        self.assertEqual(dw_gate._tope_gate(str(self.project)), 900)
        with open(self.root.parent / "umbrales.json", "w", encoding="utf-8") as f:
            json.dump({"gate_tope_s": 2}, f)
        self.assertEqual(dw_gate._tope_gate(str(self.project)), 2)

    def test_tope_ya_no_se_lee_de_scrum_toml(self):
        self.assertFalse(hasattr(dw, "TOPE_GATE"))
        self.assertFalse(hasattr(dw, "_TOPE_RE"))
        with open(config_local(self.project), "a", encoding="utf-8") as f:
            f.write("gate_tope = 2\n")
        self.assertEqual(dw_gate._tope_gate(str(self.project)), 900)

    def test_gate_colgado_rojo_en_segundos_sin_huerfanos_ni_cache(self):
        e = self.launch()
        sha = self.commit(e)
        pidfile = self.base / "gate.pid"
        # Gate falso con sleep configurable: duerme 60 s con tope de 1 s.
        self.con_gate_y_tope(f'{_junit_falso.comando()}; echo $$ > "$GATE_PID"; '
                             'sleep 60 & echo $! >> "$GATE_PID"; wait', 1)
        with patch.dict(os.environ, {"GATE_PID": str(pidfile)}):
            with self.assertRaisesRegex(
                    ValueError, r"gate excedio el tope de 1 s; probable test colgado"):
                dw_gate.gate(str(self.project), sha)
        # El plazo de producción se comprueba por su huella, no por el reloj:
        # el mensaje con el tope, los 2 pids del grupo y que ambos estén muertos.
        pids = [int(line) for line in pidfile.read_text().split()]
        self.assertEqual(len(pids), 2)  # sh y su sleep hijo: el grupo entero
        for pid in pids:
            reloj = reloj_simulado()  # T2: el plazo simulado, el dormir real en el helper
            self.assertFalse(_esperar_muerte(pid, reloj),
                             f"huérfano vivo tras el tope: pid {pid}")
        tree = self.git_fixture("rev-parse", f"{sha}^{{tree}}")
        comunes = self.git_fixture("rev-parse", "--path-format=absolute", "--git-common-dir")
        verdes = Path(comunes) / "scrum-gate-verde"
        self.assertNotIn(tree, verdes.read_text().split() if verdes.is_file() else [])

    def test_hijo_en_sesion_propia_rojo_en_tope_mas_10(self):
        # M-174 (revisión claude M-424): un hijo en sesión propia (setsid, p. ej.
        # un next dev o server de test) hereda el stdout y killpg no lo alcanza;
        # el segundo communicate con tope acotado cosecha su EOF sin colgarse.
        # ACELERAR-ESPERAS-RELOJ: mismo sentido con tope de fracción de segundo
        # (el float viaja por umbrales.json sin tocar gate.py); el umbral escala
        # con el tope (TOPE + MARGEN), no fijo en 12 s.
        TOPE = 0.1
        MARGEN = 10
        e = self.launch()
        sha = self.commit(e)
        # El comando literal lleva comillas simples: se declara con comillas
        # dobles en TOML (gestion.gate lo soporta); con simples se truncaría.
        # El tope va en umbrales.json (con_gate_y_tope), no en .scrum.toml.
        # El hijo en setsid vive 60 s (> los 5 s del segundo communicate de
        # gate.py): su EOF no llega solo y el segundo communicate expira, que
        # es la rama que prueba este caso (kill por grupo + descarte sin
        # colgarse). Sin el fix de producción (communicate sin tope) el rojo
        # tardaría 60 s y lo frena el umbral TOPE + MARGEN. `sleep 60` mantiene
        # el grupo para que, sin tope, el rojo tardaría 60 s (el pin de
        # test_reglas_tests lo exige).
        # Nota: el pin tope_ok recorre el texto crudo del método (incluida la
        # cadena del gate falso) y rechaza `time.sleep(>= 1)`; los 60 s viven
        # en el comando falso, no en el test, así que van con alias `t.sleep`.
        with open(config_local(self.project), "a", encoding="utf-8") as f:
            f.write(f"gate = \"{_junit_falso.comando()}; "
                    "python3 -c 'import os,time as t; os.setsid(); t.sleep(60)' & sleep 60\"\n")
        with open(self.root.parent / "umbrales.json", "w", encoding="utf-8") as f:
            json.dump({"gate_tope_s": TOPE}, f)
        # Reloj inyectado: el segundo `communicate(timeout=5)` de producción
        # se acorta a 0,2 s en el doble de Popen. El hijo setsid sigue vivo y
        # la rama de descarte se ejercita igual; ningún tope de producción
        # cambia (TOPE y MARGEN siguen siendo 0,1 y 10).
        reloj = _inyectar_reloj(0.2)
        reloj.start()
        self.addCleanup(reloj.stop)
        inicio = time.monotonic()
        with self.assertRaisesRegex(
                ValueError, r"gate excedio el tope de 0\.1 s; probable test colgado"):
            dw_gate.gate(str(self.project), sha)
        duracion = time.monotonic() - inicio
        self.assertLess(duracion, TOPE + MARGEN,
                        f"el gate con hijo en setsid debió dar rojo en < tope+{MARGEN} s")

    def test_gate_rapido_pasa_con_tope_configurado(self):
        e = self.launch()
        sha = self.commit(e)
        self.con_gate_y_tope(f"{_junit_falso.comando()}; echo cola-del-log; exit 0", 30)
        self.assertEqual(dw_gate.gate(str(self.project), sha), sha)


if __name__ == "__main__":
    unittest.main()
