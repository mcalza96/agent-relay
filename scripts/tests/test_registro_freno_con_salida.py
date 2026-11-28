"""REGISTRO-FRENO-CON-SALIDA: el freno dice qué lado falló y cada clase tiene salida.

Ocho candados sobre el montaje de `EstadoSinRetrocesoTest`: dos árboles
materializados por doble, dos derivaciones parchadas por lado, sin reloj.
Seis son rojos sobre la base `07803716` (1, 2, 3, 4, 6 y 8; el 2 y el 8 con la
enmienda R1 de M-1271); los otros dos (5 y 7) ya pasaban y fijan que los
literales del comando se quedan en `status.py` y que solo lo pasajero se
reencola. No corre la suite: la corre el gate.
"""
from __future__ import annotations

import os
import sys
import unittest
from pathlib import Path
from subprocess import CalledProcessError, TimeoutExpired
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import gate_transitorio  # noqa: E402
import status  # noqa: E402
from integracion import integracion  # noqa: E402
from test_estado_sin_retroceso import FrenoFixture, HEAD  # noqa: E402
from worktree_fixture import lento  # noqa: E402


@integracion
@lento('git real del fixture; las dos derivaciones van por doble, sin subprocesos')
class RegistroFrenoConSalidaTest(FrenoFixture):
    """Un ticket cerrado en main: cada lado se parcha por separado."""

    def _preparar(self):
        self.tablero()
        self.recibo("FRONTERA-UNICA", self.sha, "closed")
        self.recibo("FRONTERA-UNICA", None, "descartado")

    def _derivar_por_lado(self, main=None, head=None):
        """Doble de `_derivar_en`: distingue el árbol por su ruta, no por orden."""
        def derivar(codigo, gr, root, tickets):
            lado = main if codigo.endswith(os.path.join("main", "scripts")) else head
            if lado is None:
                return {t: "closed" for t in tickets}
            return lado(codigo, gr, root, tickets)

        return mock.patch.object(status, "_derivar_en", side_effect=derivar)

    def _frenar(self, estado_ok=None):
        return status.frenar(str(self.proj), HEAD, str(self.root), self.sha, estado_ok)

    def test_head_no_deriva_es_rojo_de_la_pr(self):
        self._preparar()

        def roto(*_):
            raise ValueError("derivación falló con SyntaxError")

        with self._derivar_por_lado(head=roto):
            estado, nota = self._frenar()
        self.assertEqual(estado, "rojo", nota)
        self.assertIn("el head no deriva", nota)
        self.assertIn("SyntaxError", nota)
        self.assertNotIn("--estado-ok", nota)

    def test_main_falla_y_el_head_se_intenta_igual(self):
        self._preparar()
        llamadas = []

        def roto(*_):
            raise ValueError("derivación falló con causa-main")

        def head(codigo, gr, root, tickets):
            llamadas.append(codigo)
            return {t: "closed" for t in tickets}

        with self._derivar_por_lado(main=roto, head=head):
            estado, nota = self._frenar()
        self.assertEqual(len(llamadas), 1)
        self.assertEqual(self.codigos, [self.sha, HEAD])
        self.assertEqual(estado, "rojo", nota)  # enmienda R1: rojo firmable
        self.assertIn("main no deriva", nota)
        self.assertIn("--estado-ok", nota)

    def test_main_no_deriva_con_estado_ok_pasa_con_constancia(self):
        """Candado 8 (M-1271): el ack del PO deja pasar y queda en la nota."""
        self._preparar()
        llamadas = []

        def roto(*_):
            raise ValueError("derivación falló con causa-main")

        def head(codigo, gr, root, tickets):
            llamadas.append(codigo)
            return {t: "closed" for t in tickets}

        with self._derivar_por_lado(main=roto, head=head):
            estado, nota = self._frenar("motivo")
        self.assertEqual(len(llamadas), 1)
        self.assertNotIn(estado, ("rojo", "error"), nota)
        self.assertIn("main no deriva", nota)
        self.assertIn("motivo", nota)

    def test_timeout_del_hijo_se_reintenta_por_la_cola(self):
        self._preparar()

        def roto(*_):
            raise TimeoutExpired(cmd=["python3", "-c", "derivar"], timeout=120)

        with self._derivar_por_lado(head=roto):
            estado, nota = self._frenar()
        self.assertEqual(estado, "error", nota)
        self.assertEqual(gate_transitorio.clasificar(estado, nota), "interrumpido", nota)

    def test_git_archive_caido_es_pasajero(self):
        self._preparar()

        def codigo_ref(project, ref, destino):
            if ref == self.sha:  # main se materializa; el head se cae
                return self._codigo_ref(project, ref, destino)
            raise CalledProcessError(128, ["git", "archive", ref])

        with mock.patch.object(status, "_codigo_ref", side_effect=codigo_ref):
            estado, nota = self._frenar()
        self.assertEqual(estado, "error", nota)
        self.assertEqual(gate_transitorio.clasificar(estado, nota), "interrumpido", nota)

    def test_ambos_fallan_nombra_los_dos_lados(self):
        self._preparar()

        def main_roto(*_):
            raise ValueError("derivación falló con causa-main")

        def head_roto(*_):
            raise ValueError("derivación falló con causa-head")

        with self._derivar_por_lado(main=main_roto, head=head_roto):
            estado, nota = self._frenar()
        self.assertEqual(estado, "error", nota)
        self.assertIn("causa-main", nota)
        self.assertIn("causa-head", nota)
        self.assertIn("main no deriva", nota)
        self.assertIn("head", nota)

    def test_fallo_determinista_no_se_reintenta(self):
        self._preparar()

        def roto(*_):
            raise ValueError("derivación falló con causa-head")

        with self._derivar_por_lado(head=roto):
            estado, nota = self._frenar()
        self.assertEqual(gate_transitorio.clasificar(estado, nota), estado, nota)


class LiteralesDelComandoTest(unittest.TestCase):
    def test_literales_del_comando_siguen_en_status(self):
        fuente = (HERE.parent / "status.py").read_text(encoding="utf-8")
        self.assertIn("def sin_retroceso(", fuente)
        self.assertIn('add_parser("sin-retroceso"', fuente)
        self.assertTrue(status._tiene_comando(str(HERE.parent)))


if __name__ == "__main__":
    unittest.main()
