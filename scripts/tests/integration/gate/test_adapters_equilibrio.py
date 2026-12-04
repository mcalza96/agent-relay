"""ADAPTERS-EQUILIBRIO: ninguna PR deja a un adapter atrás ni esconde política.

Todo unitario, sin binarios ni red: la lista permitida y la tabla de primitivas
se leen de la fuente del puerto, nunca de una copia en este test. Cubre los
tres puntos del ticket: superficie pública, D-41 sobre firmas de primitivas y
rechazo temprano en registrar-pr antes del gate.
"""
import ast
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from contextlib import ExitStack
from pathlib import Path
from unittest.mock import patch

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../../.."))
SCRIPTS = os.path.join(ROOT, "scripts")
ADAPTERS = os.path.join(ROOT, "adapters")
import gate.boundary as frontera  # noqa: E402
import harness  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import register as registrar  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _fuente(relativo):
    with open(os.path.join(ROOT, relativo), encoding="utf-8") as f:
        return f.read()


def _arbol(relativo):
    return ast.parse(_fuente(relativo))


def _nombres_primitivas(fuente):
    """Nombres leídos de `PRIMITIVAS` en la fuente del puerto (sin copia)."""
    arbol = ast.parse(fuente)
    nombres = set()
    for nodo in arbol.body:
        if not (isinstance(nodo, ast.Assign) and len(nodo.targets) == 1
                and isinstance(nodo.targets[0], ast.Name)
                and nodo.targets[0].id == "PRIMITIVAS"
                and isinstance(nodo.value, ast.Dict)):
            continue
        for valor in nodo.value.values:
            if isinstance(valor, (ast.Tuple, ast.List)):
                nombres |= {f.split("(", 1)[0]
                            for f in (harness._literal(e) for e in valor.elts) if f}
    return nombres


def _permitidas(fuente_puerto):
    """Superficie permitida: la del puerto, sus primitivas y los enganches."""
    publicas = {n.name for n in ast.walk(ast.parse(fuente_puerto))
                if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                and not n.name.startswith("_")}
    return publicas | _nombres_primitivas(fuente_puerto) | {"crear", "run", "main"}


def _publicas_modulo(arbol):
    return {n.name for n in arbol.body
            if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
            and not n.name.startswith("_")}


def _deuda_r4():
    deuda = frontera.parse_deuda(_fuente("scripts/frontera.txt"))
    return {(ruta, detalle) for (regla, ruta, detalle) in deuda if regla == "R4"}


class TablaPrimitivasTest(unittest.TestCase):
    """La tabla es la única fuente de primitivas y no diverge del contrato."""

    def test_primitivas_cubre_todas_las_capacidades(self):
        self.assertEqual(set(harness.PRIMITIVAS), set(harness.CONOCIDAS))

    def test_firmas_bien_formadas_y_sin_duplicados(self):
        vistas = []
        for capacidad, firmas in harness.PRIMITIVAS.items():
            for firma in firmas:
                self.assertRegex(firma, r"^[a-z][a-z0-9_]*\([^)]*\)$")
                nombre = firma.split("(", 1)[0]
                self.assertEqual(harness._PRIMITIVA_CAPACIDAD.get(nombre), capacidad)
                vistas.append(nombre)
        self.assertEqual(len(vistas), len(set(vistas)), "primitiva declarada dos veces")

    def test_vista_inversa_no_diverge(self):
        esperada = {f.split("(", 1)[0]: cap
                    for cap, firmas in harness.PRIMITIVAS.items() for f in firmas}
        self.assertEqual(harness._PRIMITIVA_CAPACIDAD, esperada)

    def test_se_lee_de_la_fuente_del_puerto(self):
        fuente = _fuente("scripts/harness.py")
        leidas = _nombres_primitivas(fuente)
        self.assertTrue(leidas)
        self.assertEqual(leidas, {f.split("(", 1)[0]
                                  for firmas in harness.PRIMITIVAS.values() for f in firmas})


class SuperficieAdapterTest(unittest.TestCase):
    """Punto 1: el adapter solo ejecuta; la política no se esconde ahí."""

    def test_adapters_no_exponen_politica_nueva(self):
        permitidas = _permitidas(_fuente("scripts/harness.py"))
        deuda = _deuda_r4()
        for nombre in sorted(os.listdir(ADAPTERS)):
            carpeta = os.path.join(ADAPTERS, nombre)
            if not os.path.isdir(carpeta):
                continue
            for archivo in sorted(os.listdir(carpeta)):
                if not archivo.endswith(".py"):
                    continue
                relativo = f"adapters/{nombre}/{archivo}"
                publicas = _publicas_modulo(_arbol(relativo))
                declaradas = {det for (ruta, det) in deuda if ruta == relativo}
                extras = publicas - permitidas - declaradas
                self.assertEqual(extras, set(), f"{relativo} expone {sorted(extras)}")

    def test_funcion_publica_nueva_rechaza(self):
        permitidas = _permitidas(_fuente("scripts/harness.py"))
        arbol = ast.parse("def politica_nueva(): pass\n"
                          "def crear(): pass\n")
        self.assertEqual(_publicas_modulo(arbol) - permitidas - set(), {"politica_nueva"})


_PUERTO = '''
BASICA = "basica"
HISTORIAL = "historial"
CONOCIDAS = frozenset({BASICA, HISTORIAL})
PRIMITIVAS = {
    BASICA: ("estado(sid)",),
    HISTORIAL: ("ultimo_turno(sid)",),
}
'''


def _puerto_base():
    return _PUERTO


def _puerto_head(basica="estado(sid)", historial="ultimo_turno(sid)"):
    return f'''
BASICA = "basica"
HISTORIAL = "historial"
CONOCIDAS = frozenset({{BASICA, HISTORIAL}})
PRIMITIVAS = {{
    BASICA: ("{basica}",),
    HISTORIAL: ("{historial}",),
}}
'''


def _adapter(pendientes=(), no_soporta=()):
    items = ", ".join(f"puerto.{cap}: 'T-{cap}'" for cap in pendientes)
    sobre = "\n".join(
        f'MATRIZ[puerto.{cap}] = {{"estado": "no-soporta", "motivo": "sin cliente persistente"}}'
        for cap in no_soporta)
    return (f'import harness as puerto\n'
            f'MATRIZ = puerto.matriz({{{items}}}, "evidencia-test-real")\n{sobre}\n')


def _repo_con_renombrado(repo):
    """Repo git temporal con dos adapters iguales y un `git mv`; devuelve (base, head)."""
    def git(*args):
        return subprocess.run(["git", "-C", repo, *args], check=True,
                              capture_output=True, text=True).stdout.strip()

    git("init", "-q")
    git("config", "user.email", "d41@prueba.local")
    git("config", "user.name", "D41")
    os.makedirs(os.path.join(repo, "scripts"))
    shutil.copyfile(os.path.join(SCRIPTS, "harness.py"),
                    os.path.join(repo, "scripts", "harness.py"))
    for nombre in ("falso", "claude"):
        os.makedirs(os.path.join(repo, "adapters", nombre))
        with open(os.path.join(repo, "adapters", nombre, "harness.py"),
                  "w", encoding="utf-8") as f:
            f.write(_adapter(pendientes=("HISTORIAL",)))
    git("add", "-A")
    git("commit", "-qm", "base")
    base = git("rev-parse", "HEAD")
    git("mv", "adapters/falso", "adapters/ficticio")
    git("commit", "-qam", "renombrado puro")
    return base, git("rev-parse", "HEAD")


def _repo_con_puerto_en_paquete(repo):
    """Repo con el cuerpo del puerto en `scripts/harness/` y puente en la raíz (M-1530)."""
    def git(*args):
        return subprocess.run(["git", "-C", repo, *args], check=True,
                              capture_output=True, text=True).stdout.strip()

    git("init", "-q")
    git("config", "user.email", "d41@prueba.local")
    git("config", "user.name", "D41")
    os.makedirs(os.path.join(repo, "scripts"))
    cuerpo = _fuente("scripts/harness.py")
    with open(os.path.join(repo, "scripts", "harness.py"), "w", encoding="utf-8") as f:
        f.write(cuerpo)
    for nombre in ("claude", "falso"):
        os.makedirs(os.path.join(repo, "adapters", nombre))
        with open(os.path.join(repo, "adapters", nombre, "harness.py"),
                  "w", encoding="utf-8") as f:
            f.write(_adapter(pendientes=("HISTORIAL",)))
    git("add", "-A")
    git("commit", "-qm", "base: puerto plano")
    base = git("rev-parse", "HEAD")
    os.makedirs(os.path.join(repo, "scripts", "harness"))
    with open(os.path.join(repo, "scripts", "harness", "__init__.py"),
              "w", encoding="utf-8") as f:
        f.write(cuerpo)
    with open(os.path.join(repo, "scripts", "harness.py"), "w", encoding="utf-8") as f:
        f.write("from core.bridge import alias; alias(__name__)\n")
    git("add", "-A")
    git("commit", "-qm", "puerto en paquete")
    return base, git("rev-parse", "HEAD")


class EquilibrioD41Test(unittest.TestCase):
    """Punto 2: primitiva cambiada implica capacidad modificada (D-41)."""

    def test_primitiva_agregada_rechaza_y_nombra_adapters(self):
        head = _puerto_head(historial="ultimo_turno(sid), nueva_lectura(sid)")
        adapters = {
            "claude": _adapter(pendientes=("HISTORIAL",)),
            "codex": _adapter(pendientes=("HISTORIAL",)),
            "opencode": _adapter(),
            "falso": _adapter(),
        }
        with self.assertRaises(ValueError) as ctx:
            harness.exigir_capacidades_nuevas(_puerto_base(), head, adapters)
        mensaje = str(ctx.exception)
        self.assertIn("claude", mensaje)
        self.assertIn("codex", mensaje)
        self.assertIn("historial", mensaje)
        self.assertNotIn("opencode", mensaje)
        self.assertNotIn("falso", mensaje)

    def test_primitiva_agregada_completa_pasa(self):
        head = _puerto_head(historial="ultimo_turno(sid), nueva_lectura(sid)")
        adapters = {
            "claude": _adapter(no_soporta=("HISTORIAL",)),
            "codex": _adapter(no_soporta=("HISTORIAL",)),
            "opencode": _adapter(),
            "falso": _adapter(),
        }
        self.assertIsNone(harness.exigir_capacidades_nuevas(
            _puerto_base(), head, adapters))

    def test_firma_cambiada_modifica_capacidad(self):
        head = _puerto_head(basica="estado(sid, completo=False)")
        adapters = {"claude": _adapter(pendientes=("BASICA",)),
                    "falso": _adapter()}
        with self.assertRaisesRegex(ValueError, "claude.*basica"):
            harness.exigir_capacidades_nuevas(_puerto_base(), head, adapters)

    def test_primitiva_quitada_modifica_capacidad(self):
        head = '''
BASICA = "basica"
HISTORIAL = "historial"
CONOCIDAS = frozenset({BASICA, HISTORIAL})
PRIMITIVAS = {
    BASICA: ("estado(sid)",),
    HISTORIAL: (),
}
'''
        adapters = {"codex": _adapter(pendientes=("HISTORIAL",)),
                    "falso": _adapter()}
        with self.assertRaisesRegex(ValueError, "codex.*historial"):
            harness.exigir_capacidades_nuevas(_puerto_base(), head, adapters)

    def test_introduccion_de_la_tabla_no_marca_todo_como_modificado(self):
        base = '''
BASICA = "basica"
HISTORIAL = "historial"
CONOCIDAS = frozenset({BASICA, HISTORIAL})
_PRIMITIVA_CAPACIDAD = {"estado": BASICA, "ultimo_turno": HISTORIAL}
'''
        adapters = {"claude": _adapter(pendientes=("BASICA",)),
                    "falso": _adapter()}
        self.assertIsNone(harness.exigir_capacidades_nuevas(
            base, _puerto_base(), adapters, dict(adapters)))

    @integracion
    @lento("repo git temporal: el chokepoint detecta el rename con git diff -M")
    def test_renombrado_puro_por_git_no_exige(self):
        # D41 candado 1, e2e: la vía de `cierre.py` debe detectar el rename
        # con `git diff -M`, no tratar `ficticio` como adapter nuevo.
        with tempfile.TemporaryDirectory() as repo:
            base, head = _repo_con_renombrado(repo)
            self.assertIsNone(dw_cierre._exigir_capacidades_harness(repo, base, head))

    def test_pr_atrasada_se_compara_contra_su_merge_base(self):
        # DEV-CLAUDE-SID: main ya promovió GUARD de claude; una PR anterior no lo «modifica».
        leidos = []
        def git(project, *args):
            return "mb" if args[0] == "merge-base" else ""
        def fuente(_git, _project, ref):
            leidos.append(ref)
            raise ValueError("sin puerto")
        with patch.object(dw_cierre, "git", git), patch.object(dw_cierre._contrato, "fuente_puerto", fuente):
            dw_cierre._exigir_capacidades_harness("/repo", "main", "pr")
        self.assertEqual(leidos, ["mb"])

    @integracion
    @lento("repo git temporal: el puerto migra a scripts/harness/ sin marcar capacidades modificadas")
    def test_puerto_en_paquete_no_marca_todo_como_modificado(self):
        # M-1530: la compuerta D-41 lee el cuerpo por la primitiva única; si
        # lee la raíz plana (ahora puente) ve todo como modificado y frena.
        with tempfile.TemporaryDirectory() as repo:
            base, head = _repo_con_puerto_en_paquete(repo)
            try:
                resultado = dw_cierre._exigir_capacidades_harness(repo, base, head)
            except ValueError as exc:
                # R6: sobre la base la compuerta levanta; self.fail registra
                # FAILURE (no ERROR), que es el rojo que exige el gate.
                self.fail(str(exc))
            self.assertIsNone(resultado)


class RegistroAntesDelGateTest(unittest.TestCase):
    """Punto 3: registrar-pr corre la misma compuerta antes del gate."""

    @staticmethod
    def _llamadas(func):
        out = []
        for nodo in ast.walk(func):
            if not isinstance(nodo, ast.Call):
                continue
            f = nodo.func
            if isinstance(f, ast.Attribute):
                nombre = f"{getattr(f.value, 'id', '')}.{f.attr}"
            else:
                nombre = getattr(f, "id", "")
            out.append((nodo.lineno, nombre))
        return sorted(out)

    def test_comprobacion_va_antes_del_gate(self):
        arbol = _arbol("scripts/worktree/register.py")
        register = next(n for n in arbol.body
                        if isinstance(n, ast.FunctionDef) and n.name == "register_pr")
        llamadas = self._llamadas(register)
        check = [ln for ln, nombre in llamadas
                 if nombre == "_exigir_capacidades_harness"]
        registra = [ln for ln, nombre in llamadas if nombre == "completar"]
        self.assertTrue(check, "register_pr no llama a la comprobación D-41")
        self.assertTrue(registra, "register_pr no completa el registro")
        self.assertLess(check[0], registra[0], "la comprobación debe ir antes de registrar")

    def test_ambas_vias_usan_la_misma_compuerta(self):
        """Candado de conducta: las dos vías ejecutan la misma compuerta."""
        class Parada(Exception):
            pass

        vistos = []

        def compuerta(project, base, head):
            vistos.append((project, base, head))
            raise Parada

        def git_falso(project, *args):
            if args[:1] == ("config",):
                return "https://github.com/owner/name.git"
            return "base" if args[:1] == ("rev-parse",) else ""

        with tempfile.TemporaryDirectory() as root:
            recibo = Path(root) / "receipt.json"
            recibo.write_text("{}", encoding="utf-8")
            with ExitStack() as pila:
                pila.enter_context(patch.object(
                    dw_cierre, "_exigir_capacidades_harness", side_effect=compuerta))
                pila.enter_context(patch.object(
                    registrar, "_entry", return_value={"project": root}))
                pila.enter_context(patch.object(registrar, "receipt", return_value=recibo))
                pila.enter_context(patch("worktree.batch.exigir_listo"))
                pila.enter_context(patch.object(registrar, "_pedidos_de_pr", return_value=[]))
                pila.enter_context(patch("worktree.open_pr.exigir_unica"))
                pila.enter_context(patch("worktree.pr_watch.pulls", return_value=({}, {})))
                pila.enter_context(patch.object(
                    registrar, "_pr_registration", return_value={"pr_head": "head"}))
                pila.enter_context(patch.object(registrar, "_traer_revision"))
                pila.enter_context(patch.object(
                    registrar, "_cambia_matriz_harness", return_value=True))
                pila.enter_context(patch.object(registrar, "_rechazo_congela", return_value=None))
                pila.enter_context(patch.object(registrar, "git", side_effect=git_falso))
                with self.assertRaises(Parada):
                    registrar.register_pr(root, "PID", 1, "sha")
            with patch.object(dw_cierre, "_exigir_capacidades_harness", side_effect=compuerta):
                with self.assertRaises(Parada):
                    dw_cierre._exigir_capacidades_harness(root, "base", "head")
        self.assertEqual(vistos, [(root, "base", "head"), (root, "base", "head")])


if __name__ == "__main__":
    unittest.main()
