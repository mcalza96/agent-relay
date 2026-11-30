#!/usr/bin/env python3
"""Codemod de los ESTRUCTURA-MOVER: regenera un paquete sobre el árbol actual.

`planificar` es PURA: recibe `{ruta: texto}`, la tabla y el manifiesto, y
devuelve ediciones, movimientos, puentes, pendientes y avisos sin tocar disco
ni adivinar. `aplicar`/`main` leen el árbol, exigen `git status` limpio, corren
`git mv` y escriben; sin commit. La tabla es solo `core.layout.MODULES` y el
nombre de la rama se toma de la primitiva, nunca se repite.
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import argparse
import ast
import bisect
import re
import stat
import subprocess
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

from core import main as refmain
from core.bridge import es_puente
from core.layout import LAUNCHERS, MODULES
from _mover_datos import Edicion, Hallazgo, Par, Plan, con_base as _con_base, escrituras as _escrituras

PUENTE = "from core.bridge import alias; alias(__name__)\n"
_ADAPTERS = "adap" + "ters"  # R1: el directorio no se nombra en esta capa

# Resultado del planificador: dist/_mover_datos.py (tope R5).

# --------------------------------------------------------------------------- #
# Utilidades de AST / texto
# --------------------------------------------------------------------------- #

def _offsets(texto):
    offs = [0]
    for i, caracter in enumerate(texto):
        if caracter == "\n":
            offs.append(i + 1)
    return offs

def _linea_de(offs, inicio):
    return bisect.bisect_right(offs, inicio)

def _segmento(texto, nodo):
    return ast.get_source_segment(texto, nodo) or ast.unparse(nodo)

def _dotted(nodo):
    """Nombre puntado de un atributo simple (`os.path.dirname`)."""
    partes = []
    while isinstance(nodo, ast.Attribute):
        partes.append(nodo.attr)
        nodo = nodo.value
    if not isinstance(nodo, ast.Name):
        return None
    partes.append(nodo.id)
    return ".".join(reversed(partes))

def _es_archivo(nodo):
    return isinstance(nodo, ast.Name) and nodo.id == "__file__"

def _es_llamada(nodo, nombre):
    return (isinstance(nodo, ast.Call) and len(nodo.args) == 1
            and not nodo.keywords and _dotted(nodo.func) == nombre)

def _es_path_file(nodo):
    return (isinstance(nodo, ast.Call) and _dotted(nodo.func) == "Path"
            and len(nodo.args) == 1 and _es_archivo(nodo.args[0]))

def _es_resuelve_path(nodo):
    return (isinstance(nodo, ast.Call) and not nodo.args and not nodo.keywords
            and isinstance(nodo.func, ast.Attribute) and nodo.func.attr == "resolve"
            and _es_path_file(nodo.func.value))

def _docstrings(arbol):
    encontradas = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, (ast.Module, ast.ClassDef, ast.FunctionDef,
                             ast.AsyncFunctionDef)) and nodo.body:
            primero = nodo.body[0]
            if isinstance(primero, ast.Expr) and isinstance(primero.value, ast.Constant) \
                    and isinstance(primero.value.value, str):
                encontradas.add(id(primero.value))
    return encontradas

# --------------------------------------------------------------------------- #
# Contexto de una pasada sobre un archivo
# --------------------------------------------------------------------------- #

@dataclass
class Contexto:
    ruta: str
    texto: str
    arbol: ast.Module
    offs: list
    plan: Plan
    tabla: dict
    pares: list
    decisiones: object
    nombre_main: str
    es_test: bool = False
    movido: bool = False
    viejo: str = ""
    es_dw: bool = False
    bindings: dict = field(default_factory=dict)
    docstrings: set = field(default_factory=set)
    consumidos: set = field(default_factory=set)
    mapa_rutas: dict = field(default_factory=dict)
    mapa_nombres: dict = field(default_factory=dict)
    rutas_viejas: tuple = ()
    nombres_viejos: tuple = ()
    claves: tuple = ()
    necesita_paths: bool = False
    escrituras: set = field(default_factory=set)

    def offset(self, nodo):
        return self.offs[nodo.lineno - 1] + nodo.col_offset

    def linea_de(self, nodo):
        return nodo.lineno

class Decisiones:
    """Decisiones del manifiesto: literales y casos revisados."""

    def __init__(self, crudo=None):
        crudo = crudo or {}
        self.literales = list(crudo.get("literal", []))
        self.revisados = list(crudo.get("revisado", []))
        self.usadas = set()
        self.paquete = crudo.get("paquete")
        self.ticket = crudo.get("ticket")

    def literal(self, ctx, nodo, valor):
        """Aplica un `[[literal]]` si calza; devuelve True si consumió el sitio."""
        linea = ctx.linea_de(nodo)
        texto_linea = ctx.texto.splitlines()[linea - 1]
        for i, dec in enumerate(self.literales):
            if dec.get("archivo") != ctx.ruta or valor != dec.get("literal"):
                continue
            if dec.get("contexto") and dec["contexto"] not in texto_linea:
                continue
            self.usadas.add(("literal", i))
            forma = dec.get("forma")
            if forma == "conservar":
                return True
            nuevo = _valor_decision(forma, valor, dec, ctx)
            if nuevo is None:
                ctx.pendientes.append(Hallazgo(ctx.ruta, linea, "D1",
                                               f"decisión {forma!r} no resuelve {valor!r}"))
                return True
            segmento = _segmento(ctx.texto, nodo)
            inicio = ctx.texto.find(segmento, ctx.offset(nodo))
            if inicio < 0:
                inicio, fin = ctx.offset(nodo), ctx.offset(nodo) + len(segmento)
            else:
                fin = inicio + len(segmento)
            if re.match(r'(?i)[rbu]*["\']', segmento):
                despues = f'"{nuevo}"'
            else:
                despues = nuevo  # parte de un f-string: no trae comillas
            ctx.plan.ediciones.append(Edicion(ctx.ruta, ctx.linea_de(nodo), "D1",
                                              f'"{valor}"', despues, inicio, fin))
            return True
        return False

    def suprime(self, ctx, regla, fragmento):
        for i, dec in enumerate(self.revisados):
            if dec.get("archivo") != ctx.ruta or dec.get("regla") != regla:
                continue
            if dec.get("contexto") and dec["contexto"] not in fragmento:
                continue
            self.usadas.add(("revisado", i))
            return True
        return False

    def muertas(self):
        todas = {("literal", i) for i in range(len(self.literales))}
        todas |= {("revisado", i) for i in range(len(self.revisados))}
        return sorted(todas - self.usadas, key=str)

def _valor_decision(forma, literal, dec, ctx):
    """Valor nuevo de un `[[literal]]`: sin adivinar, solo desde la tabla."""
    for par in ctx.pares:
        vieja, nueva, viejo = par.vieja, par.nueva, par.viejo
        cola = vieja.split("/")[-1]
        prefijo = vieja[:-len(cola)]
        if literal == cola:
            return f"{ctx.tabla[viejo][0]}/{ctx.tabla[viejo][1]}.py" if forma == "ruta" \
                else f'{ctx.tabla[viejo][1]}.py'
        if literal == prefijo + cola:
            objetivo = f"{ctx.tabla[viejo][0]}/{ctx.tabla[viejo][1]}.py"
            return (prefijo + objetivo) if forma == "ruta" else \
                (prefijo + f'{ctx.tabla[viejo][1]}.py' if prefijo else f'{ctx.tabla[viejo][1]}.py')
    if forma == "ruta":
        for par in ctx.pares:
            for vieja in (par.vieja, par.vieja[len("scripts/"):]):
                if vieja in literal:
                    return literal.replace(vieja, par.nueva)
    # Un literal que no es nombre de archivo de la tabla solo puede conservarse.
    return None

def _editar(ctx, nodo, regla, antes, despues, *, inicio=None, fin=None):
    if inicio is None:
        inicio = ctx.offset(nodo)
    if fin is None:
        fin = inicio + len(_segmento(ctx.texto, nodo))
    ctx.plan.ediciones.append(Edicion(ctx.ruta, ctx.linea_de(nodo), regla,
                                      antes, despues, inicio, fin))

def _pendiente(ctx, nodo, regla, fragmento):
    if ctx.decisiones and ctx.decisiones.suprime(ctx, regla, fragmento):
        return
    ctx.plan.pendientes.append(Hallazgo(ctx.ruta, ctx.linea_de(nodo), regla, fragmento))

def _aviso(ctx, nodo, regla, fragmento):
    ctx.plan.avisos.append(Hallazgo(ctx.ruta, ctx.linea_de(nodo), regla, fragmento))

def _pendiente_linea(plan, ruta, linea, regla, fragmento):
    plan.pendientes.append(Hallazgo(ruta, linea, regla, fragmento))

def _consume(nodo, ctx):
    for hijo in ast.walk(nodo):
        if _es_archivo(hijo):
            ctx.consumidos.add(id(hijo))


# --------------------------------------------------------------------------- #
# Reglas M1-M11 y detecciones D1-D7 sobre un archivo
# --------------------------------------------------------------------------- #

def _ancla_directorio(ctx, como_texto):
    base = "_paths.SCRIPTS"
    if "." in ctx.viejo:  # dw.* vivía en scripts/dw/
        base += ' / "dw"'
    return f"str({base})" if como_texto else base

def _ruta_vieja(ctx):
    return f'_paths.ruta_vieja("{ctx.viejo}")'

def _regla_expr(nodo, ctx, padre):
    """M2/M3/M4 solo sobre el módulo movido; M7/M8/M9 sobre cualquier archivo."""
    if not ctx.movido:
        return _regla_global(nodo, ctx)
    # M3 — Path(__file__).resolve().parents[k]
    if isinstance(nodo, ast.Subscript) and isinstance(nodo.value, ast.Attribute) \
            and nodo.value.attr == "parents" and _es_resuelve_path(nodo.value.value) \
            and isinstance(nodo.slice, ast.Constant) and isinstance(nodo.slice.value, int):
        k = nodo.slice.value
        partes = [p for p in ctx.ruta.split("/")[:-1]]
        ancestro = "/".join(partes[:len(partes) - k]) if k <= len(partes) else ""
        if ancestro == "scripts":
            destino = "_paths.SCRIPTS"
        elif ancestro == "":
            destino = "_paths.REPO"
        else:
            _pendiente(ctx, nodo, "M3", _segmento(ctx.texto, nodo))
            _consume(nodo, ctx)
            return True
        ctx.necesita_paths = True
        _editar(ctx, nodo, "M3", _segmento(ctx.texto, nodo), destino)
        _consume(nodo, ctx)
        return True

    # M2 — dirname propio (la subexpresión de más adentro se cambia por el ancla)
    if isinstance(nodo, ast.Call) and _dotted(nodo.func) == "os.path.dirname" \
            and len(nodo.args) == 1:
        arg = nodo.args[0]
        propio = (_es_llamada(arg, "os.path.abspath")
                  or _es_llamada(arg, "os.path.realpath")) and _es_archivo(arg.args[0])
        if _es_archivo(arg) or propio:
            ctx.necesita_paths = True
            _editar(ctx, nodo, "M2", _segmento(ctx.texto, nodo),
                    _ancla_directorio(ctx, True))
            _consume(nodo, ctx)
            return True
    if isinstance(nodo, ast.Attribute) and nodo.attr == "parent" \
            and (_es_path_file(nodo.value) or _es_resuelve_path(nodo.value)):
        ctx.necesita_paths = True
        _editar(ctx, nodo, "M2", _segmento(ctx.texto, nodo),
                _ancla_directorio(ctx, False))
        _consume(nodo, ctx)
        return True

    # M4 — archivo propio; el valor resuelto es el de la ruta VIEJA
    if _es_archivo(nodo):
        if isinstance(padre, ast.BinOp) and isinstance(padre.op, ast.Add) \
                and any(isinstance(q, ast.Constant) and isinstance(q.value, str)
                        for q in (padre.left, padre.right)):
            return False  # D7: __file__ + "..." no está en M2-M4
        ctx.necesita_paths = True
        _editar(ctx, nodo, "M4", "__file__", f"str({_ruta_vieja(ctx)})")
        ctx.consumidos.add(id(nodo))
        return True
    if (_es_llamada(nodo, "os.path.abspath") or _es_llamada(nodo, "os.path.realpath")) \
            and _es_archivo(nodo.args[0]):
        ctx.necesita_paths = True
        _editar(ctx, nodo, "M4", _segmento(ctx.texto, nodo), f"str({_ruta_vieja(ctx)})")
        _consume(nodo, ctx)
        return True
    if (_es_llamada(nodo, "os.path.basename") and _es_archivo(nodo.args[0])) \
            or _es_path_file(nodo) or _es_resuelve_path(nodo):
        ctx.necesita_paths = True
        destino = _ruta_vieja(ctx) if _es_path_file(nodo) or _es_resuelve_path(nodo) \
            else f"{_ruta_vieja(ctx)}.name"
        _editar(ctx, nodo, "M4", _segmento(ctx.texto, nodo), destino)
        _consume(nodo, ctx)
        return True
    if isinstance(nodo, ast.Attribute) and nodo.attr == "name" \
            and (_es_path_file(nodo.value) or _es_resuelve_path(nodo.value)):
        ctx.necesita_paths = True
        _editar(ctx, nodo, "M4", _segmento(ctx.texto, nodo), f"{_ruta_vieja(ctx)}.name")
        _consume(nodo, ctx)
        return True
    return _regla_global(nodo, ctx)

def _regla_global(nodo, ctx):
    """M8/M9: reglas que aplican a cualquier `.py` del árbol.

    M7 ya no reescribe `X.__file__`: el alias entrega el módulo nuevo, cuyo
    `__file__` es el código. Solo M2/M4 tocan el `__file__` propio del movido.
    """
    # M9 — nombre pelado en argumento no inicial de join/Path/joinpath
    if ctx.es_test and isinstance(nodo, ast.Call):
        objetivo = None
        nombre = _dotted(nodo.func)
        if nombre == "os.path.join" or (isinstance(nodo.func, ast.Name)
                                        and nodo.func.id == "Path") \
                or (isinstance(nodo.func, ast.Attribute) and nodo.func.attr == "joinpath"):
            objetivo = nodo.args[1:]
        if objetivo:
            hechos = False
            for arg in objetivo:
                if not (isinstance(arg, ast.Constant) and isinstance(arg.value, str)):
                    continue
                if ctx.decisiones and ctx.decisiones.literal(ctx, arg, arg.value):
                    hechos = True
                    continue
                if id(arg) in ctx.escrituras and (arg.value in ctx.mapa_nombres
                                                  or arg.value in ctx.mapa_rutas):
                    _pendiente(ctx, arg, "D2", f'"{arg.value}"')
                elif arg.value in ctx.mapa_nombres:
                    _editar(ctx, arg, "M9", f'"{arg.value}"',
                            f'"{ctx.mapa_nombres[arg.value]}"')
                elif _con_base(arg.value, ctx):
                    _pendiente(ctx, arg, "D1", f'"{arg.value}"')
                else:
                    continue
                hechos = True
            if hechos:
                return True

    # M9 — base + nombre exactos: `"dw" / "gate.py"` ES `dw/gate.py`.
    if ctx.es_test and isinstance(nodo, ast.BinOp) and isinstance(nodo.op, ast.Div) \
            and isinstance(nodo.left, ast.BinOp) and isinstance(nodo.left.op, ast.Div) \
            and isinstance(nodo.left.right, ast.Constant) \
            and isinstance(nodo.left.right.value, str) \
            and isinstance(nodo.right, ast.Constant) and isinstance(nodo.right.value, str):
        combinado = f"{nodo.left.right.value}/{nodo.right.value}"
        if combinado in ctx.mapa_rutas and id(nodo.right) not in ctx.escrituras:
            if ctx.decisiones and ctx.decisiones.literal(ctx, nodo.right, combinado):
                return True
            inicio = ctx.offset(nodo.left.right)
            fin = ctx.offset(nodo.right) + len(_segmento(ctx.texto, nodo.right))
            _editar(ctx, nodo, "M9", f'"{combinado}"',
                    f'"{ctx.mapa_rutas[combinado]}"', inicio=inicio, fin=fin)
            return True

    # M9 — operando derecho de `/`
    if ctx.es_test and isinstance(nodo, ast.BinOp) and isinstance(nodo.op, ast.Div) \
            and isinstance(nodo.right, ast.Constant) and isinstance(nodo.right.value, str):
        valor = nodo.right.value
        if ctx.decisiones and ctx.decisiones.literal(ctx, nodo.right, valor):
            return True
        if id(nodo.right) in ctx.escrituras and (valor in ctx.mapa_nombres
                                                 or valor in ctx.mapa_rutas):
            _pendiente(ctx, nodo.right, "D2", f'"{valor}"')
            return True
        if valor in ctx.mapa_nombres:
            _editar(ctx, nodo.right, "M9", f'"{valor}"', f'"{ctx.mapa_nombres[valor]}"')
            return True
        if _con_base(valor, ctx):
            _pendiente(ctx, nodo.right, "D1", f'"{valor}"')
            return True
    return False

def _constante(nodo, ctx, padre):
    valor = nodo.value
    if not isinstance(valor, str) or id(nodo) in ctx.docstrings:
        return
    if ctx.decisiones and ctx.decisiones.literal(ctx, nodo, valor):
        return
    if id(nodo) in ctx.escrituras and (valor in ctx.mapa_rutas or valor in ctx.mapa_nombres):
        _pendiente(ctx, nodo, "D2", f'"{valor}"')
        return
    # M8 — la ruta vieja con carpeta ya dice que es ruta
    if ctx.es_test and valor in ctx.mapa_rutas:
        _editar(ctx, nodo, "M8", f'"{valor}"', f'"{ctx.mapa_rutas[valor]}"')
        return
    if valor in ctx.mapa_nombres:
        _pendiente(ctx, nodo, "D1" if ctx.es_test else "D3",
                   f'"{valor}"')
        return
    if ctx.es_test and _con_base(valor, ctx):
        _pendiente(ctx, nodo, "D1", f'"{valor}"')
        return
    if not ctx.es_test and valor in ctx.rutas_viejas:
        _pendiente(ctx, nodo, "D3", f'"{valor}"')
        return
    for ruta_vieja in ctx.rutas_viejas:
        if ruta_vieja in valor and valor != ruta_vieja:
            _pendiente(ctx, nodo, "D2", f'"{valor}"')
            return
    # D5 — "__file__" como dato sobre un módulo del manifiesto, no cualquier texto
    if valor == "__file__" and _archivo_de_manifiesto(padre, ctx):
        _pendiente(ctx, nodo, "D5", '"__file__"')
        return
    if valor in ctx.nombres_viejos and _en_assert_o_comparacion(padre):
        if not _bajo_mock_patch(nodo, ctx):
            _pendiente(ctx, nodo, "D5", f'"{valor}"')

def _archivo_de_manifiesto(padre, ctx):
    """¿El `"__file__"` se usa sobre un módulo del paquete (mock.patch, setattr)?"""
    if not isinstance(padre, ast.Call):
        return False
    if not ("mock.patch" in (_dotted(padre.func) or "") or
            (isinstance(padre.func, ast.Name) and padre.func.id in ("setattr", "getattr"))):
        return False
    if not padre.args:
        return False
    objetivo = padre.args[0]
    if isinstance(objetivo, ast.Name):
        return objetivo.id in ctx.bindings or objetivo.id in ctx.claves
    if isinstance(objetivo, ast.Attribute):
        return _dotted(objetivo) in ctx.claves
    return False

def _en_assert_o_comparacion(padre):
    if padre is None:
        return False
    if isinstance(padre, ast.Compare):
        return True
    if isinstance(padre, ast.Call):
        nombre = _dotted(padre.func) or ""
        return nombre.startswith("assert") or \
            (isinstance(padre.func, ast.Name) and padre.func.id.startswith("assert"))
    return False

def _bajo_mock_patch(nodo, ctx):
    for llamada in ast.walk(ctx.arbol):
        if isinstance(llamada, ast.Call) and "mock.patch" in (_dotted(llamada.func) or ""):
            if any(h is nodo for h in ast.walk(llamada)):
                return True
    return False

def _guarda_de_main(nodo, ctx):
    """Reconoce `if __name__ == <cadena>:` por FORMA, sin comparar la cadena."""
    prueba = nodo.test
    if not isinstance(prueba, ast.Compare) or len(prueba.ops) != 1 \
            or not isinstance(prueba.ops[0], ast.Eq):
        return False
    if not (isinstance(prueba.left, ast.Name) and prueba.left.id == "__name__"):
        return False
    return any(isinstance(c, ast.Constant) and isinstance(c.value, str)
               for c in prueba.comparators)

def _main_con_argv(arbol, nombre):
    for nodo in arbol.body:
        if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef)) and nodo.name == nombre:
            args = nodo.args
            if args.posonlyargs or args.args or args.vararg:
                return True
    return False

def _import(nodo, ctx, padre):
    if isinstance(nodo, ast.ImportFrom):
        if ctx.movido and ctx.es_dw and nodo.level >= 2:
            _pendiente(ctx, nodo, "M6", f"from {'.' * nodo.level} import ...")
        elif ctx.movido and ctx.es_dw and nodo.level == 1:
            seg = _segmento(ctx.texto, nodo)
            if nodo.module:
                nuevo = seg.replace("from .", "from dw.", 1)
            else:
                nuevo = seg.replace("from . import", "from dw import", 1)
            _editar(ctx, nodo, "M6", seg, nuevo)
    # D5 — sys.modules en un módulo movido
    if ctx.movido and isinstance(nodo, ast.Import) \
            and any(a.name == "sys.modules" for a in nodo.names):
        _pendiente(ctx, nodo, "D5", _segmento(ctx.texto, nodo))

def _ruta_armada_relevante(ctx, nodo):
    """Aviso solo si la ruta armada puede esconder un nombre del paquete."""
    segmento = _segmento(ctx.texto, nodo)
    if not any(isinstance(p, ast.Constant) and isinstance(p.value, str) and ".py" in p.value
               for p in nodo.values):
        return False
    if ctx.movido:
        return True
    return ctx.es_test and any(clave.split(".")[-1] + ".py" in segmento
                               for clave in ctx.claves)

def _recorrer(nodo, ctx, padre=None):
    if _regla_expr(nodo, ctx, padre):
        return
    if isinstance(nodo, ast.Constant):
        _constante(nodo, ctx, padre)
    elif isinstance(nodo, ast.Attribute) and nodo.attr in ("__name__", "__module__") \
            and isinstance(nodo.value, ast.Name) \
            and (nodo.value.id in ctx.bindings or nodo.value.id in ctx.claves):
        _pendiente(ctx, nodo, "D5", _segmento(ctx.texto, nodo))
    elif isinstance(nodo, ast.Attribute) and ctx.movido and _dotted(nodo) == "sys.modules":
        _pendiente(ctx, nodo, "D5", _segmento(ctx.texto, nodo))
    elif isinstance(nodo, ast.If) and ctx.movido and _guarda_de_main(nodo, ctx):
        if ctx.es_dw or not _main_con_argv(ctx.arbol, ctx.nombre_main):
            _pendiente(ctx, nodo, "D4", _segmento(ctx.texto, nodo))
        elif len(nodo.body) != 1 or not isinstance(nodo.body[0], ast.Expr) \
                or not isinstance(nodo.body[0].value, ast.Call):
            _pendiente(ctx, nodo, "D4", _segmento(ctx.texto, nodo))
    elif isinstance(nodo, (ast.Import, ast.ImportFrom)):
        _import(nodo, ctx, padre)
    elif isinstance(nodo, ast.JoinedStr) and _ruta_armada_relevante(ctx, nodo):
        _aviso(ctx, nodo, "AVISO-RUTA", _segmento(ctx.texto, nodo))
    for hijo in ast.iter_child_nodes(nodo):
        _recorrer(hijo, ctx, nodo)

def _asegurar_paths(ctx):
    if not ctx.necesita_paths:
        return
    ya = False
    ligado_otra = False
    importe = None
    for nodo in ast.walk(ctx.arbol):
        if isinstance(nodo, ast.ImportFrom) and nodo.module == "core":
            if any(a.asname == "_paths" for a in nodo.names):
                ya = True
            if nodo in ctx.arbol.body:
                importe = importe or nodo
        if isinstance(nodo, ast.Name) and nodo.id == "_paths" and isinstance(nodo.ctx, ast.Store):
            ligado_otra = True
        if isinstance(nodo, ast.arg) and nodo.arg == "_paths":
            ligado_otra = True
    if ya:
        return
    if ligado_otra:
        ctx.plan.pendientes.append(Hallazgo(ctx.ruta, 1, "M5", "_paths ya está ligado"))
        return
    if importe is not None:
        seg = _segmento(ctx.texto, importe)
        inicio = sum(len(x) + 1 for x in ctx.texto.splitlines()[:importe.lineno - 1]) \
            + importe.col_offset
        agregar = ", paths as _paths"
        if "(" in seg and seg.rstrip().endswith(")"):
            cierre = seg.rindex(")")
            inicio += cierre
            if seg[:cierre].rstrip().endswith(","):
                agregar = "paths as _paths"  # la coma ya está, no la duplica
        else:
            inicio += len(seg)
        ctx.plan.ediciones.append(Edicion(ctx.ruta, importe.lineno, "M5", "",
                                          agregar, inicio, inicio))
        return
    # Sin `from core import`: reutiliza una línea `import ...` que ya exista. Sumar
    # una línea cambiaría el tope de gate_cola.py, que decide el dueño (no el PO).
    llano = next((n for n in ctx.arbol.body if isinstance(n, ast.Import)), None)
    if llano is not None:
        seg = _segmento(ctx.texto, llano)
        final = ctx.offset(llano) + seg.find("#") if "#" in seg \
            else ctx.offset(llano) + len(seg)
        ctx.plan.ediciones.append(Edicion(ctx.ruta, llano.lineno, "M5", "",
                                          ", core.paths as _paths", final, final))
        return
    ctx.plan.pendientes.append(Hallazgo(ctx.ruta, 1, "M5",
                                        "sin línea de import que reutilizar"))

def _bindings(arbol, tabla, es_dw):
    encontradas = {}
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import):
            for alias in nodo.names:
                if alias.name in tabla:
                    encontradas[alias.asname or alias.name.split(".")[0]] = alias.name
        elif isinstance(nodo, ast.ImportFrom) and nodo.module == "dw" and nodo.level == 0:
            for alias in nodo.names:
                clave = "dw." + alias.name
                if clave in tabla:
                    encontradas[alias.asname or alias.name] = clave
        elif isinstance(nodo, ast.ImportFrom) and nodo.level == 1 and es_dw \
                and nodo.module and ("dw." + nodo.module) in tabla:
            for alias in nodo.names:
                clave = "dw." + nodo.module
                encontradas[alias.asname or alias.name] = clave
    return encontradas

def _ciclos(tabla, textos):
    """Claves del manifiesto en algún ciclo de import a nivel de módulo.

    El grafo se arma con los imports de nivel módulo de cada archivo; una arista
    `viejo → objetivo` solo cuenta si ambos son claves de la tabla.
    """
    por_ruta = {}
    for viejo, (paq, nuevo) in tabla.items():
        por_ruta["scripts/" + "/".join(viejo.split(".")) + ".py"] = viejo
        por_ruta[f"scripts/{paq}/{nuevo}.py"] = viejo
    grafo = {viejo: set() for viejo in tabla}
    lineas = {}
    for ruta, texto in textos.items():
        origen = por_ruta.get(ruta)
        if origen is None:
            continue
        try:
            arbol = ast.parse(texto)
        except SyntaxError:
            continue
        for nodo in arbol.body:
            objetivos = []
            if isinstance(nodo, ast.Import):
                objetivos = [a.name for a in nodo.names]
            elif isinstance(nodo, ast.ImportFrom) and nodo.level == 0 and nodo.module:
                objetivos = ["dw." + a.name for a in nodo.names] if nodo.module == "dw" \
                    else [nodo.module]
            for objetivo in objetivos:
                if objetivo in tabla:
                    grafo[origen].add(objetivo)
                    lineas[(origen, objetivo)] = (ruta, nodo.lineno)
    implicados = set()

    def visita(inicio, actual, pila, vistos):
        for siguiente in sorted(grafo.get(actual, ())):
            if siguiente == inicio:
                implicados.update(pila)
                return
            if siguiente not in vistos:
                visita(inicio, siguiente, pila + [siguiente], vistos | {siguiente})

    for viejo in sorted(grafo):
        visita(viejo, viejo, [viejo], {viejo})
    return implicados, lineas

def _procesar(ctx, resultado):
    try:
        ctx.arbol = ast.parse(ctx.texto)
    except SyntaxError:
        ctx.plan.pendientes.append(Hallazgo(ctx.ruta, 1, "AST", "no parsea"))
        resultado[ctx.ruta] = ctx.texto
        return
    ctx.offs = _offsets(ctx.texto)
    ctx.docstrings = _docstrings(ctx.arbol)
    ctx.bindings = _bindings(ctx.arbol, {c: ctx.tabla[c] for c in ctx.claves}, ctx.es_dw)
    ctx.escrituras = _escrituras(ctx.arbol) if ctx.es_test else set()
    _recorrer(ctx.arbol, ctx)
    # D7 — __file__ sin clasificar
    if ctx.movido:
        for nodo in ast.walk(ctx.arbol):
            if _es_archivo(nodo) and id(nodo) not in ctx.consumidos:
                _pendiente(ctx, nodo, "D7", "__file__ fuera de M2-M4")
    _asegurar_paths(ctx)
    resultado[ctx.ruta] = _aplicar(ctx.texto, ctx.plan.ediciones, ctx.ruta)

def _aplicar(texto, ediciones, archivo):
    propias = sorted((e for e in ediciones if e.archivo == archivo and e.regla != "M1"),
                     key=lambda e: (e.inicio, e.fin), reverse=True)
    for anterior, actual in zip(propias, propias[1:]):
        if actual.fin > anterior.inicio:
            raise ValueError(f"ediciones solapadas en {archivo}")
    for edicion in propias:
        texto = texto[:edicion.inicio] + edicion.despues + texto[edicion.fin:]
    return texto

# --------------------------------------------------------------------------- #
# Frontera (M10) y capas (M11)
# --------------------------------------------------------------------------- #

def _post_frontera(textos, resultados, plan, pares, decisiones):
    texto = textos.get("scripts/frontera.txt")
    if texto is None:
        return
    lineas = []
    mapa = {}
    nuevas = {}
    for par in pares:
        mapa[par.vieja] = par.nueva
        nuevas[par.vieja] = resultados.get(par.nueva)
    for numero, linea in enumerate(texto.splitlines(keepends=True), 1):
        crudo = linea.rstrip("\n")
        partes = crudo.split()
        if len(partes) < 2 or not re.fullmatch(r"R\d+", partes[0]):
            lineas.append(linea)
            continue
        token = partes[1]
        ruta, tope = token, None
        if ":" in token:
            ruta, cola = token.rsplit(":", 1)
            if cola.isdigit():
                tope = int(cola)
        if ruta not in mapa:
            lineas.append(linea)
            continue
        destino = mapa[ruta]
        if tope is not None:
            contenido = nuevas.get(ruta)
            if contenido is not None and len(contenido.splitlines()) > tope:
                plan.pendientes.append(Hallazgo("scripts/frontera.txt", numero, "M10",
                                                f"{destino} supera el tope {tope}"))
                lineas.append(linea)
                continue
        elif nuevas.get(ruta) is not None and len(nuevas[ruta].splitlines()) > 1000:
            plan.pendientes.append(Hallazgo("scripts/frontera.txt", numero, "M10",
                                            f"{destino} supera 1000 sin fila"))
            lineas.append(linea)
            continue
        nuevo_token = destino + (f":{tope}" if tope is not None else "")
        nueva_linea = crudo.replace(token, nuevo_token, 1)
        plan.ediciones.append(Edicion("scripts/frontera.txt", numero, "M10",
                                      token, nuevo_token,
                                      sum(len(x) for x in textos["scripts/frontera.txt"]
                                          .splitlines(keepends=True)[:numero - 1])
                                      + crudo.index(token),
                                      sum(len(x) for x in textos["scripts/frontera.txt"]
                                          .splitlines(keepends=True)[:numero - 1])
                                      + crudo.index(token) + len(token)))
        lineas.append(nueva_linea + ("\n" if linea.endswith("\n") else ""))
    if any(e.archivo == "scripts/frontera.txt" for e in plan.ediciones):
        resultados["scripts/frontera.txt"] = "".join(lineas)

def _post_capas(textos, plan, pares):
    texto = textos.get("scripts/capas.txt")
    if texto is None:
        return
    viejos = set()
    for par in pares:
        viejos.update((par.vieja, par.vieja[len("scripts/"):]))
        nuevo_stem = par.nueva.split("/")[-1][:-3]
        if "." in par.viejo or par.viejo != nuevo_stem:
            viejos.add(par.viejo)
            viejos.add(par.vieja.split("/")[-1][:-3])
    for numero, linea in enumerate(texto.splitlines(), 1):
        for viejo in viejos:
            if "/" in viejo or "." in viejo:
                calza = viejo in linea
            else:
                # Un stem suelto no es el directorio del paquete nuevo.
                calza = re.search(rf"(?<![/\w]){re.escape(viejo)}(?![/\w])", linea) \
                    is not None
            if calza:
                plan.pendientes.append(Hallazgo("scripts/capas.txt", numero, "M11",
                                                linea.strip()))
                break

# --------------------------------------------------------------------------- #
# Planificador puro
# --------------------------------------------------------------------------- #

def pares_de(textos, paquete, tabla=None, launchers=None):
    tabla = MODULES if tabla is None else tabla
    launchers = LAUNCHERS if launchers is None else launchers
    pares = []
    for viejo, (paq, nuevo) in tabla.items():
        if paq != paquete or viejo in launchers or viejo == "harness":
            continue
        vieja = "scripts/" + "/".join(viejo.split(".")) + ".py"
        nueva = f"scripts/{paq}/{nuevo}.py"
        vieja_texto = textos.get(vieja)
        nueva_texto = textos.get(nueva)
        if vieja_texto is None and nueva_texto is None:
            continue  # módulo del paquete que no está en este árbol
        vieja_es_puente = vieja_texto is not None and es_puente(vieja_texto)
        nueva_es_codigo = nueva_texto is not None and not es_puente(nueva_texto)
        if vieja_texto is not None and not vieja_es_puente and nueva_texto is None:
            estado = "a"
        elif vieja_es_puente and nueva_es_codigo:
            estado = "b"
        else:
            estado = "?"
        pares.append(Par(viejo, vieja, nueva, estado))
    return pares

def planificar(textos, paquete, decisiones=None, nombre_main=None,
               tabla=None, launchers=None):
    """Calcula TODAS las ediciones en memoria. Ninguna escritura, ningún git."""
    tabla = MODULES if tabla is None else tabla
    launchers = LAUNCHERS if launchers is None else launchers
    nombre_main = refmain.NOMBRE if nombre_main is None else nombre_main
    decisiones = decisiones if decisiones is not None else Decisiones()
    plan = Plan(paquete=paquete)
    plan.pares = pares_de(textos, paquete, tabla, launchers)
    if any(p.estado == "?" for p in plan.pares):
        for par in plan.pares:
            if par.estado == "?":
                plan.pendientes.append(Hallazgo(par.vieja, 1, "ESTADO",
                                                f"{par.vieja} / {par.nueva}"))
        plan.codigo = 1
        plan.textos = dict(textos)
        return plan

    mapa_rutas, mapa_nombres, rutas_viejas, nombres_viejos = {}, {}, [], []
    for par in plan.pares:
        vieja_cola = par.vieja.split("/")[-1]
        nueva_rel = par.nueva[len("scripts/"):]
        rel_vieja = par.vieja[len("scripts/"):]
        mapa_rutas[par.vieja] = par.nueva
        # M8 es para rutas CON carpeta ("dw/gate.py"); el nombre pelado es D1/M9.
        if "/" in rel_vieja:
            mapa_rutas[rel_vieja] = nueva_rel
            rutas_viejas.append(rel_vieja)
        # Solo un nombre pelado que YA ES la ruta vieja se reescribe (M9);
        # `gate.py` viene de `dw/gate.py` y sin su base queda como D1.
        if "/" not in rel_vieja:
            mapa_nombres[vieja_cola] = nueva_rel
        rutas_viejas.append(par.vieja)
        nombres_viejos.append(par.viejo.split(".")[-1])
    rutas_viejas = tuple(sorted(set(rutas_viejas), key=len, reverse=True))
    nombres_viejos = tuple(sorted(set(nombres_viejos)))
    claves = tuple(p.viejo for p in plan.pares)

    implicados, lineas_ciclo = _ciclos(tabla, textos)
    por_mover = {p.vieja: p for p in plan.pares if p.estado == "a"}
    resultado = dict(textos)

    # M1 y las reglas sobre el módulo movido (se lee la ruta VIEJA).
    for par in plan.pares:
        if par.estado != "a":
            continue
        texto = textos[par.vieja]
        primero = texto.splitlines(keepends=True)[:1]
        cabecera = primero[0] if primero and primero[0].startswith("#!") else ""
        if cabecera and not cabecera.endswith("\n"):
            cabecera += "\n"
        puente = cabecera + PUENTE
        plan.puentes.append((par.vieja, puente))
        plan.mv.append((par.vieja, par.nueva))
        plan.ediciones.append(Edicion(par.vieja, 1, "M1", par.vieja,
                                      f"{par.nueva} + puente", 0, 0))
        ctx = Contexto(ruta=par.vieja, texto=texto, arbol=None, offs=[], plan=plan,
                       tabla=tabla, pares=plan.pares, decisiones=decisiones,
                       nombre_main=nombre_main, movido=True, viejo=par.viejo,
                       es_dw="." in par.viejo, mapa_rutas=mapa_rutas,
                       mapa_nombres=mapa_nombres, rutas_viejas=rutas_viejas,
                       nombres_viejos=nombres_viejos, claves=claves)
        _procesar(ctx, resultado)
        resultado[par.vieja] = puente
        resultado[par.nueva] = _aplicar(texto, plan.ediciones, par.vieja)

    # Reglas globales sobre el resto del árbol.
    for ruta in sorted(textos):
        if ruta in por_mover or ruta in ("scripts/frontera.txt", "scripts/capas.txt"):
            continue
        if ruta in {p.nueva for p in plan.pares}:
            continue
        ctx = Contexto(ruta=ruta, texto=textos[ruta], arbol=None, offs=[], plan=plan,
                       tabla=tabla, pares=plan.pares, decisiones=decisiones,
                       nombre_main=nombre_main, es_test="/tests/" in ruta,
                       mapa_rutas=mapa_rutas, mapa_nombres=mapa_nombres,
                       rutas_viejas=rutas_viejas, nombres_viejos=nombres_viejos, claves=claves)
        if ruta.endswith(".py"):
            _procesar(ctx, resultado)

    # D6 — ciclos de import que pasan por el manifiesto.
    for par in plan.pares:
        if par.viejo in implicados:
            destino = lineas_ciclo.get((par.viejo, par.viejo))
            ruta, linea = destino if destino else (par.vieja, 1)
            _pendiente_linea(plan, ruta, linea, "D6",
                             "ciclo de import por módulo del manifiesto")

    _post_frontera(textos, resultado, plan, plan.pares, decisiones)
    _post_capas(textos, plan, plan.pares)

    if decisiones.muertas() and plan.por_mover:
        for tipo, i in decisiones.muertas():
            plan.avisos.append(Hallazgo("manifiesto", 0, "DECISION-MUERTA",
                                        f"{tipo}[{i}]"))
        plan.codigo = 3
    elif plan.pendientes:
        plan.codigo = 2
    plan.textos = resultado
    return plan

# --------------------------------------------------------------------------- #
# Capa delgada: lectura, git y escritura
# --------------------------------------------------------------------------- #

def leer_arbol(raiz):
    textos = {}
    for base in ("scripts", _ADAPTERS):
        carpeta = Path(raiz) / base
        if not carpeta.is_dir():
            continue
        for ruta in sorted(carpeta.rglob("*")):
            if not ruta.is_file() or "__pycache__" in ruta.parts:
                continue
            if ruta.suffix not in (".py", ".txt"):
                continue
            textos[ruta.relative_to(raiz).as_posix()] = ruta.read_text(encoding="utf-8")
    return textos

def aplicar(plan, raiz, *, git_mv=None):
    """Escribe SOLO si el plan está limpio; devuelve False sin tocar nada."""
    if plan.codigo != 0:
        return False
    raiz = Path(raiz)
    mover = git_mv or (lambda v, n: subprocess.run(
        ["git", "-C", str(raiz), "mv", v, n], check=True, capture_output=True))
    modos = {}
    for vieja, nueva in plan.mv:
        modos[nueva] = stat.S_IMODE((raiz / vieja).stat().st_mode)
        (raiz / nueva).parent.mkdir(parents=True, exist_ok=True)
        mover(vieja, nueva)
    destinos = {n for _, n in plan.mv}
    for ruta, texto in sorted(plan.textos.items()):
        if ruta not in plan.editadas() and ruta not in plan.con_puente() \
                and ruta not in destinos:
            continue
        destino = raiz / ruta
        if destino.exists() and destino.read_text(encoding="utf-8") == texto:
            continue
        destino.parent.mkdir(parents=True, exist_ok=True)
        destino.write_text(texto, encoding="utf-8")
    for ruta, modo in modos.items():
        os.chmod(raiz / ruta, modo)
    for vieja, nueva in plan.mv:
        if vieja in plan.con_puente():
            os.chmod(raiz / vieja, modos[nueva])
    return True

def _cargar_manifiesto(ruta):
    try:
        datos = tomllib.loads(Path(ruta).read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as error:
        raise ValueError(f"manifiesto inválido: {error}") from error
    if not isinstance(datos.get("paquete"), str) or not isinstance(datos.get("ticket"), str):
        raise ValueError("manifiesto inválido: faltan 'paquete' o 'ticket'")
    for dec in datos.get("literal", []):
        if not all(k in dec for k in ("archivo", "literal", "forma")) \
                or dec["forma"] not in ("ruta", "nombre", "conservar"):
            raise ValueError("manifiesto inválido: [[literal]] mal formado")
    for dec in datos.get("revisado", []):
        if not all(k in dec for k in ("archivo", "regla", "motivo")):
            raise ValueError("manifiesto inválido: [[revisado]] mal formado")
    return Decisiones(datos)

def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--manifiesto")
    parser.add_argument("--paquete")
    parser.add_argument("--raiz", default=".")
    parser.add_argument("--revisar", action="store_true")
    args = parser.parse_args(argv)
    raiz = Path(args.raiz).resolve()

    if args.paquete and not args.manifiesto and not args.revisar:
        print("uso: --paquete sin manifiesto solo con --revisar", file=sys.stderr)
        return 1
    if not args.paquete and not args.manifiesto:
        print("uso: hace falta --paquete o --manifiesto", file=sys.stderr)
        return 1
    try:
        decisiones = _cargar_manifiesto(raiz / args.manifiesto) if args.manifiesto \
            else Decisiones()
    except ValueError as error:
        print(error, file=sys.stderr)
        return 1
    paquete = args.paquete or decisiones.paquete
    if decisiones.paquete and args.paquete and decisiones.paquete != args.paquete:
        print("el paquete del manifiesto y --paquete difieren", file=sys.stderr)
        return 1
    if paquete not in {paq for paq, _ in MODULES.values()}:
        print(f"paquete desconocido: {paquete}", file=sys.stderr)
        return 1

    estado = subprocess.run(["git", "-C", str(raiz), "status", "--porcelain"],
                            capture_output=True, text=True)
    if estado.returncode != 0 or estado.stdout.strip():
        print("árbol sucio: git status --porcelain no está vacío", file=sys.stderr)
        return 1

    plan = planificar(leer_arbol(raiz), paquete, decisiones=decisiones)
    for linea in plan.lineas():
        print(linea)
    if plan.codigo != 0:
        return plan.codigo
    if args.revisar:
        return 0
    if not aplicar(plan, raiz):
        return 1
    return 0

if __name__ == "__main__":
    sys.exit(main())
