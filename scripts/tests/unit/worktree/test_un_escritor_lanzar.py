"""RUST-21B + RUST-25: un solo escritor Python de `inbox/.lanzar/`.

Recorre el árbol de `scripts/` y falla si un módulo que escribe en la cola usa
una primitiva de escritura directa en vez de las de `messaging/store.py`
(puente `relay request transition` vía `rust_puente`).
Es preparación del corte (RUST-22): el único punto que hay que cambiar es
`proyectar_recibo`/`escribir_estado`. Se borra en RUST-94, cuando el registro
de eventos retira los archivos de la cola.
"""
import ast
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[3]
CANDADO_GLOBAL = True  # recorre el árbol: lo corre siempre el gate incremental

# Los módulos del ticket que escribían en la cola. Un módulo nuevo que escriba
# ahí se agrega aquí y tiene que pasar por `store.py`.
MODULOS = frozenset((
    "launcher/launch.py", "wakeup/wake_loop.py", "board/launchable.py",
    "wakeup/wake.py", "messaging/launch_queue.py", "sweep/bug_hunt.py",
    "board/archive.py", "worktree/close.py", "harness_evidencia.py",
    "worktree/state.py", "messaging/mailbox.py", "core/lecturas.py",
))
ESCRITOR = "messaging/store.py"

# Rutas de la cola: el literal, las constantes y los resolvedores canónicos.
RUTA_COLA = (
    ".lanzar", "LANZAR_DIR", "queue_dir", "qdir", "receipt(", ".delivery",
    ".claim", ".blocked", ".discarded", "log_path(", '["_path"]', "TICK_LOG",
    "CUPO_LLENO_ESTADO", "failed_mark", "prompts-auto", ".merge.lock",
    "hitos-avisados", ".aviso-dev",
)
PRIMITIVAS = frozenset(("open", "write_text", "write_bytes", "replace",
                        "rename", "remove", "unlink", "makedirs", "mkdir",
                        "write_request", "truncate"))


def _nombre(func) -> str:
    if isinstance(func, ast.Name):
        return func.id
    if isinstance(func, ast.Attribute):
        return func.attr
    return ""


def _escrituras(fuente: str) -> list[tuple[int, str]]:
    """Primitivas de escritura sobre rutas de la cola, con línea y fragmento."""
    arbol = ast.parse(fuente)
    segmento = lambda n: ast.get_source_segment(fuente, n) or ""

    padres = {}
    for n in ast.walk(arbol):
        for hijo in ast.iter_child_nodes(n):
            padres[hijo] = n

    def ambito(n):
        actual = n
        while actual in padres:
            actual = padres[actual]
            if isinstance(actual, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
                return actual
        return arbol

    # Un nivel de seguimiento, por ámbito: `ruta = os.path.join(qdir, ...)`
    # marca `ruta` solo dentro de su función (no filtra parámetros homónimos).
    rutas = {}
    for n in ast.walk(arbol):
        if isinstance(n, ast.Assign) and isinstance(n.value, ast.Call) and \
                any(m in segmento(n.value) for m in RUTA_COLA):
            rutas.setdefault(ambito(n), set()).update(
                t.id for t in n.targets if isinstance(t, ast.Name))

    def es_cola(n, visibles) -> bool:
        return any(m in segmento(n) for m in RUTA_COLA) or (
            isinstance(n, ast.Name) and n.id in visibles)

    encontradas = []
    for n in ast.walk(arbol):
        if not isinstance(n, ast.Call):
            continue
        nombre = _nombre(n.func)
        if nombre not in PRIMITIVAS or not n.args:
            continue
        visibles = rutas.get(ambito(n), set())
        if nombre == "open":
            modo = n.args[1].value if len(n.args) > 1 and \
                isinstance(n.args[1], ast.Constant) else "r"
            if not any(c in str(modo) for c in "wax+"):
                continue
            if not es_cola(n.args[0], visibles):
                continue
        elif nombre in ("replace", "rename"):
            if not (es_cola(n.args[0], visibles) or
                    (len(n.args) > 1 and es_cola(n.args[1], visibles))):
                continue
        elif not es_cola(n.args[0], visibles):
            continue
        encontradas.append((n.lineno, segmento(n).replace("\n", " ")))
    return encontradas


class UnEscritorLanzarTest(unittest.TestCase):
    def test_un_escritor(self):
        """Candado estático: ningún módulo de la cola escribe fuera de `transition.py`."""
        vistos, encontrados = set(), []
        for py in sorted(SCRIPTS.rglob("*.py")):
            relativo = py.relative_to(SCRIPTS).as_posix()
            if relativo not in MODULOS:
                continue
            vistos.add(relativo)
            for linea, frag in _escrituras(py.read_text(encoding="utf-8")):
                encontrados.append(f"{relativo}:{linea}: {frag}")
        self.assertEqual(vistos, MODULOS, f"módulos sin recorrer: {sorted(MODULOS - vistos)}")
        self.assertEqual(encontrados, [], "\n".join(encontrados))

    def test_el_escritor_expone_las_primitivas(self):
        arbol = ast.parse((SCRIPTS / ESCRITOR).read_text(encoding="utf-8"))
        funciones = {n.name for n in arbol.body if isinstance(n, ast.FunctionDef)}
        self.assertTrue({"proyectar_recibo", "escribir_estado", "abrir_estado",
                         "crear_dir_estado", "mover_estado", "borrar_estado"} <= funciones)

    def test_el_candado_detecta_una_escritura_nueva(self):
        """Si el detector no viera una escritura nueva, el candado no cerraría nada."""
        malo = 'ruta = os.path.join(qdir, "x.json")\nwith open(ruta, "w") as f: f.write("x")\n'
        self.assertTrue(_escrituras(malo))
        bueno = 'ruta = os.path.join(qdir, "x.json")\nescribir_estado(ruta, {"x": 1})\n'
        self.assertEqual(_escrituras(bueno), [])

    def test_los_envoltorios_escriben_de_verdad(self):
        """Si `abrir_estado`/`crear_dir_estado` dejan de escribir, `test_pulso_conteos` se vuelve ciego: exigen que sigan llamando a `open`/`os.makedirs`."""
        arbol = ast.parse((SCRIPTS / ESCRITOR).read_text(encoding="utf-8"))
        funciones = {n.name: n for n in ast.walk(arbol)
                     if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
        abrir, crear = funciones.get("abrir_estado"), funciones.get("crear_dir_estado")
        self.assertIsNotNone(abrir, " falta abrir_estado en messaging/store.py")
        self.assertIsNotNone(crear, " falta crear_dir_estado en messaging/store.py")

        def llama(fn, nombre):
            return any(isinstance(n, ast.Call) and _nombre(n.func) == nombre
                       for n in ast.walk(fn))

        self.assertTrue(llama(abrir, "open"),
                        "abrir_estado dejó de llamar a open")
        self.assertTrue(llama(crear, "makedirs"),
                        "crear_dir_estado dejó de llamar a os.makedirs")


if __name__ == "__main__":
    unittest.main()
