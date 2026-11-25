"""GATE-SALIDA-POR-HILO: cada gate en su hilo se queda con SU salida.

Dos `_verificar_gate` en paralelo con comandos distintos (`Ran 1` / `Ran 2`)
deben devolver cada uno su propia salida. Sin el fix, el `redirect_stdout` de
cada llamador cambia `sys.stdout` para TODO el proceso: uno se queda vacío o
con la salida del otro, y un gate puede quedar verde con el conteo ajeno.

Candado estructural: ningún `with redirect_stdout(...)` de `scripts/dw/` puede
envolver una llamada a `_correr_en_temporal`. La salida se toma del valor
devuelto por el chokepoint, no del stdout global.
"""
import ast
import contextlib
import io
import json
import subprocess
from datetime import datetime, timedelta
import sys
import tempfile
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch
from integracion import integracion
from worktree_fixture import lento

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate  # noqa: E402
import gestion  # noqa: E402


@lento('dos gates en hilos con worktrees y git reales: sin el fix se pisa el stdout')
@integracion
class SalidaPorHiloTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "repo"
        self.repo.mkdir()
        subprocess.run(["git", "init", "-q", str(self.repo)], check=True)
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "--allow-empty", "-qm", "base")
        self.tip = self.git("rev-parse", "HEAD").strip()

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True,
                              capture_output=True, text=True).stdout

    def test_dos_gates_en_hilos_no_se_mezclan_la_salida(self):
        """Rojo sin el fix: uno devuelve la salida del otro (o vacía)."""
        local = threading.local()
        dentro = threading.Barrier(2)

        def gate_falso(project):
            return local.comando

        def correr_con_tope(args, cwd, env, tope):
            resultado = self.real(args, cwd, env, tope)
            # Los dos hilos quedan dentro de su propio `with` (sin el fix,
            # dentro de su propio redirect) antes de que cualquiera escriba.
            dentro.wait(timeout=10)
            return resultado

        def verificar(comando):
            local.comando = comando
            return dw_gate._verificar_gate(str(self.repo), self.tip)

        self.real = dw_gate._correr_con_tope
        with patch.object(gestion, "gate", side_effect=gate_falso), \
             patch.object(dw_gate, "_tope_gate", return_value=10), \
             patch.object(dw_gate, "_politica_tests", return_value=(None, [])), \
             patch.object(dw_gate, "_correr_con_tope", side_effect=correr_con_tope):
            with ThreadPoolExecutor(max_workers=2) as pool:
                uno = pool.submit(verificar, "printf 'Ran 1 test in 0.001s\\n\\nOK\\n'")
                dos = pool.submit(verificar, "printf 'Ran 2 tests in 0.002s\\n\\nOK\\n'")
                codigo1, _, salida1 = uno.result(timeout=30)
                codigo2, _, salida2 = dos.result(timeout=30)
        self.assertEqual((codigo1, codigo2), (0, 0))
        self.assertIn("Ran 1", salida1)
        self.assertNotIn("Ran 2", salida1)
        self.assertIn("Ran 2", salida2)
        self.assertNotIn("Ran 1", salida2)

    def test_gate_sigue_reemitiendo_la_salida(self):
        """El que corre `gate()` a mano ve la salida tal cual, al final."""
        salida = "Ran 7 tests in 0.001s\n\nOK\n"
        capturado = io.StringIO()
        with patch.object(dw_gate, "_verificar_gate", return_value=(0, None, salida)), \
             patch.object(dw_gate, "_gate_sabe_contar", return_value=False), \
             patch.object(dw_gate, "_registrar_gate", side_effect=lambda *a: None), \
             patch.object(dw_gate, "_guardar_log", side_effect=lambda *a: None), \
             contextlib.redirect_stdout(capturado):
            dw_gate.gate(str(self.repo), self.tip)
        self.assertIn(salida, capturado.getvalue())


class EstructuraSalidaPorHiloTest(unittest.TestCase):
    def test_ningun_redirect_stdout_envuelve_correr_en_temporal(self):
        """Candado estructural: los fuentes de `dw/` no redirigen stdout ahí."""
        raiz = Path(__file__).resolve().parents[1] / "dw"
        envueltos = []
        for ruta in sorted(raiz.glob("*.py")):
            arbol = ast.parse(ruta.read_text(encoding="utf-8"), filename=str(ruta))
            for nodo in ast.walk(arbol):
                if not isinstance(nodo, ast.With):
                    continue
                redirige = any(
                    isinstance(item.context_expr, ast.Call)
                    and getattr(item.context_expr.func, "attr", None) == "redirect_stdout"
                    for item in nodo.items)
                if not redirige:
                    continue
                for hijo in ast.walk(nodo):
                    if not isinstance(hijo, ast.Call):
                        continue
                    nombre = getattr(hijo.func, "id", None) or getattr(hijo.func, "attr", None)
                    if nombre == "_correr_en_temporal":
                        envueltos.append(f"{ruta.name}:{nodo.lineno}")
        self.assertEqual(envueltos, [],
                         f"redirect_stdout global alrededor de _correr_en_temporal: {envueltos}")


class VerdeCrucePreFixTest(unittest.TestCase):
    """R2: verde() no reutiliza una completa anterior al fix con intervalo cruzado.

    Las filas se escriben en un gates.jsonl temporal con su `gestion` (la ruta
    que `_filas_gate` inyecta en producción); se calcula desde el archivo, sin
    reescribirlo. Los timestamps son literales: con los fuentes base `verde`
    acepta las dos filas cruzadas y estos tests fallan.
    """

    CONTEO = {"corridos": 3, "fallidos": 0, "errores": 0, "saltados": 0}
    ANTES = "2026-11-25T14:00:00-03:00"   # anterior a e937d03 (15:37:17-03:00)
    DESPUES = "2026-11-25T16:00:00-03:00"  # posterior al fix

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = Path(self.tmp.name) / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.gates = self.gestion / ".sesiones" / dw_gate.GATES

    def _fila(self, *, inicio, duracion_s, sha, resultado="ok", tests=None, **campos):
        fila = {"proyecto": "app", "sha": sha, "inicio": inicio,
                "duracion_s": duracion_s, "resultado": resultado, "modo": "completa",
                "gestion": str(self.gestion),
                "tests": self.CONTEO if resultado.startswith("ok") and tests is None else tests}
        fila.update(campos)
        with self.gates.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        return fila

    def test_completas_anteriores_cruzadas_no_son_verdes(self):
        a = self._fila(inicio=self.ANTES, duracion_s=60, sha="a" * 40)
        b = self._fila(inicio=(datetime.fromisoformat(self.ANTES)
                               + timedelta(seconds=30)).isoformat(),
                       duracion_s=60, sha="b" * 40)
        self.assertFalse(dw_gate.verde(a))
        self.assertFalse(dw_gate.verde(b))

    def test_completas_anteriores_sin_cruce_siguen_siendo_verdes(self):
        a = self._fila(inicio=self.ANTES, duracion_s=60, sha="a" * 40)
        b = self._fila(inicio=(datetime.fromisoformat(self.ANTES)
                               + timedelta(seconds=120)).isoformat(),
                       duracion_s=60, sha="b" * 40)
        self.assertTrue(dw_gate.verde(a))
        self.assertTrue(dw_gate.verde(b))

    def test_fila_con_espera_dos_veces_detecta_cruce(self):
        """Enmienda 3: duracion_s 0 con espera_s 390 (G-461) sí cruza con la siguiente."""
        inicio_b = (datetime.fromisoformat(self.ANTES) + timedelta(seconds=100)).isoformat()
        a = self._fila(inicio=self.ANTES, duracion_s=0, espera_s=390, sha="a" * 40)
        b = self._fila(inicio=inicio_b, duracion_s=120, espera_s=0, sha="b" * 40)
        self.assertFalse(dw_gate.verde(a))
        self.assertFalse(dw_gate.verde(b))

    def test_completas_posteriores_cruzadas_siguen_siendo_verdes(self):
        a = self._fila(inicio=self.DESPUES, duracion_s=60, sha="a" * 40)
        b = self._fila(inicio=(datetime.fromisoformat(self.DESPUES)
                               + timedelta(seconds=30)).isoformat(),
                       duracion_s=60, sha="b" * 40)
        self.assertTrue(dw_gate.verde(a))
        self.assertTrue(dw_gate.verde(b))


if __name__ == "__main__":
    unittest.main()
