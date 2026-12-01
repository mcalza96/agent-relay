"""REGISTRO-FRENO-CON-SALIDA: el freno intenta los dos lados y clasifica en un punto.

Candados unitarios: sin git, ni subprocesos, ni reloj. Los fallos se inyectan
por lado en los dobles de las primitivas de materialización y derivación (el
mismo montaje de `EstadoSinRetrocesoTest`). La primitiva de reintento es la de
main: `SIN_VEREDICTO` clasifica y `_reintentar` reencola una vez.
"""
from __future__ import annotations

import os
import tempfile
import unittest
from pathlib import Path
from subprocess import CalledProcessError, TimeoutExpired  # excepciones, sin proceso
from unittest import mock

import gate.queue as gate_cola  # noqa: E402
import board.status as status  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
# Los tests pueden importar privados ajenos; no los acceden por atributo.
from gate.queue import _escribir, _reintentar, _terminar  # noqa: E402
from board.status import _tiene_comando  # noqa: E402

LITERALES = 'def sin_retroceso(...):\n    pass\nadd_parser("sin-retroceso"\n'


class MontajeFreno(unittest.TestCase):
    """Dos árboles falsos con el comando; los efectos se inyectan por lado."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.proj = os.path.join(self.tmp.name, "app")
        os.makedirs(os.path.join(self.proj, ".git"))
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.main_sha = "a" * 40
        self.head_sha = "b" * 40
        # None = deriva; otra cosa = excepción que levanta ese lado.
        self.efectos = {"main": None, "head": None}
        self.efecto_ref = None
        self.retrocede = False
        self.lados = []

        def codigo_ref(project, ref, destino):
            if self.efecto_ref is not None:
                raise self.efecto_ref
            raiz = os.path.join(destino, "scripts")
            os.makedirs(os.path.join(raiz, "board"), exist_ok=True)
            Path(raiz, "board", "status.py").write_text(LITERALES, encoding="utf-8")
            return raiz

        def derivar_en(codigo, gr, root, tickets):
            lado = "head" if "head" in Path(codigo).parts else "main"
            self.lados.append(lado)
            if self.retrocede and lado == "head":
                return {t: "pending" for t in tickets}
            if self.efectos[lado] is not None:
                raise self.efectos[lado]
            return {t: "closed" for t in tickets}

        self.entrar = context = mock.patch.multiple(
            status,
            _codigo_ref=mock.Mock(side_effect=codigo_ref),
            _derivar_en=mock.Mock(side_effect=derivar_en),
            _tickets_sin_pedido_vivo=mock.Mock(return_value=["T-1"]),
        )
        self.addCleanup(self.entrar.stop)
        self.entrar.start()

    def _frenar(self, estado_ok=None):
        return status.frenar(self.proj, self.head_sha, self.root,
                             self.main_sha, estado_ok)

    def _en_cola(self, estado, nota):
        """Clasificación real: `_terminar` reencola una vez (`worktree.approvals.reintentar`)."""
        gestion = os.path.join(self.tmp.name, "gestion")
        fila = {"id": "G-1", "estado": estado, "root": self.root,
                "project": self.proj, "sha": self.head_sha, "tipo": "entrega",
                "ticket": "T-1", "reintentos": 0}
        _escribir(gestion, [fila])
        final = _terminar(gestion, "G-1", estado, {"detalle": nota})
        return final, _reintentar(gestion, final)


class RegistroFrenoConSalidaTest(MontajeFreno):
    def test_head_no_deriva_es_rojo_de_la_pr(self):
        self.efectos["head"] = ValueError("derivación falló con 1: SyntaxError")
        estado, nota = self._frenar()
        self.assertEqual(estado, "rojo", nota)
        self.assertIn("el head no deriva", nota)
        self.assertIn("SyntaxError", nota)
        self.assertNotIn("--estado-ok", nota)

    def test_main_falla_y_el_head_se_intenta_igual(self):
        self.efectos["main"] = ValueError("derivación falló con 1: main roto")
        estado, nota = self._frenar()
        self.assertEqual(self.lados, ["main", "head"])
        self.assertEqual(estado, "error", nota)
        self.assertIn("main no deriva", nota)

    def test_timeout_del_hijo_se_reintenta_por_la_cola(self):
        self.efectos["head"] = TimeoutExpired(["python3"], 120)
        estado, nota = self._frenar()
        self.assertEqual(estado, "error", nota)
        self.assertIn(gate_cola.SIN_VEREDICTO, nota)
        final, reencolado = self._en_cola(estado, nota)
        self.assertEqual(final["estado"], "interrumpido")
        self.assertEqual(reencolado["reintentos"], 1)

    def test_git_archive_caido_es_pasajero(self):
        self.efecto_ref = CalledProcessError(128, ["git", "archive"])
        estado, nota = self._frenar()
        self.assertEqual(estado, "error", nota)
        self.assertIn(gate_cola.SIN_VEREDICTO, nota)
        final, reencolado = self._en_cola(estado, nota)
        self.assertEqual(final["estado"], "interrumpido")
        self.assertEqual(reencolado["reintentos"], 1)

    def test_ambos_fallan_nombra_los_dos_lados(self):
        self.efectos["main"] = ValueError("derivación falló con 1: CAUSA-MAIN")
        self.efectos["head"] = ValueError("derivación falló con 1: CAUSA-HEAD")
        estado, nota = self._frenar()
        self.assertEqual(estado, "error", nota)
        self.assertIn("main no deriva:", nota)
        self.assertIn("CAUSA-MAIN", nota)
        self.assertIn("head tampoco:", nota)
        self.assertIn("CAUSA-HEAD", nota)

    def test_fallo_determinista_no_se_reintenta(self):
        self.efectos["head"] = ValueError("derivación falló con 1: SyntaxError")
        estado, nota = self._frenar()
        final, reencolado = self._en_cola(estado, nota)
        self.assertEqual(final["estado"], estado)
        self.assertNotIn(gate_cola.SIN_VEREDICTO, nota)
        self.assertIsNone(reencolado)


class LiteralesDelComandoTest(unittest.TestCase):
    def test_literales_del_comando_siguen_en_status(self):
        fuente = Path(script("status")).read_text(encoding="utf-8")
        self.assertIn("def sin_retroceso(", fuente)
        self.assertIn('add_parser("sin-retroceso"', fuente)
        self.assertTrue(_tiene_comando(str(Path(script("status")).parent.parent)))


class TablaDelObjetivoTest(MontajeFreno):
    """La definición de hecho: una corrida de la CLI por cada fila de la tabla."""

    def test_cli_por_cada_fila_de_la_tabla(self):
        import contextlib
        import io

        casos = (
            ("deriva / deriva", {}, 0, False),
            ("deriva / deriva con retroceso", {}, 1, True),
            ("deriva / falla determinista",
             {"head": ValueError("derivación falló con 1: SyntaxError")}, 1, False),
            ("cualquiera / falla pasajera",
             {"head": TimeoutExpired(["python3"], 120)}, 2, False),
            ("falla determinista / cualquiera",
             {"main": ValueError("derivación falló con 1: CAUSA-MAIN")}, 2, False),
        )
        for titulo, efectos, esperado, retrocede in casos:
            self.efectos = {"main": None, "head": None, **efectos}
            self.retrocede = retrocede
            salida = io.StringIO()
            with contextlib.redirect_stdout(salida):
                rc = status.main(["sin-retroceso", self.proj, self.head_sha,
                                  self.root])
            print(f"$ status.py sin-retroceso  # {titulo}")
            print(salida.getvalue().rstrip())
            print(f"rc={rc}")
            self.assertEqual(rc, esperado)
            self.assertEqual("RETROCESO T-1" in salida.getvalue(), retrocede)


if __name__ == "__main__":
    unittest.main()
