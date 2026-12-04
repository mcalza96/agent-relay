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

from gate import runner as dw_gate  # noqa: E402
import core.config as gestion  # noqa: E402
import _junit_falso  # noqa: E402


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
        with patch.object(dw_gate, "_verificar_gate", return_value=(0, (_junit_falso.resumen(), []), salida)), \
             patch.object(dw_gate, "_declara_resultados", return_value=True), \
             patch.object(dw_gate, "_registrar_gate", side_effect=lambda *a: None), \
             patch.object(dw_gate, "_guardar_log", side_effect=lambda *a: None), \
             contextlib.redirect_stdout(capturado):
            dw_gate.gate(str(self.repo), self.tip)
        self.assertIn(salida, capturado.getvalue())


class EstructuraSalidaPorHiloTest(unittest.TestCase):
    def test_ningun_redirect_stdout_envuelve_correr_en_temporal(self):
        """Candado estructural: los fuentes de `dw/` no redirigen stdout ahí."""
        raiz = Path(__file__).resolve().parents[3] / "dw"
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


@lento('repo temporal + binario real: verde() evalua filas cruzadas de verdad')
@integracion
class VerdeCrucePreFixTest(unittest.TestCase):
    """R4: verde() no reutiliza una completa SIN `salida_por_hilo` que se cruza.

    El campo lo escribe el código nuevo; no hay corte de tiempo. Las filas se
    escriben en un gates.jsonl temporal con su `gestion` (la ruta que
    `_filas_gate` inyecta en producción); se calcula desde el archivo, sin
    reescribirlo. Con los fuentes base `verde` acepta las filas cruzadas.
    """

    CONTEO = {"corridos": 3, "fallidos": 0, "errores": 0, "saltados": 0}
    ANTES = "2026-11-25T14:00:00-03:00"   # sin campo: pasa por el cruce
    DESPUES = "2026-11-25T16:00:00-03:00"  # sin campo: también pasa por el cruce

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

    def test_fila_con_espera_dos_veces_detecta_cruce(self):
        """Enmienda 3: duracion_s 0 con espera_s 390 (G-461) sí cruza con la siguiente."""
        inicio_b = (datetime.fromisoformat(self.ANTES) + timedelta(seconds=100)).isoformat()
        a = self._fila(inicio=self.ANTES, duracion_s=0, espera_s=390, sha="a" * 40)
        b = self._fila(inicio=inicio_b, duracion_s=120, sha="b" * 40)
        self.assertFalse(dw_gate.verde(a))
        self.assertFalse(dw_gate.verde(b))

    def test_fila_nueva_con_campo_cruzada_sigue_siendo_verde(self):
        """El campo, no la fecha, decide: las filas del código nuevo se exceptúan."""
        a = self._fila(inicio=self.ANTES, duracion_s=60, sha="a" * 40, salida_por_hilo=True)
        b = self._fila(inicio=(datetime.fromisoformat(self.ANTES)
                               + timedelta(seconds=30)).isoformat(),
                       duracion_s=60, sha="b" * 40, salida_por_hilo=True)
        self.assertTrue(dw_gate.verde(a))
        self.assertTrue(dw_gate.verde(b))

    def test_fila_posterior_sin_campo_cruza_y_no_es_verde(self):
        """M-627: sin corte de tiempo, una fila tardía sin el campo también se rechaza."""
        a = self._fila(inicio=self.DESPUES, duracion_s=60, sha="a" * 40)
        b = self._fila(inicio=(datetime.fromisoformat(self.DESPUES)
                               + timedelta(seconds=30)).isoformat(),
                       duracion_s=60, sha="b" * 40)
        self.assertFalse(dw_gate.verde(a))
        self.assertFalse(dw_gate.verde(b))

    def test_filas_reales_contaminadas_dejan_de_ser_verdes(self):
        """M-627: G-445, G-463 y G-464 (gates.jsonl real) dejan de ser verdes."""
        g444 = self._fila(inicio="2026-11-25T15:15:02-03:00", duracion_s=92,
                          espera_s=195.99, sha="43414889" + "a" * 32)
        g445 = self._fila(inicio="2026-11-25T15:18:08-03:00", duracion_s=16,
                          espera_s=192.35, sha="02164acc" + "b" * 32)
        g461 = self._fila(inicio="2026-11-25T16:16:18-03:00", duracion_s=0,
                          espera_s=390.64, sha="063f6be3" + "c" * 32)
        g463_otra = self._fila(inicio="2026-11-25T16:20:38-03:00", duracion_s=0,
                               espera_s=612.46, sha="5b90aa5d" + "d" * 32)
        g463 = self._fila(inicio="2026-11-25T16:20:39-03:00", duracion_s=140,
                          espera_s=195.37, sha="774ec779" + "e" * 32)
        g464 = self._fila(inicio="2026-11-25T16:29:22-03:00", duracion_s=18,
                          espera_s=283.31, sha="77c9d2bb" + "f" * 32)
        self.assertFalse(dw_gate.verde(g445))
        self.assertFalse(dw_gate.verde(g463))
        self.assertFalse(dw_gate.verde(g464))
        # Las contrapartes con las que se cruzan también quedan fuera de caché.
        self.assertFalse(dw_gate.verde(g444))
        self.assertFalse(dw_gate.verde(g463_otra))
        self.assertFalse(dw_gate.verde(g461))


@lento('gate() con git real y sin suite: comprueba la fila que escribe')
@integracion
class FilaSalidaPorHiloTest(unittest.TestCase):
    """R4: el código nuevo deja constancia del fix en la fila que escribe."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "repo"
        self.repo.mkdir()
        subprocess.run(["git", "init", "-q", str(self.repo)], check=True)
        subprocess.run(["git", "-C", str(self.repo), "-c", "user.name=t", "-c",
                        "user.email=t@t", "commit", "--allow-empty", "-qm", "base"], check=True)
        self.tip = subprocess.run(["git", "-C", str(self.repo), "rev-parse", "HEAD"],
                                  check=True, capture_output=True, text=True).stdout.strip()

    def _correr_gate(self, *, etapa=None):
        registrada = []
        salida = "Ran 7 tests in 0.001s\n\nOK\n"
        with patch.object(dw_gate, "_verificar_gate", return_value=(0, (_junit_falso.resumen(), []), salida)), \
             patch.object(dw_gate, "_declara_resultados", return_value=True), \
             patch.object(dw_gate, "_registrar_gate",
                          side_effect=lambda _p, fila: registrada.append(dict(fila))), \
             patch.object(dw_gate, "_guardar_log", side_effect=lambda *_a: None), \
             patch.object(dw_gate, "_verdes", return_value=False), \
             contextlib.redirect_stdout(io.StringIO()):
            dw_gate.gate(str(self.repo), self.tip, etapa=etapa)
        return registrada

    def test_gate_completo_escribe_el_campo(self):
        registrada = self._correr_gate()
        self.assertEqual(len(registrada), 1)
        self.assertIs(registrada[0].get("salida_por_hilo"), True)
        self.assertIsInstance(registrada[0]["duracion_s"], int)

    def test_fila_de_cache_escribe_el_campo(self):
        registrada = self._correr_gate(etapa="cache")
        self.assertEqual(len(registrada), 1)
        self.assertIs(registrada[0].get("salida_por_hilo"), True)


class FasesEnDwFasesTest(unittest.TestCase):
    """R5 (PERF-29 M-634): las fases viven en `dw.fases`, no en `dw.cierre`."""

    def test_fases_se_importan_de_dw_fases_y_cierre_no_las_define(self):
        from core import phases as dw_fases  # import perezoso: rojo si no existe el módulo

        self.assertEqual(dw_fases.comandos("echo a && echo b"), ["echo a && echo b"])
        self.assertEqual(dw_fases.comandos(["echo a", "echo b"]), ["echo a", "echo b"])
        medido = {}
        codigo, salida = dw_fases.correr_fases(
            ["echo a", "echo b"], lambda paso: (0, paso + "\n"), medido)
        self.assertEqual((codigo, salida), (0, "echo a\necho b\n"))
        self.assertEqual(len(medido), 2)

        fuente = (Path(__file__).resolve().parents[3] / "worktree/close.py").read_text(encoding="utf-8")
        definidas = {nodo.name for nodo in ast.walk(ast.parse(fuente))
                     if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef))}
        self.assertFalse({"comandos", "correr_fases"} & definidas)


if __name__ == "__main__":
    unittest.main()
