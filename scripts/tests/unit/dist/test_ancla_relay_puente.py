"""ANCLA-RELAY-PUENTE: el argv de `comando_ancla` arranca el relay por el puente.

M-2124: el ancla que `install` escribe en `AGENT_RELAY_RELAY` debe entrar por
`scripts/relay.py` (el puente que sí pone `scripts/` en `sys.path`), no por
`scripts/cli/relay.py` directo, que cae con «ModuleNotFoundError: core». Este
candado ejecuta el argv real con `quien` sobre un repo temporal: falla en main
y pasa cuando `comando_ancla` comparte la entrada con `comando_driver`.
"""
import os
import shlex
import subprocess
import tempfile
import unittest
from pathlib import Path

import dist.install as install  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import init_desde_plantilla, lento  # noqa: E402


def _correr(argv, *, cwd, entorno, timeout=60):
    """Proceso real en intérprete propio (frontera T1: el test no llama a subprocess)."""
    return subprocess.run(argv, cwd=str(cwd), env=entorno,
                          capture_output=True, text=True, timeout=timeout)


@integracion
class AnclaRelayPuenteTest(unittest.TestCase):
    @lento('subprocess: relay quien en intérprete nuevo sobre repo del fixture')
    def test_ancla_argv_arranca_quien_en_repo_temporal(self):
        argv = shlex.split(install.comando_ancla())
        self.assertEqual(argv[-1], "ancla")
        argv[-1] = "quien"  # la orden que el plugin reportaba como fallida

        with tempfile.TemporaryDirectory() as temporal:
            root = Path(temporal) / "app"
            root.mkdir()
            init_desde_plantilla(root)  # repo git del fixture, no git directo
            (root / "inbox").mkdir()  # la gestión que espera `relay quien`
            entorno = dict(os.environ)
            entorno["SCRUM_GESTION"] = str(root)
            entorno.pop("GESTION", None)
            # Sin PYTHONPATH heredado: si se cuela `scripts/` del proceso, el
            # `cli/relay.py` de main importa `core` y el bug queda enmascarado.
            entorno.pop("PYTHONPATH", None)
            resultado = _correr(argv, cwd=root, entorno=entorno)

        mensaje = resultado.stdout + resultado.stderr
        self.assertNotIn("ModuleNotFoundError", mensaje, mensaje)
        self.assertEqual(resultado.returncode, 0, mensaje)


if __name__ == "__main__":
    unittest.main()
