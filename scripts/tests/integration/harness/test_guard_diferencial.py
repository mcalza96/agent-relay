"""Candado diferencial del guard de texto: lo que origin/main bloquea, el árbol también bloquea.

Los comandos viven en `casos_guard.json`, junto a este test. El guard de referencia se extrae
con `git show <ref>:adapters/lib/shell_guard.js` a un directorio temporal (con su hermano
`gestion.js` y un `package.json` que lo declara ESM); el candidato es el `shell_guard.js` del
árbol actual. Un caso que main bloquea y el candidato no, rompe el test. Un caso que main no
bloquea y el candidato sí, se acepta como mejora.

`GUARD_DIFERENCIAL_CANDIDATO=<ref|ruta>` permite correr el rojo sin el fix (por ejemplo sobre
`1afebcc1`) y `GUARD_DIFERENCIAL_REF=<ref>` apuntar la referencia. Sin la referencia disponible
el test se omite con el motivo explícito; nunca pasa en silencio.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

# r2: el descubrimiento por ruta mete `scripts/tests/integration` en sys.path y
# deja los paquetes de tests `core`/`dist`/`harness` en sys.modules, tapando los
# de produccion. La cabecera ya no toca sys.path ni sys.modules a nivel de
# modulo: un helper quita SOLO esos dobles y carga `worktree_fixture` por ruta
# (su cabecera pone `scripts/tests` y `scripts` en el path, igual que bajo
# `discover -s scripts/tests`).
import importlib.util


def _preparar_imports():
    for _nombre in ("core", "dist", "harness"):
        _mod = sys.modules.get(_nombre)
        _archivo = getattr(_mod, "__file__", "") or ""
        if "/tests/integration/" in _archivo.replace(os.sep, "/"):
            sys.modules.pop(_nombre, None)
    for _ruta in list(sys.path):
        _norm = _ruta.replace(os.sep, "/")
        if "/tests/integration" in _norm or "/tests/unit" in _norm:
            sys.path.remove(_ruta)
    if "worktree_fixture" in sys.modules:
        return
    _raiz = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    _spec = importlib.util.spec_from_file_location(
        "worktree_fixture", os.path.join(_raiz, "worktree_fixture.py"))
    _modulo = importlib.util.module_from_spec(_spec)
    sys.modules["worktree_fixture"] = _modulo
    _spec.loader.exec_module(_modulo)


_preparar_imports()

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

RAIZ = Path(__file__).resolve().parents[4]
TABLA = Path(__file__).resolve().parents[2] / "casos_guard.json"
REF = os.environ.get("GUARD_DIFERENCIAL_REF") or "origin/main"
CANDIDATO = os.environ.get("GUARD_DIFERENCIAL_CANDIDATO") or ""

EVALUAR = """
import { pathToFileURL } from "node:url";
const [refPath, candPath, casosJSON] = process.argv.slice(1);
const ref = await import(pathToFileURL(refPath).href);
const cand = await import(pathToFileURL(candPath).href);
const casos = JSON.parse(casosJSON);
const evaluar = (g) => casos.map((c) => Boolean(g.isSkillInstaladaDestructiva(c.comando, c.workdir)));
console.log(JSON.stringify({ ref: evaluar(ref), cand: evaluar(cand) }));
"""


def _casos():
    tabla = json.loads(TABLA.read_text(encoding="utf-8"))
    skill = tabla["skill"]
    return [{"id": c["id"], "origen": c["origen"],
             "comando": c["comando"].replace("{skill}", skill),
             "workdir": c["workdir"].replace("{skill}", skill)}
            for c in tabla["casos"]]


def _extraer(ref, destino):
    """Extrae los módulos de `adapters/lib` de un ref de git; devuelve la ruta del guard.

    Se copian todos los `.js` de la carpeta, no una lista fija: el guard importa
    módulos hermanos (`reglas_shell.js` importa `relay.js` desde GUARD-COMUN-HARNESS)
    y una lista fija dejaba la referencia sin uno (ERR_MODULE_NOT_FOUND).
    """
    Path(destino).mkdir(parents=True, exist_ok=True)
    Path(destino, "package.json").write_text('{"type":"module"}\n', encoding="utf-8")
    listado = subprocess.run(["git", "ls-tree", "--name-only", f"{ref}:adapters/lib"],
                             cwd=RAIZ, capture_output=True, text=True, timeout=30)
    if listado.returncode != 0:
        raise RuntimeError(f"no se pudo listar adapters/lib de {ref}: {listado.stderr.strip()}")
    nombres = [n for n in listado.stdout.split() if n.endswith(".js")]
    if "shell_guard.js" not in nombres:
        raise RuntimeError(f"{ref} no tiene adapters/lib/shell_guard.js")
    for nombre in nombres:
        salida = subprocess.run(["git", "show", f"{ref}:adapters/lib/{nombre}"],
                                cwd=RAIZ, capture_output=True, text=True, timeout=30)
        if salida.returncode != 0:
            raise RuntimeError(f"no se pudo extraer {nombre} de {ref}: {salida.stderr.strip()}")
        Path(destino, nombre).write_text(salida.stdout, encoding="utf-8")
    return str(Path(destino, "shell_guard.js"))


def _corre(cmd, timeout, env=None, entrada=None):
    """Proceso real del fixture, lanzado fuera del cuerpo del test (T1)."""
    return subprocess.run(cmd, input=entrada, env=env, cwd=RAIZ,
                          capture_output=True, text=True, timeout=timeout)


@integracion
@lento('git show y node reales: diferencial del guard contra origin/main')
class GuardDiferencialTest(unittest.TestCase):
    """Un cambio al guard no puede aflojar lo que main ya bloquea."""

    def test_regresiones_contra_main(self):
        casos = _casos()
        self.assertTrue(casos, "la tabla casos_guard.json está vacía: el diferencial no probaría nada")
        por_id = {c["id"]: c for c in casos}
        self.assertEqual(len(por_id), len(casos), "ids repetidos en casos_guard.json")
        for requerido in ("R1-01", "R2-01"):
            self.assertIn(requerido, por_id, f"falta el caso de devolución {requerido} en la tabla")

        disponible = _corre(["git", "rev-parse", "--verify", "--quiet", REF + "^{commit}"], 30)
        if disponible.returncode != 0:
            self.skipTest(f"{REF} no disponible en este repo: sin referencia no hay comparación; "
                          "el test diferencial no pasa en silencio")

        with tempfile.TemporaryDirectory(prefix="guard-diferencial-") as temporal:
            try:
                ref_js = _extraer(REF, os.path.join(temporal, "ref"))
            except RuntimeError as exc:
                self.skipTest(f"{REF} no disponible: {exc}")
            if CANDIDATO:
                ruta = Path(CANDIDATO)
                if ruta.is_file():
                    cand_js = str(ruta if ruta.is_absolute() else RAIZ / ruta)
                else:
                    try:
                        cand_js = _extraer(CANDIDATO, os.path.join(temporal, "cand"))
                    except RuntimeError as exc:
                        self.fail(f"candidato {CANDIDATO} no disponible: {exc}")
            else:
                cand_js = str(RAIZ / "adapters" / "lib" / "shell_guard.js")

            salida = _corre(
                ["node", "--input-type=module", "-e", EVALUAR, ref_js, cand_js, json.dumps(casos)],
                60)
            self.assertEqual(salida.returncode, 0, salida.stderr)
            resultado = json.loads(salida.stdout)

        ids = [c["id"] for c in casos]
        bloquea_ref = dict(zip(ids, resultado["ref"]))
        bloquea_cand = dict(zip(ids, resultado["cand"]))
        self.assertTrue(bloquea_ref["R1-01"],
                        f"{REF} ya no bloquea el caso de devolución R1: revisa la referencia "
                        "antes de creer que el diferencial está verde")

        for caso in casos:
            cid = caso["id"]
            with self.subTest(caso=cid, comando=caso["comando"], workdir=caso["workdir"]):
                if bloquea_ref[cid] and not bloquea_cand[cid]:
                    self.fail(f"regresión: el comando {caso['comando']!r} (workdir "
                              f"{caso['workdir']!r}, caso {cid}, {caso['origen']}) bloquea en "
                              f"{REF} pero dejó de bloquearse en el candidato")


# GUARD-COMUN-HARNESS: mismo caso, dos harness. El guard de opencode se corre
# por su gancho `execute.before`; el de Claude por el `guard()` de su hook real.
OPENCODE_JS = r"""
import { pathToFileURL } from "node:url";
const [ruta, root, cmd, workdir] = process.argv.slice(1);
const g = await import(pathToFileURL(ruta).href);
let before;
await g.crear(root).setup({location:{directory:root}, tool:{hook:async(n,f)=>{if(n==='execute.before')before=f;}}});
try { await before({tool:'shell', sessionID:'s', input:{command:cmd, workdir}}); console.log('OK'); }
catch(e){ const m=String(e.message||'').match(/^bloqueado:\s*([\w-]+)/); console.log(m?m[1]:'OTRO'); }
"""
CLAUDE_JS = r"""
import { pathToFileURL } from "node:url";
const [ruta] = process.argv.slice(1);
const g = await import(pathToFileURL(ruta).href);
g.default.guard();
"""


@integracion
@lento('node real: guard de opencode y hook de Claude sobre casos_guard.json')
class MismoCasoDosHarnessTest(unittest.TestCase):
    """Lo que opencode bloquea, Claude lo bloquea con la misma regla."""

    def test_misma_regla_en_opencode_y_claude(self):
        casos = _casos()
        self.assertTrue(casos, "sin casos no hay diferencial entre harness")
        with tempfile.TemporaryDirectory(prefix="guard-dos-harness-") as temporal:
            root = Path(temporal)
            (root / "inbox").mkdir()
            env = dict(os.environ)
            env["SCRUM_GESTION"] = str(root)
            env.pop("AGENT_RELAY_BUZON", None)
            for caso in casos:
                with self.subTest(caso=caso["id"], comando=caso["comando"]):
                    op = _corre(
                        ["node", "--input-type=module", "-e", OPENCODE_JS,
                         str(RAIZ / "adapters" / "opencode" / "guard.js"), str(root),
                         caso["comando"], caso["workdir"]], 60)
                    self.assertEqual(op.returncode, 0, op.stderr)
                    regla_op = None if op.stdout.strip() == "OK" else op.stdout.strip()
                    if regla_op is None:
                        continue  # un bloqueo nuevo en Claude se acepta como mejora
                    payload = {"tool_name": "Bash", "tool_input": {
                        "command": caso["comando"], "workdir": caso["workdir"]},
                        "cwd": str(root), "session_id": "s"}
                    cl = _corre(
                        ["node", "--input-type=module", "-e", CLAUDE_JS,
                         str(RAIZ / "adapters" / "claude" / "hook.js")],
                        60, env=env, entrada=json.dumps(payload))
                    encontrada = re.search(r"bloqueado:\s*([\w-]+)", cl.stderr)
                    regla_cl = encontrada.group(1) if encontrada else None
                    self.assertEqual(
                        regla_cl, regla_op,
                        f"{caso['id']}: opencode bloquea {regla_op}; Claude {regla_cl}")


class DeudaTRepetidaTest(unittest.TestCase):
    """Sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )
