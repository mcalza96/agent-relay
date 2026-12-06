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





    def test_gate_rapido_pasa_con_tope_configurado(self):
        e = self.launch()
        sha = self.commit(e)
        self.con_gate_y_tope(f"{_junit_falso.comando()}; echo cola-del-log; exit 0", 30)
        self.assertEqual(dw_gate.gate(str(self.project), sha), sha)


if __name__ == "__main__":
    unittest.main()
