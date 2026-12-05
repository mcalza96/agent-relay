"""SYNC-REGLAS: candado de sincronía entre REGLAS_GUARD y los guards JS.

`firmas.REGLAS_GUARD` copia a mano los nombres de regla que emiten
`adapters/opencode/guard.js` y `adapters/lib/shell_guard.js`; sin candado,
una regla nueva se descartaría en silencio. Este test extrae los nombres
emitidos por los dos JS con parseo estático (nunca ejecuta JS: solo `re` y
un escáner de paréntesis propio) y falla si difieren del catálogo en
cualquier dirección.
"""
import os, re, sys, unittest

CANDADO_GLOBAL = True  # main went red twice on 12-05: a guard rule merged without its catalog entry

HERE = os.path.dirname(__file__)
import core.signatures as firmas

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(HERE))))
GUARD_JS = os.path.join(REPO, "adapters", "opencode", "guard.js")
SHELL_JS = os.path.join(REPO, "adapters", "lib", "shell_guard.js")
REGLAS_JS = os.path.join(REPO, "adapters", "lib", "reglas_shell.js")

_FORMA_REGLA = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]*\Z")
# Emisiones dinámicas conocidas: pasan la regla por variable y sus valores
# posibles son los literales que este mismo extractor ya recoge (sleep* de
# los `regla: "..."` de guard.js; git* de GIT_RULES + integrar/cierre).
_DINAMICAS_PERMITIDAS = frozenset({"sleepRes.regla", "gitRes.regla"})


def _saltar_cadena(src, i):
    """Índice tras la cadena que abre en src[i] (', " o ` con ${...})."""
    q = src[i]
    i += 1
    while i < len(src):
        c = src[i]
        if q == "`" and c == "$" and i + 1 < len(src) and src[i + 1] == "{":
            prof = 1
            i += 2
            while i < len(src) and prof:
                if src[i] in "\"'`":
                    i = _saltar_cadena(src, i)
                    continue
                if src[i] == "{":
                    prof += 1
                elif src[i] == "}":
                    prof -= 1
                i += 1
            continue
        if c == "\\":
            i += 2
            continue
        if c == q:
            return i + 1
        i += 1
    return i


def _llamadas(src, nombre):
    """Lista de listas de argumentos crudos de cada `nombre(...)` en src."""
    out = []
    for m in re.finditer(r"(?<!function )(?<![\w$])" + nombre + r"\s*\(", src):
        args, buf, i, prof = [], [], m.end(), 1
        while i < len(src):
            c = src[i]
            if c in "\"'`":
                j = _saltar_cadena(src, i)
                buf.append(src[i:j])
                i = j
                continue
            if c in "([{":
                prof += 1
            elif c in ")]}":
                prof -= 1
                if prof == 0:
                    args.append("".join(buf))
                    break
            if c == "," and prof == 1:
                args.append("".join(buf))
                buf = []
                i += 1
                continue
            buf.append(c)
            i += 1
        out.append(args)
    return out


def _regla_de_logbloqueo(llamadas):
    """(literales, dinámicas) en posición de regla (4.º arg) de logBloqueo."""
    literales, dinamicas = set(), set()
    for args in llamadas:
        assert len(args) >= 4, "logBloqueo con menos de 4 args: %r" % (args,)
        regla = args[3].strip()
        m = re.fullmatch(r'"([^"]*)"', regla)
        if m:
            assert _FORMA_REGLA.fullmatch(m.group(1)), \
                "regla con forma inesperada en logBloqueo: %r" % (regla,)
            literales.add(m.group(1))
        else:
            assert re.fullmatch(r"[\w$.]+", regla), \
                "regla no literal ni referencia simple: %r" % (regla,)
            dinamicas.add(regla)
    return literales, dinamicas


def _nombres_git_rules(src):
    """Nombres del segundo elemento de cada entrada de GIT_RULES."""
    m = re.search(r"const GIT_RULES = \[(.*?)\n\];", src, re.DOTALL)
    assert m, "no se encontró el bloque GIT_RULES"
    nombres = set(re.findall(r'"([^"]+)"', m.group(1)))
    assert nombres and all(_FORMA_REGLA.fullmatch(n) for n in nombres), \
        "GIT_RULES con nombres inesperados: %r" % sorted(nombres)
    return nombres


def reglas_emitidas_por_js(guard=None, shell=None):
    """Nombres de regla que emiten los dos JS (parseo estático, sin node)."""
    if guard is None:
        with open(GUARD_JS, encoding="utf-8") as f:
            guard = f.read()
    if shell is None:
        with open(SHELL_JS, encoding="utf-8") as f:
            shell = f.read()
    with open(REGLAS_JS, encoding="utf-8") as f:
        reglas = f.read()
    literales_g, dinamicas_g = _regla_de_logbloqueo(_llamadas(guard, "logBloqueo"))
    literales_s, dinamicas_s = _regla_de_logbloqueo(_llamadas(shell, "logBloqueo"))
    # GUARD-COMUN-HARNESS: las reglas de shell se movieron a reglas_shell.js;
    # `merge-directo-po` es solo auditoría de una excepción permitida, no un bloqueo.
    literales_r, dinamicas_r = _regla_de_logbloqueo(_llamadas(reglas, "logBloqueo"))
    literales_r.discard("merge-directo-po")
    literales_s |= literales_r
    dinamicas = dinamicas_g | dinamicas_s | dinamicas_r
    assert dinamicas <= _DINAMICAS_PERMITIDAS, \
        "emisión dinámica nueva sin declarar: %s" % sorted(dinamicas)
    emitidas = (literales_g | literales_s
                | set(re.findall(r'regla\s*:\s*"([^"]+)"', guard))
                | set(re.findall(r'regla\s*:\s*"([^"]+)"', reglas))
                | _nombres_git_rules(reglas))
    assert all(_FORMA_REGLA.fullmatch(r) for r in emitidas)
    if re.search(r"function logError[\s\S]*?error-plugin", guard):
        emitidas.add("error-plugin")
    return emitidas


def comparar(emitidas, catalogo):
    """Falla en cualquier dirección: sobra en JS o sobra en el catálogo."""
    emitidas, catalogo = set(emitidas), set(catalogo)
    assert emitidas == catalogo, (
        "sincronía JS↔Python rota: solo emiten los JS %s; "
        "solo trae el catálogo %s" % (
            sorted(emitidas - catalogo), sorted(catalogo - emitidas)))


def funciones_enforce(src):
    """Nombre y cuerpo de cada `export function enforce*` en src."""
    inicios = [(m.group(1), m.start())
               for m in re.finditer(r"export function (enforce\w+)\(", src)]
    return [(nombre, src[i: inicios[k + 1][1] if k + 1 < len(inicios) else len(src)])
            for k, (nombre, i) in enumerate(inicios)]


class ExtraccionTest(unittest.TestCase):
    """El extractor estático ve lo que los JS emiten (corre siempre)."""

    def test_encuentra_los_dos_js(self):
        self.assertTrue(os.path.isfile(GUARD_JS), GUARD_JS)
        self.assertTrue(os.path.isfile(SHELL_JS), SHELL_JS)
        self.assertTrue(reglas_emitidas_por_js())

    def test_cada_enforce_emite_regla_literal(self):
        with open(SHELL_JS, encoding="utf-8") as f:
            shell = f.read()
        with open(REGLAS_JS, encoding="utf-8") as f:
            reglas = f.read()
        funciones = funciones_enforce(shell)
        self.assertTrue(funciones, "sin funciones enforce* en shell_guard.js")
        for nombre, cuerpo in funciones:
            literales, _ = _regla_de_logbloqueo(_llamadas(cuerpo, "logBloqueo"))
            self.assertTrue(literales, "%s emite sin regla literal" % nombre)
        # GUARD-COMUN-HARNESS: las reglas de shell ahora emiten desde reglas_shell.js.
        for nombre, cuerpo in funciones_enforce(reglas):
            literales, _ = _regla_de_logbloqueo(_llamadas(cuerpo, "logBloqueo"))
            self.assertTrue(literales, "%s emite sin regla literal" % nombre)


class SyncReglasTest(unittest.TestCase):
    """El candado: JS y catálogo coinciden en ambas direcciones."""

    def test_iguales_en_ambas_direcciones(self):
        emitidas = reglas_emitidas_por_js()
        catalogo = set(firmas.REGLAS_GUARD)
        comparar(emitidas, catalogo)
        self.assertEqual(emitidas, catalogo)

    def test_candado_dispara_si_js_agrega_regla(self):
        with self.assertRaises(AssertionError):
            comparar(reglas_emitidas_por_js() | {"regla-ficticia-sync"},
                      set(firmas.REGLAS_GUARD))

    def test_candado_dispara_si_catalogo_agrega_regla(self):
        with self.assertRaises(AssertionError):
            comparar(reglas_emitidas_por_js(),
                      set(firmas.REGLAS_GUARD) | {"regla-ficticia-sync"})


if __name__ == "__main__":
    unittest.main()
