"""FRONTERA-SIN-CHOQUES · los registros se fusionan como conjuntos, no como texto.

Casos 1 a 10 del criterio. Los casos 1, 3, 4, 5 y 7 son rojos sin el fix.
El git de los casos de integración vive en las fixtures, nunca en el cuerpo.
"""
from __future__ import annotations

import ast
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))

import tests  # noqa: F401, E402 -- aísla la gestión de la máquina
import worktree_fixture  # noqa: E402
from dw_fixture import DevWorktreeFixture  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CAB = ("# FRONTERA-UNICA: fixture recortada (24 filas) del conflicto real.\n"
       "# Una entrada por línea; la cabecera se compara intacta.\n")
FILAS = [f"T3 scripts/tests/x/f{i:02d}.py::T.f{i}  # TESTS-TRINQUETE"
         for i in range(24)]
PUENTE = HERE.parent / "relay.py"  # entrada única: el driver ya no apunta a cli/


def _txt(lineas, cab=CAB):
    return cab + "".join(linea + "\n" for linea in lineas)


def _mover(linea, destino):
    return linea.replace("scripts/tests/x/", destino)


def _patrones():
    """Tres patrones medidos en los 12 conflictos: borrado/renombre, borrado/borrado, renombre/renombre."""
    base = list(FILAS)

    borrado = [x for i, x in enumerate(base) if i not in (10, 11, 12)]
    renombradas = [_mover(base[i], "scripts/tests/movido/") for i in (10, 11, 12)]
    esperado_borrado = base[:10] + renombradas + base[13:]

    b2 = [x for i, x in enumerate(base) if i not in (8, 9, 10)]
    c2 = [x for i, x in enumerate(base) if i not in (9, 10, 11)]
    esperado_borrado2 = [x for i, x in enumerate(base) if i not in (8, 9, 10, 11)]

    b3 = [_mover(x, "scripts/tests/nuestro/") if i in (12, 13) else x
          for i, x in enumerate(base)]
    c3 = [_mover(x, "scripts/tests/ajeno/") if i in (11, 12) else x
          for i, x in enumerate(base)]
    expected3 = (base[:11] + [_mover(base[11], "scripts/tests/ajeno/"),
                             _mover(base[12], "scripts/tests/ajeno/")]
                 + [_mover(base[12], "scripts/tests/nuestro/"),
                    _mover(base[13], "scripts/tests/nuestro/")] + base[14:])
    return (
        (_txt(base), _txt(borrado), _txt(esperado_borrado), _txt(esperado_borrado)),
        (_txt(base), _txt(b2), _txt(c2), _txt(esperado_borrado2)),
        (_txt(base), _txt(b3), _txt(c3), _txt(expected3)),
    )


def _nucleo():
    from core import receipt_contract
    return receipt_contract


def ejecutar_git(repo, *args):
    proc = subprocess.run(["git", "-C", str(repo), *args],
                          capture_output=True, text=True)
    if proc.returncode:
        raise AssertionError(f"git {' '.join(args)}: {proc.stderr.strip()}")
    return proc.stdout.strip()


def _config_valor(repo, clave):
    """Lee config sin exigir que exista (git devuelve 1 si no está)."""
    proc = subprocess.run(["git", "-C", str(repo), "config", "--get", clave],
                          capture_output=True, text=True)
    return proc.stdout.strip()


def llamar(orden):
    """Proceso del fixture: los tests no nombran `subprocess` (regla T1)."""
    return subprocess.run(orden, capture_output=True, text=True)


class PuraTest(unittest.TestCase):
    """Criterios 1, 2 y 9: la función no conoce el formato ni importa capas."""

    def test_1_replica_de_la_historia(self):
        nucleo = _nucleo()
        for i, (base, ours, theirs, esperado) in enumerate(_patrones(), 1):
            with self.subTest(patron=i):
                texto, ok = nucleo.fusionar_registro(base, ours, theirs)
                self.assertTrue(ok)
                self.assertEqual(texto, esperado)
                self.assertEqual(set(texto.splitlines()), set(esperado.splitlines()))

    @integracion
    @lento("proceso real: el driver de git se invoca por subprocess")
    def test_2_cae_a_texto_cuando_debe(self):
        nucleo = _nucleo()
        base = _patrones()[0][0]
        cabeceras = base.replace("# FRONTERA-UNICA", "# OTRA", 1)
        otras = base.replace("# FRONTERA-UNICA", "# DISTINTA", 1)
        self.assertEqual(nucleo.fusionar_registro(base, cabeceras, otras)[1], False)
        dos_ours = base.replace("  # TESTS-TRINQUETE", "  # MOTIVO-A", 1)
        dos_theirs = base.replace("  # TESTS-TRINQUETE", "  # MOTIVO-B", 1)
        self.assertEqual(nucleo.fusionar_registro(base, dos_ours, dos_theirs)[1], False)
        self.assertEqual(nucleo.fusionar_registro(base, base, b"\xff\xfe")[1], False)

        # El driver deja marcadores y devuelve 1 cuando la función no decide.
        with tempfile.TemporaryDirectory() as tmp:
            ruta = Path(tmp)
            (ruta / "O").write_bytes(base.encode())
            (ruta / "A").write_bytes(cabeceras.encode())
            (ruta / "B").write_bytes(otras.encode())
            proc = llamar([sys.executable, str(PUENTE), "fusionar-registro",
                           str(ruta / "O"), str(ruta / "A"),
                           str(ruta / "B"), str(ruta / "registro")])
            self.assertEqual(proc.returncode, 1, proc.stderr)
            self.assertIn("<<<<<<<", (ruta / "A").read_text())

    def test_9_agnostica_por_ast(self):
        ruta = Path(_nucleo().__file__).resolve()
        arbol = ast.parse(ruta.read_text(encoding="utf-8"))
        prohibidas = ("gate", "capas", "frontera")
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.ImportFrom):
                self.assertFalse((nodo.module or "").split(".")[0] in prohibidas,
                                 ast.unparse(nodo))
            if isinstance(nodo, ast.Import):
                for alias in nodo.names:
                    self.assertFalse(alias.name.split(".")[0] in prohibidas,
                                     ast.unparse(nodo))
        fuente = ruta.read_text(encoding="utf-8")
        self.assertIn("def registros_por_linea(", fuente)
        self.assertIn("rutas = sorted(registros_por_linea(project))", fuente)


class RepoBase(unittest.TestCase):
    """Repo temporal con dos ramas: borrado contiguo contra renombre contiguo."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.project = Path(self.tmp.name) / "repo"
        self.project.mkdir()
        ejecutar_git(self.project, "init", "-q", "-b", "main")
        ejecutar_git(self.project, "config", "user.name", "Fixture")
        ejecutar_git(self.project, "config", "user.email", "fixture@example.test")
        (self.project / ".agent-relay").mkdir()
        self.base, self.ours, self.theirs, self.esperado = _patrones()[0]
        self._config('registros_por_linea = ["scripts/frontera.txt"]\n')
        self._escribir(self.base)
        ejecutar_git(self.project, "add", "-A")
        ejecutar_git(self.project, "commit", "-qm", "registros base")
        self.main = ejecutar_git(self.project, "rev-parse", "HEAD")
        ejecutar_git(self.project, "switch", "-qc", "pr")
        self._escribir(self.ours)
        ejecutar_git(self.project, "add", "-A")
        ejecutar_git(self.project, "commit", "-qm", "borra filas contiguas")
        self.head = ejecutar_git(self.project, "rev-parse", "HEAD")
        ejecutar_git(self.project, "switch", "-q", "main")
        self._escribir(self.theirs)
        ejecutar_git(self.project, "add", "-A")
        ejecutar_git(self.project, "commit", "-qm", "renombra las mismas filas")
        self.main = ejecutar_git(self.project, "rev-parse", "HEAD")

    def _config(self, texto):
        (self.project / ".agent-relay" / "proyecto.toml").write_text(
            texto, encoding="utf-8")

    def _escribir(self, texto):
        destino = self.project / "scripts" / "frontera.txt"
        destino.parent.mkdir(parents=True, exist_ok=True)
        destino.write_text(texto, encoding="utf-8")


@integracion
@lento("git real: repos temporales con dos ramas y merge-tree del driver")
class DriverTest(RepoBase):
    """Criterios 3, 5 y 8."""

    def test_3_fila_merge_fusion_sin_choque(self):
        nucleo = _nucleo()
        from gate import merge_row as fila_merge
        nucleo.asegurar_driver_registros(str(self.project))
        fusion = fila_merge.fusion(str(self.project), self.main, self.head, 1, {})
        texto = ejecutar_git(self.project, "show", f"{fusion}:scripts/frontera.txt")
        self.assertEqual(set(texto.splitlines()), set(self.esperado.splitlines()))
        self.assertEqual(len(fusion), 40)

    def test_5_sin_la_clave_igual_que_hoy(self):
        from gate import merge_row as fila_merge
        self._config('gate = "true"\n')
        nucleo = _nucleo()
        nucleo.asegurar_driver_registros(str(self.project))
        comun = Path(ejecutar_git(self.project, "rev-parse", "--path-format=absolute",
                          "--git-common-dir"))
        atributos = comun / "info" / "attributes"
        texto = atributos.read_text() if atributos.is_file() else ""
        self.assertNotIn(nucleo.INICIO, texto)
        config = _config_valor(self.project, nucleo.CLAVE_CONFIG)
        self.assertEqual(config, "")
        with self.assertRaises(fila_merge.Conflicto):
            fila_merge.fusion(str(self.project), self.main, self.head, 1, {})

    def test_8_idempotente_y_acotado(self):
        nucleo = _nucleo()
        comun = Path(ejecutar_git(self.project, "rev-parse", "--path-format=absolute",
                          "--git-common-dir"))
        atributos = comun / "info" / "attributes"
        atributos.parent.mkdir(parents=True, exist_ok=True)
        atributos.write_text("otro.txt merge=ajeno\n", encoding="utf-8")
        nucleo.asegurar_driver_registros(str(self.project))
        una = atributos.read_bytes()
        config1 = _config_valor(self.project, nucleo.CLAVE_CONFIG)
        nucleo.asegurar_driver_registros(str(self.project))
        self.assertEqual(atributos.read_bytes(), una)
        self.assertEqual(_config_valor(self.project, nucleo.CLAVE_CONFIG), config1)
        self.assertIn("otro.txt merge=ajeno\n", una.decode())
        self.assertIn("scripts/frontera.txt merge=agent-relay-registro", una.decode())
        self.assertNotIn(str(self.project), config1)
        self.assertIn(str(PUENTE.parent), config1)


class CandadoTest(unittest.TestCase):
    """Criterios 6, 7 y 10."""

    @integracion
    @lento("git real: repo temporal con worktree para `pr_boundary._frontera_en`")
    def test_6_el_driver_no_se_salta_el_candado(self):
        nucleo = _nucleo()
        from gate import merge_row as fila_merge
        from gate import boundary
        from worktree import pr_boundary
        base, _, theirs, _ = _patrones()[0]
        nueva = "T3 scripts/tests/x/nueva.py::T.nueva  # NUEVA"
        head = theirs.replace(CAB, CAB + nueva + "\n", 1)
        # Repo propio: la fila nueva va en el lado que se integra.
        with tempfile.TemporaryDirectory() as tmp:
            proyecto = Path(tmp) / "repo"
            proyecto.mkdir()
            ejecutar_git(proyecto, "init", "-q", "-b", "main")
            ejecutar_git(proyecto, "config", "user.name", "Fixture")
            ejecutar_git(proyecto, "config", "user.email", "fixture@example.test")
            (proyecto / ".agent-relay").mkdir()
            (proyecto / ".agent-relay" / "proyecto.toml").write_text(
                'registros_por_linea = ["scripts/frontera.txt"]\n', encoding="utf-8")
            regla = Path(boundary.__file__).read_bytes()
            for texto, mensaje in ((base, "base"), (head, "head")):
                destino = proyecto / "scripts"
                (destino / "gate").mkdir(parents=True, exist_ok=True)
                (destino / "frontera.txt").write_text(texto, encoding="utf-8")
                (destino / "gate" / "boundary.py").write_bytes(regla)
                ejecutar_git(proyecto, "add", "-A")
                ejecutar_git(proyecto, "commit", "-qm", mensaje)
                if mensaje == "base":
                    base_sha = ejecutar_git(proyecto, "rev-parse", "HEAD")
                    ejecutar_git(proyecto, "switch", "-qc", "pr")
                else:
                    head_sha = ejecutar_git(proyecto, "rev-parse", "HEAD")
            nucleo.asegurar_driver_registros(str(proyecto))
            fusion = fila_merge.fusion(str(proyecto), base_sha, head_sha, 1, {})
            texto, _violaciones, _deuda, crece = pr_boundary._frontera_en(
                str(proyecto), fusion, base_sha)
            self.assertIn(nueva, texto)
            self.assertTrue(any("entrada nueva T3 scripts/tests/x/nueva.py" in x
                                for x in crece), crece)

    def test_7_r5_duplicado_rojo(self):
        from gate import boundary
        with self.assertRaisesRegex(ValueError, "dos topes para R5 a.py"):
            boundary.parse_deuda("R5 a.py:950  # UNO\nR5 a.py:940  # DOS\n")
        real = (HERE.parent / "frontera.txt").read_text(encoding="utf-8")
        self.assertTrue(boundary.parse_deuda(real))

    def test_10_casos_rojos_declarados(self):
        fuente = Path(__file__).read_text(encoding="utf-8")
        for numero in (1, 3, 4, 5, 7):
            self.assertIn(f"def test_{numero}_", fuente)


@integracion
@lento("git real del fixture: worktree enlazado, entrega y reubicar")
class ReubicarTest(DevWorktreeFixture, unittest.TestCase):
    """Criterio 4: `reubicar` no pide --continuar con el driver ya instalado."""

    def ejecutar(self, *args):
        """Puente al git del fixture, con nombre propio (regla T1)."""
        return self.git(*args)

    def test_4_reubicar_no_choca(self):
        from worktree import close as dw_cierre; from worktree import state as dw_nucleo
        base, ours, theirs, esperado = _patrones()[0]
        (self.project / "scripts").mkdir(exist_ok=True)
        (self.project / ".agent-relay").mkdir(exist_ok=True)
        (self.project / "scripts" / "frontera.txt").write_text(base, encoding="utf-8")
        (self.project / ".agent-relay" / "proyecto.toml").write_text(
            'registros_por_linea = ["scripts/frontera.txt"]\n', encoding="utf-8")
        self.ejecutar("add", "-A")
        self.ejecutar("commit", "-qm", "registros base")
        self.ejecutar("push", "-q", "origin", "main")

        a = self.launch("T-1--PM-test--001")
        b = self.launch("T-2--PM-test--002")
        sha_a = self.commit_archivo(a, "scripts/frontera.txt", theirs)
        sha_b = self.commit_archivo(b, "scripts/frontera.txt", ours)
        # Recibo de entrega directo: las filas son deuda sintética sin código
        # que las justifique, así que `deliver` las marcaría muertas aquí.
        for entry, sha in ((a, sha_a), (b, sha_b)):
            recibo = self.root / ".lanzar" / f"{entry['id']}.delivery"
            recibo.write_text(json.dumps(dict(entry, status="delivered", commit=sha)),
                              encoding="utf-8")
        self.integrate(a)

        try:
            data = dw_cierre.rebase(str(self.root), b["id"], str(self.database))
        except ValueError as exc:
            self.fail(f"reubicar chocó sin el driver de registros que agrega el PR "
                      f"(fusionar_registro/asegurar_driver_registros): {exc}")
        self.assertNotIn("reubicando", data)
        self.assertEqual(self.rev("HEAD", entry=b), data["commit"])
        texto = (Path(b["directory"]) / "scripts" / "frontera.txt").read_text()
        self.assertEqual(set(texto.splitlines()), set(esperado.splitlines()))
        self.assertNotIn("reubicando", json.loads(
            dw_nucleo.receipt(str(self.root), b["id"]).read_text()))


if __name__ == "__main__":
    unittest.main()
