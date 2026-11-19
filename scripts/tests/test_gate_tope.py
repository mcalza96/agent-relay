"""Candado GATE-TOPE (dueño, vía M-292): el gate tiene tope de tiempo.

Un gate falso (sleep configurable) que duerme más que un tope corto de 1-2 s queda
rojo en segundos con 'gate excedio el tope de N s; probable test colgado' + cola,
mata el process group completo (sin huérfanos) y nunca se guarda verde en la caché.
Sin regla AST: es comportamiento del runner."""
import os
import sys
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
import dev_worktree as dw  # noqa: E402


def _existe(pid):
    """True si el pid sigue vivo (kill 0 sin señal). Helper fuera del test: el
    QTEST-3 no admite try/except que trague el fallo dentro de un método test."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


class GateTopeTest(DevWorktreeFixture, unittest.TestCase):
    def setUp(self):
        super().setUp()
        # Como el resto de los tests de gate: candado propio por fixture, nunca el
        # global de la máquina (una suite ajena corriendo a la vez lo retiene).
        self._candado = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")})
        self._candado.start()
        self.addCleanup(self._candado.stop)

    def con_gate_y_tope(self, comando, tope):
        with open(self.project / ".scrum.toml", "a", encoding="utf-8") as f:
            f.write(f"gate = '{comando}'\ngate_tope = {tope}\n")

    def test_tope_por_defecto_900_y_configurable_en_un_solo_lugar(self):
        self.assertEqual(dw.TOPE_GATE, 900)
        self.assertEqual(dw._tope_gate(str(self.project)), 900)
        with open(self.project / ".scrum.toml", "a", encoding="utf-8") as f:
            f.write("gate_tope = 2\n")
        self.assertEqual(dw._tope_gate(str(self.project)), 2)

    def test_gate_colgado_rojo_en_segundos_sin_huerfanos_ni_cache(self):
        e = self.launch()
        sha = self.commit(e)
        pidfile = self.base / "gate.pid"
        # Gate falso con sleep configurable: duerme 60 s con tope de 1 s.
        self.con_gate_y_tope('echo $$ > "$GATE_PID"; sleep 60 & echo $! >> "$GATE_PID"; wait', 1)
        with patch.dict(os.environ, {"GATE_PID": str(pidfile)}):
            inicio = time.monotonic()
            with self.assertRaisesRegex(
                    ValueError, r"gate excedio el tope de 1 s; probable test colgado"):
                dw.gate(str(self.project), sha)
            duracion = time.monotonic() - inicio
        self.assertLess(duracion, 30, "el gate colgado debió morir en segundos, no en 60 s")
        pids = [int(line) for line in pidfile.read_text().split()]
        self.assertEqual(len(pids), 2)  # sh y su sleep hijo: el grupo entero
        for pid in pids:
            limite = time.monotonic() + 5
            while time.monotonic() <= limite and _existe(pid):
                time.sleep(0.05)
            self.assertFalse(_existe(pid), f"huérfano vivo tras el tope: pid {pid}")
        tree = self.git("rev-parse", f"{sha}^{{tree}}")
        comunes = self.git("rev-parse", "--path-format=absolute", "--git-common-dir")
        verdes = Path(comunes) / "scrum-gate-verde"
        self.assertNotIn(tree, verdes.read_text().split() if verdes.is_file() else [])

    def test_hijo_en_sesion_propia_rojo_en_tope_mas_10(self):
        # M-174 (revisión claude M-424): un hijo en sesión propia (setsid, p. ej.
        # un next dev o server de test) hereda el stdout y killpg no lo alcanza;
        # el segundo communicate sin timeout esperaba su EOF (20.0 s con tope 2).
        e = self.launch()
        sha = self.commit(e)
        # El comando literal lleva comillas simples: se declara con comillas
        # dobles en TOML (gestion.gate lo soporta); con simples se truncaría.
        with open(self.project / ".scrum.toml", "a", encoding="utf-8") as f:
            f.write("gate = \"python3 -c 'import os,time; os.setsid(); time.sleep(20)' & sleep 60\"\n"
                    "gate_tope = 2\n")
        inicio = time.monotonic()
        with self.assertRaisesRegex(
                ValueError, r"gate excedio el tope de 2 s; probable test colgado"):
            dw.gate(str(self.project), sha)
        duracion = time.monotonic() - inicio
        self.assertLess(duracion, 12, "el gate con hijo en setsid debió dar rojo en < tope+10 s")

    def test_gate_rapido_pasa_con_tope_configurado(self):
        e = self.launch()
        sha = self.commit(e)
        self.con_gate_y_tope("echo cola-del-log; exit 0", 30)
        self.assertEqual(dw.gate(str(self.project), sha), sha)


if __name__ == "__main__":
    unittest.main()
