#!/usr/bin/env python3
"""Reglas X1-X8 del modo retiro (R5). Reutiliza `Plan`/`Edicion` de `_mover_datos`.

`planificar_retiro` es PURA: recibe `{ruta: texto}`, no toca disco ni llama a
git. Las reglas X5/D5/D6 se apoyan en el recorrido de `mover` (se importa dentro
de la función para no cerrar un ciclo); X1-X4 y X6-X8 son nuevas. Ninguna regla
agrega líneas: X1 reescribe alias en sitio, X2/X3/X4/X8 cambian cadenas y X7
solo borra filas de `frontera.txt`. X8 cierra las citas que X1-X5 no alcanzan.
"""
from __future__ import annotations

import ast
import re
import subprocess
from pathlib import Path

from core.bridge import destino_de, es_puente
from core.layout import ENTRADAS, LAUNCHERS, MODULES
from _mover_datos import Decisiones, Edicion, Hallazgo, Par, Plan, _segmento

_PARCHE = {"mock.patch", "patch.object", "patch", "unittest.mock.patch",
           "unittest.mock.patch.object"}
_IMPORT_DINAMICO = {"importlib.import_module", "__import__"}
_BASENAME = {"os.path.basename", "basename"}


def _dotted(nodo):
    partes = []
    while isinstance(nodo, ast.Attribute):
        partes.append(nodo.attr)
        nodo = nodo.value
    if not isinstance(nodo, ast.Name):
        return None
    partes.append(nodo.id)
    return ".".join(reversed(partes))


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


def pares_de_retiro(textos, paquete, tabla=None, launchers=None, entradas=None):
    """Pares en (b) se retiran; (a) se saltan; (?) sigue saliendo 1.

    `LAUNCHERS ∪ ENTRADAS` entran en (b) para reescribir importadores, pero no
    se borran. `install` (lanzador que quedó como código) no tiene estado de
    puente: se salta sin ensuciar el retiro con un (?) ajeno.
    """
    tabla = MODULES if tabla is None else tabla
    launchers = LAUNCHERS if launchers is None else launchers
    entradas = ENTRADAS if entradas is None else entradas
    pares = []
    for viejo, (paq, nuevo) in tabla.items():
        if paquete is not None and paq != paquete:
            continue
        vieja = "scripts/" + "/".join(viejo.split(".")) + ".py"
        nueva = f"scripts/{paq}/{nuevo}.py"
        vieja_texto = textos.get(vieja)
        nueva_texto = textos.get(nueva)
        if vieja_texto is None and nueva_texto is None:
            continue
        vieja_es_puente = vieja_texto is not None and es_puente(vieja_texto)
        nueva_es_codigo = nueva_texto is not None and not es_puente(nueva_texto)
        if vieja_es_puente and nueva_es_codigo:
            estado = "b"
        elif vieja_texto is None and nueva_es_codigo:
            estado = "r"  # ya retirado: el plan siguiente no tiene nada que hacer
        elif vieja_texto is not None and not vieja_es_puente and nueva_texto is None:
            estado = "a"
        else:
            estado = "?"
        if viejo in launchers or viejo in entradas:
            if estado not in ("b", "r"):
                continue  # el archivo queda; no es un puente retirable
        pares.append(Par(viejo, vieja, nueva, estado))
    return pares


def _mapas(pares, tabla):
    """Nombre viejo → destino importable, nombre `dw` → destino, ruta → destino."""
    por_nombre, por_dw, por_ruta = {}, {}, {}
    for par in pares:
        destino = destino_de(par.viejo, tabla)
        por_nombre[par.viejo] = destino
        if par.viejo.startswith("dw."):
            por_dw[par.viejo[3:]] = destino
        por_ruta[par.viejo] = destino
    return por_nombre, por_dw, por_ruta


def _mapas_rutas(pares):
    """Mapas de literales que alimentan M8/M9/D1/D2/D3 (X5)."""
    mapa_rutas, mapa_nombres, rutas_viejas, nombres_viejos = {}, {}, [], []
    for par in pares:
        cola = par.vieja.split("/")[-1]
        nueva_rel = par.nueva[len("scripts/"):]
        rel_vieja = par.vieja[len("scripts/"):]
        mapa_rutas[par.vieja] = par.nueva
        if "/" in rel_vieja:
            mapa_rutas[rel_vieja] = nueva_rel
            rutas_viejas.append(rel_vieja)
        if "/" not in rel_vieja:
            mapa_nombres[cola] = nueva_rel
        rutas_viejas.append(par.vieja)
        nombres_viejos.append(par.viejo.split(".")[-1])
    return (mapa_rutas, mapa_nombres,
            tuple(sorted(set(rutas_viejas), key=len, reverse=True)),
            tuple(sorted(set(nombres_viejos))))


def _x1_imports(ctx, por_nombre, por_dw, ast):
    """X1: imports al nombre viejo, sin agregar líneas y conservando el alias."""
    for nodo in ast.walk(ctx.arbol):
        if isinstance(nodo, ast.Import):
            for alias in nodo.names:
                if alias.name.startswith("dw.") and alias.name[3:] in por_dw:
                    _pendiente(ctx, nodo, "X1", _segmento(ctx.texto, nodo))
                elif alias.name in por_nombre:
                    local = alias.asname or alias.name
                    reemplazo = f"{por_nombre[alias.name]} as {local}"
                    _editar(ctx, alias, "X1", _segmento(ctx.texto, alias), reemplazo)
        elif isinstance(nodo, ast.ImportFrom) and (
                nodo.level == 0 or (nodo.level == 1
                                    and ctx.ruta.startswith("scripts/dw/"))):
            base = nodo.module
            if nodo.level == 1:
                base = "dw" if base is None else "dw." + base
            if base == "dw":
                # B3: cada nombre de `from dw import a, b` (y de los relativos
                # de los tres módulos de `dw/` que sobreviven) se convierte en
                # un `from paquete import nuevo as local` que X1 ya resuelve.
                # Los nombres que siguen en `dw/` se conservan en su sitio.
                if not any(a.name in por_dw for a in nodo.names):
                    continue
                cambios = []
                for alias in nodo.names:
                    local = alias.asname or alias.name
                    destino = por_dw.get(alias.name)
                    if destino is None:
                        cambios.append(f"from dw import {alias.name} as {local}")
                        continue
                    paquete, nombre = destino.rsplit(".", 1)
                    cambios.append(f"from {paquete} import {nombre} as {local}")
                _editar(ctx, nodo, "X1", _segmento(ctx.texto, nodo),
                        "; ".join(cambios))
            elif base in por_nombre:
                inicio = ctx.texto.find(base, ctx.offset(nodo))
                if inicio < 0:
                    inicio = ctx.offset(nodo)
                _editar(ctx, nodo, "X1", base, por_nombre[base],
                        inicio=inicio, fin=inicio + len(base))
            # `from dw.X import ...` con `dw.X` fuera del plan nombra un módulo
            # que sobrevive: no se toca ni se marca PENDIENTE.


def _x2_patch(ctx, por_nombre, ast, vivos=()):
    """X2: solo el objetivo de `patch` con prefijo de puente retirado.

    M-92265: el segundo argumento de `patch.object` es un NOMBRE DE ATRIBUTO
    del objeto parcheado, no un módulo; y un objetivo cuyo prefijo es una
    entrada fija (`gestion`, `inbox`, ...) sigue vivo como puente. Ninguno de
    los dos se reescribe. `patch("gate_cola.X")` sí: `gate_cola` se borra.
    """
    vivos = set(vivos)
    for nodo in ast.walk(ctx.arbol):
        if not isinstance(nodo, ast.Call):
            continue
        nombre = _dotted(nodo.func) or ""
        if nombre == "patch.object" or nombre.endswith(".patch.object"):
            continue  # objeto y atributo: nunca un módulo
        if nombre not in _PARCHE or not nodo.args:
            continue
        arg = nodo.args[0]  # solo el objetivo; el resto son valores
        if not (isinstance(arg, ast.Constant) and isinstance(arg.value, str)):
            continue
        for viejo in sorted(por_nombre, key=len, reverse=True):
            if viejo in vivos:
                continue
            if arg.value == viejo or arg.value.startswith(viejo + "."):
                nuevo = por_nombre[viejo] + arg.value[len(viejo):]
                _editar(ctx, arg, "X2", f'"{arg.value}"', f'"{nuevo}"')
                break


def _x3_dinamico(ctx, por_nombre, ast):
    """X3: `importlib.import_module`/`__import__` literales; cadena armada → PENDIENTE."""
    for nodo in ast.walk(ctx.arbol):
        if not isinstance(nodo, ast.Call) or not nodo.args:
            continue
        if (_dotted(nodo.func) or "") not in _IMPORT_DINAMICO:
            continue
        arg = nodo.args[0]
        if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
            if arg.value in por_nombre:
                _editar(ctx, arg, "X3", f'"{arg.value}"', f'"{por_nombre[arg.value]}"')
        elif isinstance(arg, ast.BinOp) and isinstance(arg.op, ast.Add):
            armado = "".join(h.value for h in ast.walk(arg)
                             if isinstance(h, ast.Constant) and isinstance(h.value, str))
            if armado in por_nombre:
                _pendiente(ctx, arg, "X3", _segmento(ctx.texto, arg))


def _x4_ruta(ctx, por_ruta, ast, vivos=()):
    """X4: `ruta_vieja` de un par retirado → `ruta_nueva`, o constante en `.name`/basename.

    Las entradas fijas (`LAUNCHERS ∪ ENTRADAS`) no se reescriben: su archivo
    de la raíz queda, así que `ruta_vieja(clave)` sigue siendo correcto.
    """
    vivos = set(vivos)

    def caminar(nodo, anc=()):
        if isinstance(nodo, ast.Call) and _dotted(nodo.func) == "_paths.ruta_vieja" \
                and nodo.args and isinstance(nodo.args[0], ast.Constant) \
                and nodo.args[0].value in por_ruta:
            viejo = nodo.args[0].value
            if viejo not in vivos:
                cola = viejo.split(".")[-1] + ".py"
                objetivo = next((a for a in reversed(anc)
                                 if (isinstance(a, ast.Attribute) and a.attr == "name")
                                 or (isinstance(a, ast.Call)
                                     and _dotted(a.func) in _BASENAME)), None)
                if objetivo is None:
                    destino = f'_paths.ruta_nueva("{viejo}")'
                    inicio = ctx.offset(nodo)
                    fin = inicio + len(_segmento(ctx.texto, nodo))
                else:
                    destino = f'"{cola}"'
                    inicio = ctx.offset(objetivo)
                    fin = inicio + len(_segmento(ctx.texto, objetivo))
                _editar(ctx, nodo, "X4", _segmento(ctx.texto, nodo), destino,
                        inicio=inicio, fin=fin)
                return
        for hijo in ast.iter_child_nodes(nodo):
            caminar(hijo, anc + (nodo,))
    caminar(ctx.arbol)


_X8_COMIENZA = re.compile(r'(?i)[rbu]*["\']')
_X8_KW = {"target", "name"}


def _mapas_x8(borrar, tabla):
    """Solo pares con puente borrado: nombre → destino, ruta → canónica, ya canónicos."""
    completos, rutas, canonicos = {}, {}, set()
    for par in borrar:
        destino = destino_de(par.viejo, tabla)
        completos[par.viejo] = destino
        rel_vieja = par.vieja[len("scripts/"):]
        nueva_rel = par.nueva[len("scripts/"):]
        rutas[par.vieja] = par.nueva
        rutas[rel_vieja] = nueva_rel
        if "/" not in rel_vieja:
            rutas[par.vieja.split("/")[-1]] = nueva_rel
        canonicos.update((destino, nueva_rel, par.nueva))
    return completos, rutas, canonicos


def _x8_valor(valor, completos, rutas, canonicos):
    """Cadena → canónico; None si no nombra el retiro (nada ajeno se toca)."""
    if valor in rutas:
        return rutas[valor]
    if valor in completos:
        return completos[valor]
    if "." not in valor or valor in canonicos:
        return None
    partes = valor.split(".")
    claves = sorted(completos, key=lambda c: (-len(c.split(".")), -len(c)))
    salida, i, tocados = [], 0, 0
    while i < len(partes):
        canon = next((c for c in canonicos
                      if c.count(".") + 1 <= len(partes) - i
                      and partes[i:i + c.count(".") + 1] == c.split(".")), None)
        if canon:
            salida.extend(canon.split("."))
            i += canon.count(".") + 1
            continue
        for clave in claves:
            trozos = clave.split(".")
            if partes[i:i + len(trozos)] == trozos:
                salida.append(completos[clave])
                i += len(trozos)
                tocados += 1
                break
        else:
            salida.append(partes[i])
            i += 1
    return ".".join(salida) if tocados else None


def _x8_conservado(decisiones, ctx, nodo, valor):
    """Un `[[literal]]` con forma «conservar» manda: X8 no lo reescribe."""
    if decisiones is None:
        return False
    lineas = ctx.texto.splitlines()
    linea = ctx.linea_de(nodo)
    frag = lineas[linea - 1] if 0 < linea <= len(lineas) else ""
    for dec in decisiones.literales:
        if dec.get("archivo") != ctx.ruta or dec.get("literal") != valor:
            continue
        if dec.get("contexto") and dec["contexto"] not in frag:
            continue
        if dec.get("forma") == "conservar":
            return True
    return False


def _x8_vivo(valor, textos, borrados):
    """M-92265: ¿la cadena nombra un archivo que SIGUE existiendo? No se toca.

    Cubre las rutas relativas de `adapters/` (`"lanzar.py"`, `"wake.py"`) y
    las fixtures que leen un archivo real: si el archivo sobrevive al retiro,
    la cadena es un dato, no una cita a un puente. Un puente borrado sí se
    reescribe, aunque siga presente en el árbol de entrada.
    """
    if not ("/" in valor or valor.endswith(".py")):
        return False
    cola = valor.rsplit("/", 1)[-1]
    for ruta in textos:
        if ruta in borrados:
            continue
        if ruta == valor or ruta.endswith("/" + valor) or ruta.rsplit("/", 1)[-1] == cola:
            return True
    return False


def _x8_cadenas(ctx, completos, rutas, canonicos, decisiones, textos=(), borrados=()):
    """X8: nombres de módulo retirado y rutas de puente borrado en cadenas.

    Solo el argumento directo (o `target=`/`name=`) de patch e import por cadena,
    más las rutas literales. Nada de atributos ni literales anidados. Cita a
    X1-X4/X5: si otra regla ya editó el segmento, X8 no lo toca. Emite `EDIT`
    como X1, sin PENDIENTEs y sin shim de compatibilidad.
    """
    ocupados = [(e.inicio, e.fin) for e in ctx.plan.ediciones]
    objetivos = set()
    for llamada in ast.walk(ctx.arbol):
        if not isinstance(llamada, ast.Call):
            continue
        if (_dotted(llamada.func) or "") not in _PARCHE | _IMPORT_DINAMICO:
            continue
        directos = llamada.args[:1] + [kw.value for kw in llamada.keywords
                                      if kw.arg in _X8_KW]
        for arg in directos:
            if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                objetivos.add(id(arg))
    for nodo in ast.walk(ctx.arbol):
        if not isinstance(nodo, ast.Constant) or not isinstance(nodo.value, str):
            continue
        valor = nodo.value
        if id(nodo) not in objetivos and valor not in rutas:
            continue
        if id(nodo) in getattr(ctx, "docstrings", ()) \
                or id(nodo) in getattr(ctx, "escrituras", ()):
            continue
        if _x8_conservado(decisiones, ctx, nodo, valor):
            continue
        if _x8_vivo(valor, textos, borrados):
            continue
        inicio = ctx.offset(nodo)
        segmento = _segmento(ctx.texto, nodo)
        fin = inicio + len(segmento)
        if not _X8_COMIENZA.match(segmento):
            continue
        if any(inicio < e_fin and e_inicio < fin for e_inicio, e_fin in ocupados):
            continue
        nuevo = _x8_valor(valor, completos, rutas, canonicos)
        if nuevo is None or nuevo == valor:
            continue
        _editar(ctx, nodo, "X8", f'"{valor}"', f'"{nuevo}"', inicio=inicio, fin=fin)
        ocupados.append((inicio, fin))


def _decision_no_py(decisiones, ruta, texto, linea, valor):
    """Un `[[literal]]`/`[[revisado]]` decide una cita en un archivo no `.py`."""
    if decisiones is None:
        return False
    lineas = texto.splitlines()
    frag = lineas[linea - 1] if 0 < linea <= len(lineas) else ""
    for lista, clave in ((decisiones.literales, "literal"),
                         (decisiones.revisados, "revisado")):
        for i, dec in enumerate(lista):
            if dec.get("archivo") != ruta:
                continue
            if clave == "literal" and dec.get("literal") != valor:
                continue
            if clave == "revisado" and dec.get("regla") != "X6":
                continue
            if dec.get("contexto") and dec["contexto"] not in frag:
                continue
            decisiones.usadas.add((clave, i))
            return True
    return False


def _x6_no_py(textos, pares, decisiones, plan):
    """X6: cada cita de una ruta retirada en no-`.py` sale como PENDIENTE."""
    tokens = set()
    for par in pares:
        if par.estado != "b":
            continue
        cola = par.vieja.split("/")[-1][:-3]
        tokens.update((cola + ".py", par.vieja, par.vieja[len("scripts/"):]))
        if "." in par.viejo:
            tokens.add("dw/" + cola + ".py")
    for ruta in sorted(textos):
        # El manifiesto de decisiones NOMBRA rutas por diseño: es el archivo que
        # las decide, no una cita que haya que reescribir ni un pendiente.
        if ruta.endswith(".py") or ruta.endswith(".toml") \
                or ruta in ("scripts/frontera.txt", "scripts/capas.txt"):
            continue
        texto = textos[ruta]
        vistos = set()
        for token in sorted(tokens, key=len, reverse=True):
            patron = r"(?<![A-Za-z0-9_/])" + re.escape(token) + r"(?![A-Za-z0-9_])"
            for hallazgo in re.finditer(patron, texto):
                linea = texto.count("\n", 0, hallazgo.start()) + 1
                if (token, linea) in vistos:
                    continue
                vistos.add((token, linea))
                if _decision_no_py(decisiones, ruta, texto, linea, token):
                    continue
                plan.pendientes.append(Hallazgo(ruta, linea, "X6", token))


def _x7_frontera_capas(textos, resultado, plan, borrar, decisiones):
    """X7: borra filas de frontera con rutas retiradas; capas solo se verifica."""
    borrados = {p.vieja for p in borrar}
    borrados |= {p.vieja[len("scripts/"):] for p in borrar}
    texto = textos.get("scripts/frontera.txt")
    if texto is not None:
        lineas, desplazamiento = [], 0
        for numero, crudo in enumerate(texto.splitlines(keepends=True), 1):
            partes = crudo.split()
            ruta = partes[1].split(":", 1)[0] if len(partes) > 1 and \
                re.fullmatch(r"R\d+", partes[0]) else None
            if ruta in borrados:
                inicio, fin = desplazamiento, desplazamiento + len(crudo)
                plan.ediciones.append(Edicion("scripts/frontera.txt", numero, "X7",
                                              ruta, "", inicio, fin))
            else:
                lineas.append(crudo)
            desplazamiento += len(crudo)
        if any(e.archivo == "scripts/frontera.txt" for e in plan.ediciones):
            resultado["scripts/frontera.txt"] = "".join(lineas)
    capas = textos.get("scripts/capas.txt")
    if capas is not None:
        viejos = set()
        for par in borrar:
            viejos.update((par.vieja, par.vieja[len("scripts/"):]))
            viejos.add(par.viejo)
        for numero, linea in enumerate(capas.splitlines(), 1):
            if any(v in linea for v in viejos):
                if decisiones and decisiones.suprime(
                        _Ctx("scripts/capas.txt", capas, plan), "X7", linea):
                    continue
                plan.pendientes.append(Hallazgo("scripts/capas.txt", numero, "X7",
                                                linea.strip()))


class _Ctx:
    """Contexto mínimo para `Decisiones.suprime` sobre un archivo sin AST."""
    ruta = ""
    texto = ""

    def __init__(self, ruta, texto, plan):
        self.ruta, self.texto, self.plan = ruta, texto, plan

    def linea_de(self, _nodo):
        return 1


def planificar_retiro(textos, paquete=None, decisiones=None, tabla=None,
                      launchers=None, entradas=None, nombre_main=None):
    """Calcula el plan del retiro sin git, sin disco y sin borrar nada."""
    import mover as M
    tabla = MODULES if tabla is None else tabla
    launchers = LAUNCHERS if launchers is None else launchers
    entradas = ENTRADAS if entradas is None else entradas
    decisiones = decisiones if decisiones is not None else Decisiones()
    nombre_main = M.refmain.NOMBRE if nombre_main is None else nombre_main
    plan = Plan(paquete=paquete or "*")
    plan.pares = pares_de_retiro(textos, paquete, tabla, launchers, entradas)
    ambiguos = [p for p in plan.pares if p.estado == "?"]
    if ambiguos:
        for par in ambiguos:
            plan.pendientes.append(Hallazgo(par.vieja, 1, "ESTADO",
                                            f"{par.vieja} / {par.nueva}"))
        plan.codigo = 1
        plan.textos = dict(textos)
        return plan

    borrar = [p for p in plan.pares if p.estado == "b"
              and p.viejo not in launchers and p.viejo not in entradas]
    plan.borrados = [p.vieja for p in borrar]
    mapa_rutas, mapa_nombres, rutas_viejas, nombres_viejos = _mapas_rutas(plan.pares)
    por_nombre, por_dw, por_ruta = _mapas(plan.pares, tabla)
    completos_x8, rutas_x8, canonicos_x8 = _mapas_x8(borrar, tabla)
    claves = tuple(p.viejo for p in plan.pares)
    resultado = {r: t for r, t in textos.items() if r not in plan.borrados}

    for ruta in sorted(textos):
        if ruta in plan.borrados or not ruta.endswith(".py") \
                or ruta in ("scripts/frontera.txt", "scripts/capas.txt"):
            continue
        ctx = M.Contexto(ruta=ruta, texto=textos[ruta], arbol=None, offs=[], plan=plan,
                         tabla=tabla, pares=plan.pares, decisiones=decisiones,
                         nombre_main=nombre_main, es_test="/tests/" in ruta,
                         mapa_rutas=mapa_rutas, mapa_nombres=mapa_nombres,
                         rutas_viejas=rutas_viejas, nombres_viejos=nombres_viejos,
                         claves=claves)
        M._procesar(ctx, resultado)  # X5 (M8/M9/D1/D2/D3) y D5, sin cambio
        _x1_imports(ctx, por_nombre, por_dw, ast)
        fijas = tuple(launchers) + tuple(entradas)
        _x2_patch(ctx, por_nombre, ast, fijas)
        _x3_dinamico(ctx, por_nombre, ast)
        _x4_ruta(ctx, por_ruta, ast, fijas)
        _x8_cadenas(ctx, completos_x8, rutas_x8, canonicos_x8, decisiones,
                    textos, set(plan.borrados))
        resultado[ruta] = M._aplicar(ctx.texto, ctx.plan.ediciones, ruta)

    implicados, lineas_ciclo = M._ciclos(tabla, textos)  # D6, sin cambio
    for par in plan.pares:
        if par.viejo in implicados:
            destino = lineas_ciclo.get((par.viejo, par.viejo))
            ruta, linea = destino if destino else (par.vieja, 1)
            if decisiones.suprime(_Ctx(ruta, textos.get(ruta, ""), plan), "D6", "ciclo"):
                continue
            plan.pendientes.append(Hallazgo(ruta, linea, "D6",
                                            "ciclo de import por módulo del manifiesto"))

    _x7_frontera_capas(textos, resultado, plan, borrar, decisiones)
    _x6_no_py(textos, plan.pares, decisiones, plan)
    for tipo, i in decisiones.muertas():
        plan.avisos.append(Hallazgo("manifiesto", 0, "DECISION-MUERTA", f"{tipo}[{i}]"))
    if plan.pendientes:
        plan.codigo = 2
    plan.textos = resultado
    return plan


def combinar(plan_mover, decisiones, tabla, launchers, entradas, nombre_main):
    """`retirar = true`: el mismo plan mueve y retira, sin dejar puente."""
    plan = planificar_retiro(plan_mover.textos, plan_mover.paquete, decisiones,
                             tabla, launchers, entradas, nombre_main)
    plan.mv = list(plan_mover.mv)
    movidas = {vieja for vieja, _ in plan_mover.mv}
    plan.borrados = [r for r in plan.borrados if r not in movidas]
    plan.ediciones = list(plan_mover.ediciones) + plan.ediciones
    plan.pendientes = list(plan_mover.pendientes) + plan.pendientes
    plan.avisos = list(plan_mover.avisos) + plan.avisos
    plan.codigo = plan_mover.codigo or plan.codigo
    plan.puentes = []  # se borran en el mismo comando
    return plan


def leer_no_py(raiz):
    """Archivos versionados no `.py` (X6), tal como los ve `git ls-files`."""
    r = subprocess.run(["git", "-C", str(raiz), "ls-files"],
                       capture_output=True, text=True)
    textos = {}
    if r.returncode != 0:
        return textos
    for ruta in r.stdout.split():
        if ruta.endswith(".py"):
            continue
        try:
            textos[ruta] = (Path(raiz) / ruta).read_text(encoding="utf-8",
                                                        errors="replace")
        except OSError:
            continue
    return textos
