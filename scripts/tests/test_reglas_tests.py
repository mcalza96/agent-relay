"""Candados ACELERAR-ESPERAS-RELOJ: los tests no esperan con reloj real.

Recorrido estático de `scripts/tests/*.py`, sin ejecutar nada:

- SLEEP: `time.sleep`/`sleep` con 1 s o más (o duración no literal) solo en
  alcance marcado `@integracion`/`@salta_en_rapido`, o en EXCEPCIONES_SLEEP
  con motivo. El reemplazo es `threading.Event` (el test libera, el doble
  espera acotado) o esperas de fracción de segundo. Solo cubre llamadas
  reales; los `sleep` dentro de comandos falsos los fija el pin del caso.
- HISTORIAL: ningún unitario consulta el historial del checkout real: `git`
  con `log`/`blame`/`rev-list`/`rev-parse` cuyo destino es RAIZ (o sin dir
  explícita, que es el checkout), ni `candados.removed_net` sobre RAIZ. Lo
  marcado @integración pasa; EXCEPCIONES_HISTORIAL nombra los casos fijados
  (p. ej. el caso fijado de `test_focus_despertar`).
- PINES: `test_gate_fuera_candado` usa Event (no `time.sleep(5)`) y el hijo
  en sesión propia usa tope de fracción de segundo con umbral que escala con
  el tope (no tope 2 + umbral fijo 12).
- RELOJ: ningún `assertLess`/`assertLessEqual` compara un valor derivado de
  `time.time`/`time.monotonic`/`time.perf_counter` contra una constante: el
  trabajo se cuenta (llamadas, lecturas, procesos) o se usa reloj simulado.
  Los casos legítimos se nombran en `EXCEPCIONES_RELOJ` con motivo.
- PATH: bajo `scripts/tests/unit/` e `integration/` las cabeceras no tocan
  `sys.path` ni `sys.modules`: los pone el `__init__` del paquete. Sin
  `sys.modules.pop`/`del`/asignación a nivel de módulo, sin `sys.path[:] = ...`
  y sin `sys.path.insert/append` salvo `EXCEPCIONES_PATH` (archivo → motivo).
  La excepción que no se usa falla, igual que `test_excepciones_en_uso`.

Candado global: recorre todos los test_*.py; el gate incremental lo corre
siempre.
"""

AFINIDAD = "arbol"  # el gate junta a los consumidores del árbol en un worker

import ast
import functools
import re
import textwrap
import unittest
from pathlib import Path

# Candado global: recorre todos los test_*.py; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

AQUI = Path(__file__).resolve().parent
import indice_arbol  # noqa: E402 — SUITE-RAPIDA-A: índice único del árbol real

MARCAS = {"integracion", "salta_en_rapido"}
TOPE_SLEEP_S = 1
HISTORIA = ("log", "blame", "rev-list", "rev-parse")
_SUBPROCESS = {"run", "call", "Popen", "check_output", "check_call"}

EXCEPCIONES_SLEEP = {
    # archivo: motivo. Solo el doble del daemon duerme de verdad.
    "doble_pty.py": ("doble del daemon opencode-pty para test_zombis_pty: "
                     "`vivo_s` lo fija el test que lo lanza y `sleep(3600)` es "
                     "el reposo del doble hasta TERM (el test lo termina); no "
                     "es una espera del test con reloj real."),
}

EXCEPCIONES_HISTORIAL = {
    # (archivo, caso): motivo. Vacío desde RUST-41 R6: el caso fijado de
    # `test_focus_despertar` (`test_diff_no_borra_aserciones`) se recableó a
    # `relay gate` (`git diff` vía repo_fixture + `candado.escanear`, ya no el
    # canal `removed_net sobre RAIZ` que disparaba el detector); sigue
    # marcado @integracion, que es la vía general que lo ampara. La entrada
    # se retira porque `test_excepciones_en_uso` exige que no haya
    # excepciones sin uso.
}

EXCEPCIONES_RELOJ = {
    # (archivo, caso): motivo. Fuera de Files: test_frontera.py no está en el
    # ticket; se documenta aquí el falso positivo que el ticket pide confirmar.
    ("test_frontera.py", "test_reloj_simulado_avanza_sin_dormir_y_espera_con_tope"):
        ("mide que `reloj.dormir(3600)` del reloj SIMULADO no duerme de verdad: "
         "comprobarlo contra el reloj real es el propósito del caso, no una "
         "medición de carga; es el falso positivo citado en el ticket."),
    # Fuera de Files: test_ancla_con_pendientes.py no está en el ticket, así que
    # se registra aquí (no se edita ese archivo). El caso fija que
    # `pendientes.bloque(tope=0.01)` NO bloquea aunque el doble espere 5 s:
    # `assertLess(transcurrido, 1.0)` comprueba que se respeta el plazo de
    # PRODUCCIÓN (el tope), no la carga de la máquina. Válido por eso, con
    # alcance estrecho a este archivo y método.
    ("test_ancla_con_pendientes.py", "test_tope_de_tiempo_lo_fija_el_dueno_y_no_bloquea"):
        ("verifica que el tope de producción impide el bloqueo: el doble "
         "`lento` espera 5 s en un Event, `bloque(tope=0.01)` debe devolver "
         "`NO_CALCULADO` en < 1 s. Es una comprobación del plazo de producción, "
         "no una medición de carga de la máquina."),
}

EXCEPCIONES_PATH = {
    # archivo: motivo. Único insert que queda bajo unit/ o integration/: apunta
    # fuera de scripts/tests y no es `scripts`. La ruta no existe (bug inocuo,
    # fuera de alcance del ticket); `unit/__init__.py` pone `scripts`.
    "test_fondo_solo_skill.py": (
        "inserta `scripts/adapters/opencode` (ruta inexistente documentada como "
        "fuera de alcance): no está bajo scripts/tests y no es `scripts`; lo "
        "pone el `__init__` de `unit/`, así que el insert sobra pero no tapa "
        "ningún paquete de producción."),
}


@functools.lru_cache(maxsize=None)
def _parse(texto):
    """ast.parse con caché por texto: cada archivo se parsea una sola vez."""
    return ast.parse(texto)


def _marcas(nodo):
    """Nombres de decoradores de una clase o método."""
    nombres = set()
    for d in getattr(nodo, "decorator_list", []):
        if isinstance(d, ast.Name):
            nombres.add(d.id)
        elif isinstance(d, ast.Attribute):
            nombres.add(d.attr)
    return nombres


def _alcance_marcado(arbol, lineno):
    """True si la clase o el método que contiene lineno está marcado."""
    for nodo in ast.walk(arbol):
        if isinstance(nodo, (ast.ClassDef, ast.FunctionDef)) and \
                getattr(nodo, "lineno", 0) <= lineno <= getattr(nodo, "end_lineno", 0) and \
                _marcas(nodo) & MARCAS:
            return True
    return False


def _metodo_contenedor(arbol, lineno):
    """Nombre del método más interno que contiene lineno (o None)."""
    nombre, inicio = None, -1
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.FunctionDef) and \
                nodo.lineno <= lineno <= nodo.end_lineno and nodo.lineno > inicio:
            nombre, inicio = nodo.name, nodo.lineno
    return nombre


def _es_llamada_sleep(llamada):
    """True si la llamada es `sleep(...)` o `*.sleep(...)` real.

    `patch.object(x, "sleep", ...)` no es una espera: su func es `object`.
    """
    f = llamada.func
    if isinstance(f, ast.Name):
        return f.id == "sleep"
    return isinstance(f, ast.Attribute) and f.attr == "sleep"


def hallar_sleeps(texto):
    """[(lineno, detalle)] de cada `sleep` con >= 1 s o duración desconocida."""
    try:
        arbol = _parse(texto)
    except SyntaxError:
        return [(-1, "no parsea")]
    out = []
    for nodo in ast.walk(arbol):
        if not (isinstance(nodo, ast.Call) and _es_llamada_sleep(nodo)):
            continue
        if not nodo.args:
            out.append((nodo.lineno, "sleep sin argumentos"))
            continue
        arg = nodo.args[0]
        if isinstance(arg, ast.Constant) and isinstance(arg.value, (int, float)) \
                and not isinstance(arg.value, bool):
            if float(arg.value) >= TOPE_SLEEP_S:
                out.append((nodo.lineno, f"sleep({arg.value} s)"))
        else:
            out.append((nodo.lineno, "sleep con duración no literal"))
    return out


def _contiene_raiz(nodo):
    """True si el subárbol menciona RAIZ (la raíz real del repo)."""
    return any(isinstance(n, ast.Name) and n.id == "RAIZ" for n in ast.walk(nodo))


def _argv_git_historia(llamada):
    """(subcomando, lineno) si la llamada lleva argv ["git", <historia>, ...]."""
    for arg in llamada.args:
        if not isinstance(arg, (ast.List, ast.Tuple)) or len(arg.elts) < 2:
            continue
        vals = [e.value if isinstance(e, ast.Constant) else None for e in arg.elts]
        if vals[0] == "git" and vals[1] in HISTORIA:
            return vals[1]
    return None


def _destino_real(llamada, resto_argv):
    """True si el git apunta al checkout real (RAIZ o cwd por defecto).

    Heurística documentada: RAIZ explícita o sin `-C`/`--git-dir`/`cwd`
    (el cwd de la suite es el checkout) es real; un dir explícito es un
    temporal del fixture (así construyen todos los fixtures del árbol).
    """
    if _contiene_raiz(llamada):
        return True
    for kw in llamada.keywords:
        if kw.arg == "cwd":
            return _contiene_raiz(kw.value)
    return "-C" not in resto_argv and "--git-dir" not in resto_argv


def hallar_historial(texto):
    """[(lineno, caso, detalle)] de consultas al historial del checkout real."""
    try:
        arbol = _parse(texto)
    except SyntaxError:
        return [(-1, None, "no parsea")]
    # Los `.git()` de ayudantes son del fixture (repos temporales) cuando el
    # archivo lo provee: DevWorktimeFixture solo opera sobre temporales. Sin
    # fixture, un `.git(log|...)` manual se marca como violación.
    usa_fixture = "DevWorktreeFixture" in texto
    out = []
    for nodo in ast.walk(arbol):
        if not isinstance(nodo, ast.Call):
            continue
        f = nodo.func
        es_subprocess = (isinstance(f, ast.Attribute) and f.attr in _SUBPROCESS) or \
            (isinstance(f, ast.Name) and f.id in _SUBPROCESS)
        if es_subprocess:
            sub = _argv_git_historia(nodo)
            if sub is not None:
                resto = [e.value for arg in nodo.args
                         if isinstance(arg, (ast.List, ast.Tuple))
                         for e in arg.elts if isinstance(e, ast.Constant)]
                if _destino_real(nodo, resto):
                    out.append((nodo.lineno, _metodo_contenedor(arbol, nodo.lineno),
                                f"git {sub} sobre el checkout real"))
            continue
        if isinstance(f, ast.Attribute) and f.attr == "git" and nodo.args \
                and not usa_fixture:
            primero = nodo.args[0]
            if isinstance(primero, ast.Constant) and primero.value in HISTORIA:
                out.append((nodo.lineno, _metodo_contenedor(arbol, nodo.lineno),
                            f"git {primero.value} por ayudante (destino no aislado)"))
        elif isinstance(f, ast.Attribute) and f.attr == "removed_net" \
                and _contiene_raiz(nodo):
            out.append((nodo.lineno, _metodo_contenedor(arbol, nodo.lineno),
                        "removed_net sobre RAIZ"))
    return out


def _es_reloj(nodo):
    """True si el nodo es una llamada a `time.time/monotonic/perf_counter`."""
    return (isinstance(nodo, ast.Call)
            and isinstance(nodo.func, ast.Attribute)
            and nodo.func.attr in ("time", "monotonic", "perf_counter")
            and isinstance(nodo.func.value, ast.Name)
            and nodo.func.value.id == "time")


def _deriva_de_reloj(expr, nombres):
    """True si el subárbol llama al reloj o usa un nombre ya derivado de él."""
    return any(_es_reloj(n) or (isinstance(n, ast.Name) and n.id in nombres)
               for n in ast.walk(expr))


def hallar_asserts_de_reloj(texto):
    """[(lineno, caso, detalle)] de asserts que comparan reloj real vs constante.

    Generaliza el criterio (d) de `tope_ok`: en cada método se cierra el
    conjunto de nombres asignados desde `time.*` (directa o transitivamente),
    y se marca todo `assertLess`/`assertLessEqual` cuyo primer argumento deriva
    de ahí y cuyo segundo argumento es una constante numérica. Un conteo de
    llamadas (`spy.call_count`) o un umbral que escala con una variable no se
    marca: su segundo argumento no es constante.
    """
    try:
        arbol = _parse(texto)
    except SyntaxError:
        return [(-1, None, "no parsea")]
    out = []
    for fn in ast.walk(arbol):
        if not isinstance(fn, (ast.FunctionDef, ast.AsyncFunctionDef)):
            continue
        nombres = set()
        for _ in range(len(fn.body) + 2):
            antes = len(nombres)
            for n in ast.walk(fn):
                if isinstance(n, ast.Assign):
                    destinos = [t.id for t in n.targets if isinstance(t, ast.Name)]
                    valor = n.value
                elif isinstance(n, ast.AnnAssign) and isinstance(n.target, ast.Name):
                    destinos, valor = [n.target.id], n.value
                else:
                    continue
                if valor is not None and _deriva_de_reloj(valor, nombres):
                    nombres.update(destinos)
            if len(nombres) == antes:
                break
        for n in ast.walk(fn):
            if not (isinstance(n, ast.Call) and len(n.args) >= 2
                    and ((isinstance(n.func, ast.Attribute)
                          and n.func.attr in ("assertLess", "assertLessEqual"))
                         or (isinstance(n.func, ast.Name)
                             and n.func.id in ("assertLess", "assertLessEqual")))):
                continue
            primero, segundo = n.args[0], n.args[1]
            if not _deriva_de_reloj(primero, nombres):
                continue
            if not (isinstance(segundo, ast.Constant)
                    and isinstance(segundo.value, (int, float))
                    and not isinstance(segundo.value, bool)):
                continue
            tipo = n.func.attr if isinstance(n.func, ast.Attribute) else n.func.id
            detalle = (f"{tipo}({ast.unparse(primero)}, {segundo.value}) "
                       "con reloj real")
            out.append((n.lineno, _metodo_contenedor(arbol, n.lineno), detalle))
    return sorted(set(out))


def _es_sys(nodo, atributo):
    """True si el nodo es `sys.<atributo>`."""
    return (isinstance(nodo, ast.Attribute) and nodo.attr == atributo
            and isinstance(nodo.value, ast.Name) and nodo.value.id == "sys")


def _es_modulos(nodo):
    return _es_sys(nodo, "modules")


def _es_path(nodo):
    return _es_sys(nodo, "path")


def hallar_path(texto):
    """([(lineno, detalle)], [(lineno, detalle)]) de mutaciones de path/modules.

    El primer par son violaciones (a nivel de módulo para `sys.modules`, en
    cualquier nivel para `sys.path[:] = ...`); el segundo son los
    `sys.path.insert/append` que `violaciones_path` contrasta con
    `EXCEPCIONES_PATH`. Los dobles de `sys.modules` dentro de métodos (p. ej.
    `_cargar`) no son violación: no corren al importar el módulo de test.
    """
    try:
        arbol = _parse(texto)
    except SyntaxError:
        return [(-1, "no parsea")], []
    rangos = [(n.lineno, n.end_lineno) for n in ast.walk(arbol)
              if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))]
    viol, inserts = [], []
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Attribute):
            f = nodo.func
            if _es_modulos(f.value) and f.attr == "pop":
                if not any(ini <= nodo.lineno <= fin for ini, fin in rangos):
                    viol.append((nodo.lineno, 'sys.modules.pop a nivel de módulo'))
            elif _es_path(f.value) and f.attr in ("insert", "append"):
                inserts.append((nodo.lineno, f"sys.path.{f.attr}"))
        elif isinstance(nodo, ast.Delete):
            for objetivo in nodo.targets:
                if isinstance(objetivo, ast.Subscript) and _es_modulos(objetivo.value):
                    if not any(ini <= nodo.lineno <= fin for ini, fin in rangos):
                        viol.append((nodo.lineno, "del sys.modules[...] a nivel de módulo"))
        elif isinstance(nodo, ast.Assign):
            for objetivo in nodo.targets:
                if not isinstance(objetivo, ast.Subscript):
                    continue
                if _es_modulos(objetivo.value):
                    if not any(ini <= nodo.lineno <= fin for ini, fin in rangos):
                        viol.append((nodo.lineno, "sys.modules[...] = ... a nivel de módulo"))
                elif _es_path(objetivo.value) and isinstance(objetivo.slice, ast.Slice):
                    viol.append((nodo.lineno, "asignación a sys.path[:]"))
    return sorted(set(viol)), sorted(set(inserts))


def violaciones_path(ruta, texto):
    """Líneas `archivo:lineno: detalle` sin excepción (más usadas)."""
    viol, inserts = hallar_path(texto)
    usadas = set()
    if inserts and ruta.name in EXCEPCIONES_PATH:
        usadas.add(ruta.name)
    elif inserts:
        viol = viol + [(lineno, detalle) for lineno, detalle in inserts]
    return [f"{ruta.name}:{lineno}: {detalle}" for lineno, detalle in viol], usadas


def violaciones_sleep(ruta, texto):
    """Líneas `archivo:lineno: detalle` sin marca ni excepción (más usadas)."""
    arbol = _parse(texto)
    viol, usadas = [], set()
    for lineno, detalle in hallar_sleeps(texto):
        if _alcance_marcado(arbol, lineno):
            continue
        if ruta.name in EXCEPCIONES_SLEEP:
            usadas.add(ruta.name)
            continue
        viol.append(f"{ruta.name}:{lineno}: {detalle}")
    return viol, usadas


def violaciones_historial(ruta, texto):
    """Líneas `archivo:lineno: (caso) detalle` sin marca ni excepción."""
    arbol = _parse(texto)
    viol, usadas = [], set()
    for lineno, caso, detalle in hallar_historial(texto):
        if (ruta.name, caso) in EXCEPCIONES_HISTORIAL:
            usadas.add((ruta.name, caso))
            continue
        if _alcance_marcado(arbol, lineno):
            continue
        donde = f" ({caso})" if caso else ""
        viol.append(f"{ruta.name}:{lineno}{donde}: {detalle}")
    return viol, usadas


def violaciones_reloj(ruta, texto):
    """Líneas `archivo:lineno: (caso) detalle` sin excepción justificada."""
    viol, usadas = [], set()
    for lineno, caso, detalle in hallar_asserts_de_reloj(texto):
        if (ruta.name, caso) in EXCEPCIONES_RELOJ:
            usadas.add((ruta.name, caso))
            continue
        donde = f" ({caso})" if caso else ""
        viol.append(f"{ruta.name}:{lineno}{donde}: {detalle}")
    return viol, usadas


_LIBRETA = {}


def _barrido():
    """(viol_s, viol_h, viol_r, viol_p, usadas_s, usadas_h, usadas_r, usadas_p)."""
    if "todo" in _LIBRETA:
        return _LIBRETA["todo"]
    viol_s, viol_h, viol_r, viol_p = [], [], [], []
    usadas_s, usadas_h, usadas_r, usadas_p = set(), set(), set(), set()
    for ruta in (p for p in indice_arbol.archivos() if AQUI in p.parents):
        partes = ruta.relative_to(AQUI).parts
        if "fixtures" in partes:
            continue
        texto = indice_arbol.texto_de(ruta)
        v, u = violaciones_sleep(ruta, texto)
        viol_s.extend(v)
        usadas_s |= u
        v, u = violaciones_historial(ruta, texto)
        viol_h.extend(v)
        usadas_h |= u
        v, u = violaciones_reloj(ruta, texto)
        viol_r.extend(v)
        usadas_r |= u
        # `unit/__init__.py` e `integration/__init__.py` son los que SÍ ponen
        # `scripts` en el path; no se juzgan a sí mismos.
        if partes[0] in ("unit", "integration") and partes[-1] != "__init__.py":
            v, u = violaciones_path(ruta, texto)
            viol_p.extend(v)
            usadas_p |= u
    _parse.cache_clear()
    _LIBRETA["todo"] = (viol_s, viol_h, viol_r, viol_p,
                        usadas_s, usadas_h, usadas_r, usadas_p)
    return _LIBRETA["todo"]


def fuera_candado_ok(texto):
    """El gate simulado espera un Event liberado por el test, no sleep real."""
    if hallar_sleeps(texto):
        return False
    return "threading.Event" in texto and ".wait(" in texto and ".set()" in texto


def _segmento_metodo(texto, nombre):
    """Código del método `nombre` (o None si no existe o no parsea)."""
    try:
        arbol = _parse(texto)
    except SyntaxError:
        return None
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.FunctionDef) and nodo.name == nombre:
            return ast.get_source_segment(texto, nodo)
    return None


def tope_ok(texto):
    """El hijo en sesión propia: tope fraccional, setsid vivo y umbral escalado."""
    seg = _segmento_metodo(texto, "test_hijo_en_sesion_propia_rojo_en_tope_mas_10")
    if not seg:
        return False
    # (a) sin sleeps reales de >= 1 s en el método.
    if hallar_sleeps(seg):
        return False
    # (b) tope de fracción de segundo en umbrales.json (literal o por
    # variable TOPE = <num> referenciada en el dump).
    tope = None
    m = re.search(r"gate_tope_s\":\s*([0-9.]+)", seg)
    if m:
        tope = float(m.group(1))
    else:
        m = re.search(r"gate_tope_s\":\s*([A-Za-z_]\w*)", seg)
        if m:
            m2 = re.search(r"\b%s\s*=\s*([0-9.]+)" % re.escape(m.group(1)), seg)
            if m2:
                tope = float(m2.group(1))
    if tope is None or not 0 < tope < 1:
        return False
    # (c) el hijo en sesión propia sigue vivo al vencer el tope (más que TOPE)
    # con el stdout heredado, y el grupo mantiene un sleep largo para que sin
    # tope el rojo tardaría 60 s (sensibilidad al revert de producción).
    if "os.setsid()" not in seg or "sleep 60" not in seg:
        return False
    for v in re.findall(r"time\.sleep\(([\d.]+)\)", seg):
        if float(v) >= 1:
            return False
    # (d) el umbral escala con el tope: el detector general de reloj no marca
    # `assertLess(duracion, TOPE + MARGEN)` (segundo argumento no constante).
    try:
        ast.parse(textwrap.dedent(seg))
    except SyntaxError:
        return False
    if hallar_asserts_de_reloj(textwrap.dedent(seg)):
        return False
    return "TOPE" in seg


# Controles negativos sintéticos: el contenido viejo no pasa los pines.
VIEJO_FUERA = ("import threading, time\n"
               "def gate_lento(project, tip):\n"
               "    empezado.set()\n"
               "    time.sleep(5)\n"
               "    return tip\n")

VIEJO_TOPE = (
    "    def test_hijo_en_sesion_propia_rojo_en_tope_mas_10(self):\n"
    "        e = self.launch()\n"
    "        sha = self.commit(e)\n"
    "        with open(self.project / \".scrum.toml\", \"a\", encoding=\"utf-8\") as f:\n"
    "            f.write(\"gate = \\\"python3 -c 'import os,time; os.setsid(); time.sleep(20)' & sleep 60\\\"\\n\")\n"
    "        with open(self.root.parent / \"umbrales.json\", \"w\", encoding=\"utf-8\") as f:\n"
    "            json.dump({\"gate_tope_s\": 2}, f)\n"
    "        inicio = time.monotonic()\n"
    "        with self.assertRaisesRegex(\n"
    "                ValueError, r\"gate excedio el tope de 2 s; probable test colgado\"):\n"
    "            dw_gate.gate(str(self.project), sha)\n"
    "        duracion = time.monotonic() - inicio\n"
    "        self.assertLess(duracion, 12, \"el gate con hijo en setsid debió dar rojo en < tope+10 s\")\n"
)


class ReglasTestsTest(unittest.TestCase):
    """Recorrido estático de scripts/tests/*.py (sin ejecutar nada)."""

    def test_sin_sleep_de_reloj_real_sin_marcar_ni_excepcion(self):
        viol_s, _, _, _, _, _, _, _ = _barrido()
        self.assertEqual(viol_s, [])

    def test_sin_historial_real_en_unitarios(self):
        _, viol_h, _, _, _, _, _, _ = _barrido()
        self.assertEqual(viol_h, [])

    def test_sin_assert_de_reloj_real_contra_constante(self):
        _, _, viol_r, _, _, _, _, _ = _barrido()
        self.assertEqual(viol_r, [])

    def test_cabeceras_sin_path_ni_modules(self):
        _, _, _, viol_p, _, _, _, _ = _barrido()
        self.assertEqual(viol_p, [])

    def test_excepciones_en_uso(self):
        _, _, _, _, usadas_s, usadas_h, usadas_r, _ = _barrido()
        self.assertEqual(set(EXCEPCIONES_SLEEP) - usadas_s, set())
        self.assertEqual(set(EXCEPCIONES_HISTORIAL) - usadas_h, set())
        self.assertEqual(set(EXCEPCIONES_RELOJ) - usadas_r, set())

    def test_excepciones_path_en_uso(self):
        _, _, _, _, _, _, _, usadas_p = _barrido()
        self.assertEqual(set(EXCEPCIONES_PATH) - usadas_p, set())

    def test_detectores_ven_esperas_e_historial(self):
        # Controles negativos sintéticos: el detector dispara sin marca y
        # calla con marca o excepción.
        self.assertEqual(hallar_sleeps("import time\ntime.sleep(5)\n"),
                         [(2, "sleep(5 s)")])
        self.assertEqual(hallar_sleeps("import time\ntime.sleep(0.05)\n"), [])
        self.assertEqual(hallar_historial(
            "import subprocess\n"
            "subprocess.run([\"git\", \"log\", \"--oneline\"], check=True)\n"),
            [(2, None, "git log sobre el checkout real")])
        self.assertEqual(hallar_historial(
            "import subprocess\n"
            "subprocess.run([\"git\", \"log\", \"--oneline\"], cwd=temporal, check=True)\n"), [])
        arbol = ast.parse("import unittest\n"
                          "@salta_en_rapido\n"
                          "class T(unittest.TestCase):\n"
                          "    def test_x(self):\n"
                          "        import time; time.sleep(5)\n")
        self.assertTrue(_alcance_marcado(arbol, 5))

    def test_detectores_ven_path_y_modules_en_cabeceras(self):
        # Controles negativos sintéticos: un archivo plantado bajo `unit/x/`
        # con el parche r2 o con el insert de `tests/unit` se detecta; el doble
        # de `sys.modules` dentro de un método no (no corre al importar).
        planta = Path("unit/x/test_planta.py")
        r2 = ('import os\nimport sys\n'
              "sys.modules.pop('dist', None)\n"
              'sys.path[:] = [p for p in sys.path if p.endswith("/dist")]\n')
        viol, _ = hallar_path(r2)
        self.assertTrue(any("sys.modules.pop" in d for _, d in viol), viol)
        self.assertTrue(any("sys.path[:]" in d for _, d in viol), viol)
        self.assertTrue(violaciones_path(planta, r2)[0])

        insert = ('import os\nimport sys\n'
                  'sys.path.insert(0, os.path.dirname('
                  'os.path.dirname(os.path.abspath(__file__))))\n')
        viol, inserts = hallar_path(insert)
        self.assertEqual(viol, [])
        self.assertEqual(len(inserts), 1)
        self.assertTrue(violaciones_path(planta, insert)[0])
        self.assertEqual(violaciones_path(Path("unit/dist/test_fondo_solo_skill.py"),
                                          insert)[1],
                         {"test_fondo_solo_skill.py"})

        doble = ('import sys\nclass T:\n'
                 '    def setUp(self):\n'
                 "        sys.modules['puerto_ficticio'] = 1\n")
        self.assertEqual(hallar_path(doble), ([], []))

    def test_detector_de_reloj_marca_cronometro_y_no_conteo(self):
        # Candado 2: `time.monotonic()` contra literal se marca; contar
        # llamadas, no. También calla con el umbral que escala con el tope.
        self.assertEqual(hallar_asserts_de_reloj(
            "import time\n"
            "class T(unittest.TestCase):\n"
            "    def test_x(self):\n"
            "        t0 = time.monotonic()\n"
            "        self.assertLess(time.monotonic() - t0, 5)\n"),
            [(5, "test_x", "assertLess(time.monotonic() - t0, 5) con reloj real")])
        self.assertEqual(hallar_asserts_de_reloj(
            "class T(unittest.TestCase):\n"
            "    def test_x(self):\n"
            "        self.assertLess(spy.call_count, 5)\n"
            "        self.assertLess(dt, TOPE + MARGEN)\n"), [])

    def test_candado_rechaza_fixture_que_mide_reloj_real(self):
        # Candado del candado: un fixture que VIOLA la regla debe ser rechazado
        # por el recorrido sobre el archivo; sin el detector no hay rechazo y
        # este test falla. La variante que cuenta trabajo no se marca.
        ruta = Path("test_fixture_reloj_viola.py")
        viola = (
            "import time\n"
            "class T(unittest.TestCase):\n"
            "    def test_reloj(self):\n"
            "        t0 = time.monotonic()\n"
            "        self.assertLess(time.monotonic() - t0, 5)\n"
        )
        viol, usadas = violaciones_reloj(ruta, viola)
        self.assertTrue(viol, "el fixture con assertLess(reloj real, 5) debe ser rechazado")
        self.assertEqual(usadas, set())
        self.assertTrue(any("(test_reloj)" in v
                            and "assertLess(time.monotonic() - t0, 5) con reloj real" in v
                            for v in viol), viol)
        cuenta = (
            "class T(unittest.TestCase):\n"
            "    def test_conteo(self):\n"
            "        self.assertLess(spy.call_count, 5)\n"
        )
        self.assertEqual(violaciones_reloj(ruta, cuenta), ([], set()))


class AceleracionRelojTest(unittest.TestCase):
    """Pines del ticket: Event en fuera_candado, tope fraccional en tope."""

    def test_fuera_candado_usa_evento_no_sleep(self):
        # REGISTRO-SIN-SUITE: registrar-pr ya no corre gate, así que el archivo no
        # simula un gate lento ni necesita el Event; la regla que queda es sin sleep real.
        texto = (AQUI / "integration/worktree/test_gate_fuera_candado.py").read_text(encoding="utf-8")
        self.assertFalse(hallar_sleeps(texto), "sin time.sleep(>= 1 s) en el test del candado")

    def test_tope_fraccional_y_umbral_escalado(self):
        texto = (AQUI / "integration/cli/test_gate_tope.py").read_text(encoding="utf-8")
        self.assertTrue(tope_ok(texto),
                        "el hijo en sesión propia va con tope < 1 s, setsid "
                        "vivo al vencer y assertLess(duracion, TOPE + ...)")

    def test_pines_disparan_con_contenido_viejo(self):
        # Rojo sin el fix: el estado anterior (sleep 5 / tope 2 + sleep 20 +
        # umbral fijo 12) no pasa los pines.
        self.assertFalse(fuera_candado_ok(VIEJO_FUERA))
        self.assertFalse(tope_ok(VIEJO_TOPE))


if __name__ == "__main__":
    unittest.main()
