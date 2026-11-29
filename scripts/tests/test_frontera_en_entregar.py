"""FRONTERA-EN-ENTREGAR: `entregar` corre solo la conciliación de la frontera.

Candados con dobles de git: ni git, ni gate, ni procesos reales. El rojo sin
el fix es una entrega con un archivo del núcleo en 1001 líneas sin deuda: hoy
se acepta; con el fix se rechaza nombrando la regla R5 y el archivo, antes del
gate y del recibo. El crecimiento (que sí admite OK del dueño) no se mide aquí:
se mide en registrar-pr y mergear, único punto donde puede entrar el OK.
"""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import frontera  # noqa: E402
from dw import entrega as dw_entrega, frontera_pr as dw_frontera_pr  # noqa: E402

BASE = "a" * 40
HEAD = "b" * 40
TREE = "c" * 40
FUSION = "d" * 40  # GATE-ENTREGA-FUSIONADO: el gate corre sobre F, no sobre el head

_REGLA = Path(frontera.__file__).read_text(encoding="utf-8")
_SIN_DEUDA = "# sin deuda\n"


class FronteraEnEntregarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        raiz = Path(self.tmp.name)
        self.project = raiz / "app"
        self.worktree = raiz / "wt-dev"
        self.root = raiz / "gestion" / "inbox"
        (self.project / "scripts").mkdir(parents=True)
        self.worktree.mkdir(parents=True)
        self.root.mkdir(parents=True)
        # El checkout real sí trae el mecanismo: sin él `_exigir_frontera` se salta.
        (self.project / "scripts" / "frontera.txt").write_text(_SIN_DEUDA, encoding="utf-8")
        self.deuda_base = _SIN_DEUDA
        self.contenido = {
            "scripts/frontera.py": _REGLA,
            "scripts/frontera.txt": _SIN_DEUDA,
        }
        self.entry = {
            "id": "T-9--PM-test--001",
            "project": str(self.project),
            "base": BASE,
            "gestion": str(self.root.parent),
            "directory": str(self.worktree),
            "branch": "dev-T-9",
            "session": "ses-T-9",
            "ticket": "T-9",
        }
        self.exigidas = []
        self.gate_corridas = []
        self.completadas = []
        self.real_exigir = dw_entrega._conciliar_frontera

        def parchear(obj, nombre, **kw):
            p = patch.object(obj, nombre, **kw)
            m = p.start()
            self.addCleanup(p.stop)
            return m

        # Fase 1 de `deliver`: los dobles dejan vivo solo el chokepoint nuevo.
        parchear(dw_entrega, "_entry", return_value=self.entry)
        parchear(dw_entrega, "metadata", side_effect=lambda _d: dict(self.entry))
        parchear(dw_entrega, "git", side_effect=self.git_entrega)
        parchear(dw_entrega, "_commit", side_effect=lambda _p, _c: HEAD)
        parchear(dw_entrega, "_clean", side_effect=lambda _d: None)
        parchear(dw_entrega, "_reporte_cita", side_effect=lambda _e, _s: None)
        parchear(dw_entrega, "_recibo_previo", return_value=None)
        parchear(dw_entrega._gate, "_verdes", return_value=True)
        parchear(dw_entrega._gate, "_fusion_entrega",
                 side_effect=lambda _p, _b, _h: (BASE, FUSION, TREE))
        parchear(dw_entrega._gate, "gate", side_effect=self.gate_falso)
        parchear(dw_entrega, "completar", side_effect=self.completar_falso)
        # Git de `frontera_pr`: materializa el head sin un solo subproceso.
        parchear(dw_entrega, "_conciliar_frontera", side_effect=self.exigir)
        parchear(dw_frontera_pr, "git", side_effect=self.git_frontera)
        parchear(dw_frontera_pr, "_commit", side_effect=self.commit_frontera)

    def exigir(self, *args, **kwargs):
        self.exigidas.append((args, kwargs))
        return self.real_exigir(*args, **kwargs)

    def git_entrega(self, repo, *args):
        if args == ("rev-parse", "HEAD"):
            return HEAD
        if args[:2] == ("merge-base", "--is-ancestor"):
            return ""
        if args[:2] == ("diff", "--name-only"):
            return ""
        if args == ("rev-parse", f"{HEAD}^{{tree}}"):
            return TREE
        raise AssertionError(f"git inesperado en entrega: {args}")

    def git_frontera(self, project, *args):
        if args[:3] == ("diff", "-M", "--name-status"):
            return ""  # sin renames: el diff de este doble no mueve archivos
        if args == ("merge-base", BASE, HEAD):
            return BASE
        if args == ("show", f"{BASE}:scripts/frontera.py"):
            return _REGLA
        if args == ("show", f"{BASE}:scripts/frontera.txt"):
            return self.deuda_base
        if args[:2] == ("worktree", "add"):
            arbol = Path(args[3])
            for rel, texto in self.contenido.items():
                destino = arbol / rel
                destino.parent.mkdir(parents=True, exist_ok=True)
                destino.write_text(texto, encoding="utf-8")
            return ""
        if args[:2] == ("worktree", "remove"):
            return ""
        raise AssertionError(f"git inesperado en frontera: {args}")

    def commit_frontera(self, project, ref):
        return BASE if ref == BASE else HEAD

    def gate_falso(self, project, tip, ticket=None, pr=None, *, etapa=None, **kw):
        self.gate_corridas.append((tip, etapa))
        return tip

    def completar_falso(self, root, request_id, sha):
        self.completadas.append((request_id, sha))
        return {"commit": sha, "status": "delivered"}

    def test_entrega_rechaza_r5_antes_del_gate(self):
        """Rojo sin el fix: 1001 líneas sin deuda se aceptaba hoy."""
        self.contenido["scripts/largo.py"] = "x = 1\n" * 1001
        with self.assertRaises(ValueError) as salida:
            dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))
        texto = str(salida.exception)
        self.assertIn("R5", texto)
        self.assertIn("scripts/largo.py:1001", texto)
        self.assertIn("no se corre el gate", texto)
        self.assertEqual(self.gate_corridas, [])
        self.assertEqual(self.completadas, [])
        # Misma comprobación, mismos argumentos: sin motivo de OK del dueño.
        self.assertEqual(len(self.exigidas), 1)
        self.assertEqual(self.exigidas[0],
                         ((str(self.project), BASE, HEAD), {"quien": None}))  # BASE-ROJA-UNA-VEZ: entrega pasa el PM

    def test_entrega_limpia_pasa_igual_que_hoy(self):
        datos = dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))
        self.assertEqual(datos["commit"], HEAD)
        self.assertEqual(self.gate_corridas, [(FUSION, "entrega")])
        self.assertEqual(self.completadas, [(self.entry["id"], HEAD)])
        self.assertEqual(len(self.exigidas), 1)

    def test_deuda_que_crece_se_entrega_y_la_rechaza_registrar_pr(self):
        """Rojo sin el fix: la regresión de PR 362 bloqueaba también la deuda autorizada.

        Entregar mide solo la conciliación; la misma frontera completa, que es la
        que llama registrar-pr (y mergear), sigue exigiendo el OK del dueño.
        """
        self.contenido["scripts/largo.py"] = "x = 1\n" * 1001
        self.contenido["scripts/largo2.py"] = "x = 1\n" * 1001
        self.deuda_base = "R5 scripts/largo.py:1001  # BASE\n"
        self.contenido["scripts/frontera.txt"] = (
            self.deuda_base + "R5 scripts/largo2.py:1001  # NUEVA\n")
        datos = dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))
        self.assertEqual(datos["commit"], HEAD)
        self.assertEqual(self.gate_corridas, [(FUSION, "entrega")])
        self.assertEqual(self.completadas, [(self.entry["id"], HEAD)])
        # Sin motivo: entregar solo concilia, nunca mide el crecimiento.
        self.assertEqual(len(self.exigidas), 1)
        self.assertEqual(self.exigidas[0],
                         ((str(self.project), BASE, HEAD), {"quien": None}))  # BASE-ROJA-UNA-VEZ: entrega pasa el PM
        # La frontera de registrar-pr/mergear sí lo rechaza sin OK y lo acepta con él.
        with self.assertRaisesRegex(ValueError, "sin OK del dueño"):
            dw_frontera_pr._exigir_frontera(str(self.project), BASE, HEAD)
        self.assertIsNone(dw_frontera_pr._exigir_frontera(
            str(self.project), BASE, HEAD, "OK del dueño M-1: x"))


if __name__ == "__main__":
    unittest.main()
