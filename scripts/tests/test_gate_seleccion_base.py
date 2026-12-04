"""GATE-SELECCION-BASE: la selección de entrega compara contra merge-base(main, head).

Dobles en memoria para git, suite, caché y adapter: sin suites ni git real.
El JUnit del temporal lo parsea el binario real (`relay gate`): integración.
El head integró un main que traía cambios de núcleo; la base del pedido es la
ref del lanzamiento. Con la regla, solo se selecciona el módulo del pedido.
"""
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import patch

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

BASE_PEDIDO = "refs/remotes/origin/main"  # lo que el pedido guarda al lanzarse
MAIN_INTEGRADO = "1" * 40                 # main ya integrado en el head
HEAD = "d" * 40
MODULO_PEDIDO = "test_modulo_del_pedido"

# Diff simulado: desde la base del pedido entran los cambios de núcleo de main;
# desde el merge-base solo queda lo que el pedido cambió.
DIF = {
    BASE_PEDIDO: ["scripts/gate/runner.py", "scripts/tests/test_core_de_main.py"],
    MAIN_INTEGRADO: [f"scripts/tests/{MODULO_PEDIDO}.py"],
}


def _rutas():
    import sys
    ruta = str(Path(__file__).resolve().parents[1])
    if ruta not in sys.path:
        sys.path.insert(0, ruta)


def _junit():
    raiz = ET.Element("testsuite", tests="1", failures="0", errors="0")
    ET.SubElement(raiz, "testcase", name=MODULO_PEDIDO, classname="entrega")
    return ET.tostring(raiz, encoding="unicode")


class Adaptador:
    """Adapter ficticio: selecciona los stems del diff que devuelve el git doble."""

    _git = None
    _compartidos = set()

    @staticmethod
    def _modulos_afectados(project, base, head, dirdesc):
        cambiados = Adaptador._git(project, "diff", "--name-only", "--no-renames", base, head)
        return sorted(Path(c).stem for c in cambiados.splitlines()
                      if c.startswith(dirdesc.rstrip("/") + "/")), None


@integracion
@lento('el JUnit del temporal lo parsea el binario real')
class SeleccionBaseTest(unittest.TestCase):
    def setUp(self):
        _rutas()
        from gate import runner as gate
        import gate.boundary as frontera
        self.gate = gate
        self.frontera = frontera
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        raiz = Path(self.temp.name)
        self.proyecto = raiz / "app"
        (self.proyecto / ".agent-relay").mkdir(parents=True)
        (raiz / "gestion" / ".sesiones").mkdir(parents=True)
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s scripts/tests"\n'
            'junit = "reports/junit.xml"\ngate_entrega = "sh sel.sh"\n' % (raiz / "gestion"),
            encoding="utf-8")
        self.filas, self.consultas, self.env, self.modulos = [], [], {}, []

    def _git(self, _proyecto, *args):
        a = list(args)
        if a[0] == "rev-parse" and a[-1].endswith("^{commit}"):
            return a[-1][:-9]
        if a[0] == "rev-parse" and a[-1].endswith("^{tree}"):
            return "e" * 40
        if a[0] == "merge-base":
            self.consultas.append(tuple(a[1:]))
            return MAIN_INTEGRADO
        if a[:2] == ["diff", "--name-only"]:
            return "\n".join(DIF.get(a[-2], []))
        raise AssertionError(f"git inesperado: {a!r}")

    def _correr(self, proyecto, tip, comando, **kw):
        self.env = kw.get("extra_env") or {}
        self.modulos, _ = self.gate._modulos_afectados(
            proyecto, self.env["GATE_BASE"], tip, "scripts/tests")
        destino = Path(proyecto) / "reports"
        destino.mkdir(parents=True, exist_ok=True)
        (destino / "junit.xml").write_text(_junit(), encoding="utf-8")
        resumen, avisos = self.frontera._leer_junit_xml(str(destino / "junit.xml"))
        return 0, "", (resumen, avisos)

    def test_head_que_integra_main_selecciona_solo_el_modulo_del_pedido(self):
        with patch.object(self.gate, "_seleccion", Adaptador), \
             patch.object(self.gate, "git", side_effect=self._git), \
             patch.object(self.gate, "_commit", side_effect=lambda _p, s: s), \
             patch.object(self.gate, "_verdes", return_value=False), \
             patch.object(self.gate, "_registrar_gate", side_effect=lambda _p, f: self.filas.append(f)), \
             patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr):
            self.gate._gate_entrega(str(self.proyecto), HEAD, BASE_PEDIDO,
                                    gate_base=BASE_PEDIDO, ticket="T", sha_dev=HEAD)
        self.assertEqual(self.consultas, [("refs/remotes/origin/main", HEAD)])
        self.assertEqual(self.env["GATE_BASE"], MAIN_INTEGRADO)
        self.assertEqual(self.modulos, [MODULO_PEDIDO])
        self.assertEqual(self.filas[-1]["resultado"], "ok-incremental")


class BaseSinMainLocalTest(unittest.TestCase):
    """R2 (G-2668): con la ref de main ausente, la base nueva sigue rigiendo.

    Dobles en memoria: el árbol temporal sin `refs/remotes/origin/main` se
    simula con un `git` que rechaza esa consulta; el main integrado en el head
    es su segundo padre.
    """

    def setUp(self):
        _rutas()
        from gate import runner as gate
        import gate.boundary as frontera
        self.gate = gate
        self.frontera = frontera

    def _env_con(self, git):
        with patch.object(self.gate, "git", side_effect=git):
            return self.gate._env_gate("/app", HEAD, BASE_PEDIDO)

    def test_sin_main_local_la_base_sale_del_main_integrado_en_el_head(self):
        consultas = []

        def git(_proyecto, *args):
            consultas.append(args)
            if args[1] == "refs/remotes/origin/main":
                raise ValueError("sin refs/remotes/origin/main en el temporal")
            return MAIN_INTEGRADO

        env = self._env_con(git)
        self.assertEqual(consultas, [("merge-base", "refs/remotes/origin/main", HEAD),
                                     ("merge-base", f"{HEAD}^2", HEAD)])
        self.assertEqual(env, {"GATE_BASE": MAIN_INTEGRADO, "GATE_HEAD": HEAD})

    def test_sin_main_local_ni_head_merge_conserva_la_base_del_pedido(self):
        consultas = []

        def git(_proyecto, *args):
            consultas.append(args)
            raise ValueError("sin main local")

        env = self._env_con(git)
        self.assertEqual(consultas, [("merge-base", "refs/remotes/origin/main", HEAD),
                                     ("merge-base", f"{HEAD}^2", HEAD)])
        self.assertEqual(env, {"GATE_BASE": BASE_PEDIDO, "GATE_HEAD": HEAD})


if __name__ == "__main__":
    unittest.main()
