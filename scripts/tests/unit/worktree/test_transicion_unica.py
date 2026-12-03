"""TRANSICION-UNICA: candados del único punto que escribe transiciones del pedido.

- un solo escritor: ningún módulo de `scripts/` (sin tests) escribe un recibo
  con `write_request` ni asigna `status` sobre un recibo fuera de `transicion.py`;
- lock no anidable: `transicionar` con `launch_lock` tomado falla al instante;
- tabla cerrada: `closed → delivered` rechaza y `closed` sin retiro verificado
  también;
- paridad: la secuencia entregar → verificar → cerrar deja el mismo recibo,
  con una sola escritura por transición y sin cambios de estado intermedios.
"""
import ast
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real
from worktree import transition as transicion  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from core import rust_puente  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[3]
CANDADO_GLOBAL = True  # recorre `scripts/`: el gate incremental lo corre siempre
SHA = "a" * 40


def _nombre(func) -> str:
    if isinstance(func, ast.Name):
        return func.id
    if isinstance(func, ast.Attribute):
        return func.attr
    return ""


def _escribe_status(nodo) -> bool:
    """Asignación de `status` en el cuerpo de una función (no una lectura)."""
    for sub in ast.walk(nodo):
        if isinstance(sub, ast.keyword) and sub.arg == "status":
            return True
        if isinstance(sub, ast.Call) and _nombre(sub.func) == "update" and \
                any(k.arg == "status" for k in sub.keywords):
            return True
    return False


@integracion
class TransicionUnicaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.pid = "T-1--PM-test--001"
        self.path = transicion.receipt(self.root, self.pid)
        self.identidad = {"id": self.pid, "project": "/tmp/app", "branch": "dev/T-1",
                          "base": "b" * 40, "gestion": "/tmp/gestion",
                          "directory": "/tmp/wt", "session": "ses_T-1"}

    def _recibo(self, estado="delivered", **campos):
        datos = dict(self.identidad, status=estado, commit=SHA, **campos)
        inbox.write_request(str(self.path), datos)
        return datos

    def _leer(self):
        return json.loads(self.path.read_text())

    def test_un_solo_escritor_de_recibos(self):
        """Candado estático: recorre `scripts/` (sin tests) buscando escritores."""
        encontrados = []
        for py in sorted(SCRIPTS.rglob("*.py")):
            if "tests" in py.parts or py.name in ("transition.py", "mailbox.py"):
                continue
            fuente = py.read_text(encoding="utf-8")
            if not any(s in fuente for s in ("write_request", ".delivery", "receipt(")):
                continue
            arbol = ast.parse(fuente)
            for nodo in ast.walk(arbol):
                if isinstance(nodo, ast.Call) and _nombre(nodo.func) == "write_request":
                    frag = ast.get_source_segment(fuente, nodo) or ""
                    if ("receipt(" in frag or ".delivery" in frag
                            or py.parent.name == "dw" or py.name == "pr_watch.py"):
                        encontrados.append(f"{py.relative_to(SCRIPTS)}:{nodo.lineno}: write_request sobre recibo")
                if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    frag = ast.get_source_segment(fuente, nodo) or ""
                    if ("receipt(" not in frag and ".delivery" not in frag) or not _escribe_status(nodo):
                        continue
                    encontrados.append(f"{py.relative_to(SCRIPTS)}:{nodo.lineno}: asigna status a un recibo")
        self.assertEqual(encontrados, [], "\n".join(encontrados))

    def test_sin_binario_falla_sin_escribir_por_python(self):
        """Sin binario no hay respaldo: ni archivo nuevo ni `write_request`."""
        with patch.object(rust_puente, "_binario", return_value=None), \
                patch.object(inbox, "write_request",
                             side_effect=AssertionError("escritura Python prohibida")):
            with self.assertRaisesRegex(ValueError, "sin binario relay"):
                transicion.transicionar(str(self.root), self.pid, "delivered", commit=SHA)
        self.assertFalse(self.path.exists())

    def test_lock_no_anidable(self):
        antes = self._recibo()
        with inbox.launch_lock(str(self.root)):
            with self.assertRaisesRegex(ValueError, "launch_lock ya tomado en este hilo"):
                transicion.transicionar(str(self.root), self.pid, "verified", verified=SHA)
        self.assertEqual(self._leer(), antes)

    def test_tabla_cerrada(self):
        self._recibo("closed")
        with self.assertRaisesRegex(ValueError, "no permitida"):
            transicion.transicionar(str(self.root), self.pid, "delivered")
        self._recibo()
        with self.assertRaisesRegex(ValueError, "sin retiro verificado"):
            transicion.transicionar(str(self.root), self.pid, "closed", despliegue={})
        self.assertEqual(self._leer()["status"], "delivered")

    def test_paridad_secuencia_y_una_escritura_por_paso(self):
        escritos = []
        real = rust_puente.llamar

        def proyectar(subcomando, carga):
            escritos.append(carga["id"])
            return real(subcomando, carga)

        with patch.object(rust_puente, "llamar", side_effect=proyectar):
            entregado = transicion.transicionar(str(self.root), self.pid, "delivered",
                                                **{k: v for k, v in self.identidad.items() if k != "id"},
                                                commit=SHA)
            self.assertEqual(entregado["status"], "delivered")
            verificado = transicion.transicionar(str(self.root), self.pid, "verified", verified=SHA)
            self.assertEqual(verificado["status"], "verified")
            cerrado = transicion.transicionar(str(self.root), self.pid, "closed", despliegue={"estado": "ok"})
            self.assertEqual(cerrado["status"], "closed")
            self.assertEqual(cerrado["verified"], SHA)
            self.assertEqual(cerrado["despliegue"], {"estado": "ok"})
        self.assertEqual(escritos, [self.pid] * 3)
        self.assertEqual(self._leer(), cerrado)


if __name__ == "__main__":
    unittest.main()
