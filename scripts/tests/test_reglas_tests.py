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

Candado global: recorre todos los test_*.py; el gate incremental lo corre
siempre.
"""
import ast
import re
import textwrap
import unittest
from pathlib import Path

# Candado global: recorre todos los test_*.py; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

AQUI = Path(__file__).resolve().parent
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
    # (archivo, caso): motivo.
    ("test_focus_despertar.py", "test_diff_no_borra_aserciones"):
        ("caso fijado: verifica `candados.removed_net` contra el historial "
         "real a propósito (base HEAD^..HEAD de RAIZ); marcado @integracion."),
}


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
        arbol = ast.parse(texto)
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
        arbol = ast.parse(texto)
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


def violaciones_sleep(ruta, texto):
    """Líneas `archivo:lineno: detalle` sin marca ni excepción (más usadas)."""
    arbol = ast.parse(texto)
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
    arbol = ast.parse(texto)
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


_LIBRETA = {}


def _barrido():
    """(viol_sleep, viol_hist, usadas_s, usadas_h) sobre scripts/tests/*.py."""
    if "todo" in _LIBRETA:
        return _LIBRETA["todo"]
    viol_s, viol_h, usadas_s, usadas_h = [], [], set(), set()
    for ruta in sorted(AQUI.glob("*.py")):
        texto = ruta.read_text(encoding="utf-8")
        v, u = violaciones_sleep(ruta, texto)
        viol_s.extend(v)
        usadas_s |= u
        v, u = violaciones_historial(ruta, texto)
        viol_h.extend(v)
        usadas_h |= u
    _LIBRETA["todo"] = (viol_s, viol_h, usadas_s, usadas_h)
    return _LIBRETA["todo"]


def fuera_candado_ok(texto):
    """El gate simulado espera un Event liberado por el test, no sleep real."""
    if hallar_sleeps(texto):
        return False
    return "threading.Event" in texto and ".wait(" in texto and ".set()" in texto


def _segmento_metodo(texto, nombre):
    """Código del método `nombre` (o None si no existe o no parsea)."""
    try:
        arbol = ast.parse(texto)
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
    # (d) el umbral escala con el tope: assertLess(duracion, TOPE + ...) en vez
    # de un literal fijo.
    try:
        sub = ast.parse(textwrap.dedent(seg))
    except SyntaxError:
        return False
    for nodo in ast.walk(sub):
        if not (isinstance(nodo, ast.Call)
                and getattr(nodo.func, "attr", "") == "assertLess"
                and len(nodo.args) >= 2):
            continue
        coup = nodo.args[1]
        if isinstance(coup, ast.Constant):
            return False
        if "TOPE" in ast.dump(coup):
            return True
    return False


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
        viol_s, _, _, _ = _barrido()
        self.assertEqual(viol_s, [])

    def test_sin_historial_real_en_unitarios(self):
        _, viol_h, _, _ = _barrido()
        self.assertEqual(viol_h, [])

    def test_excepciones_en_uso(self):
        _, _, usadas_s, usadas_h = _barrido()
        self.assertEqual(set(EXCEPCIONES_SLEEP) - usadas_s, set())
        self.assertEqual(set(EXCEPCIONES_HISTORIAL) - usadas_h, set())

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


class AceleracionRelojTest(unittest.TestCase):
    """Pines del ticket: Event en fuera_candado, tope fraccional en tope."""

    def test_fuera_candado_usa_evento_no_sleep(self):
        texto = (AQUI / "test_gate_fuera_candado.py").read_text(encoding="utf-8")
        self.assertTrue(fuera_candado_ok(texto),
                        "el gate simulado debe esperar un threading.Event "
                        "liberado por el test, no time.sleep(>= 1 s)")

    def test_tope_fraccional_y_umbral_escalado(self):
        texto = (AQUI / "test_gate_tope.py").read_text(encoding="utf-8")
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
