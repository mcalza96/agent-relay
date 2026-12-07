"""REGISTRO-MINIMO (paso 10 de GATE-SIMPLE): un merge escribe en pocos almacenes.

Tras `mergear` real (fila de merge, push de F) solo pueden haber cambiado bajo la gestión y
`.sesiones`: el libro `gates.jsonl`, el recibo `.lanzar/*.delivery`, el log de la última suite
roja, STATUS y los buzones. Todo otro archivo (gate-resultado, cierre-pr, gate-detalle,
aprobaciones.jsonl, gate-senales.log, duraciones-tests.jsonl...) es basura de registro."""
import os
import sys
import unittest
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from integracion import integracion  # noqa: E402
from dw_fixture import DevWorktreeFixture  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import delivery as dw_entrega; from worktree import register as dw_registro  # noqa: E402

PERMITIDOS = ("gates.jsonl", ".delivery", "STATUS", "inbox", "avisos", "ultimo-rojo", "suite-roja",
              ".lock",  # candados de exclusión, no almacenes
              # Lo lee el reparto LPT de `python_parallel` y `frontera`: no se puede quitar aún.
              "duraciones-tests.jsonl")


def _foto(raiz: Path) -> dict:
    res = {}
    for dirpath, dirnames, nombres in os.walk(raiz):
        dirnames[:] = [d for d in dirnames if d != ".git"]
        for n in nombres:
            p = os.path.join(dirpath, n)
            try:
                st = os.stat(p)
            except OSError:
                continue
            res[os.path.relpath(p, raiz)] = (st.st_mtime_ns, st.st_size)
    return res


@integracion
@lento("git real y fila de merge: lista lo que mergear escribe")
class RegistroMinimoTest(DevWorktreeFixture, unittest.TestCase):
    prefijo = DevWorktreeFixture.prefijo
    prefijo_registrado = DevWorktreeFixture.prefijo_registrado

    def test_mergear_solo_escribe_libro_recibo_log_rojo_status_y_buzones(self):
        e, sha = self.prefijo_registrado()
        gestion = self.root.parent
        antes = _foto(gestion)
        self.assertEqual(self.mergear_por_fila(sha)["status"], "closed")
        despues = _foto(gestion)
        tocados = sorted(r for r, v in despues.items() if antes.get(r) != v)
        sobran = [r for r in tocados if not any(m in r for m in PERMITIDOS)]
        self.assertEqual(sobran, [], f"mergear escribió fuera del registro mínimo: {sobran}")


if __name__ == "__main__":
    unittest.main()
