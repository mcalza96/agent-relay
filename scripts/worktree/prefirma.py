"""Prefirma mecánica de una PR: siete chequeos que deciden antes de avisar al PO.

`chequear` es la única entrada: recibe el repo, la base (main) y el head, y
devuelve los hallazgos separados en los que devuelven la PR al PM (`devoluciones`)
y los que solo se citan en el aviso (`avisos`). Ningún chequeo corre suites ni
toca el índice: solo git de lectura y AST sobre los archivos del diff.
"""
from __future__ import annotations

import ast
from collections import Counter
import os
import re
import subprocess

import gate.boundary as frontera
import gate.lock_scan as candados
from core.layout import MODULES
from core.receipt_contract import es_test
from worktree.state import git

ASSERTION = re.compile(r"\b(assert\w*|expect)\s*[.(]|\.should\b|\bassert\s")


# El quinto y el sexto chequeo solo muerden archivos con deuda/tope R5 (o que
# quedan a menos de este margen del tope del núcleo).
MARGEN_TOPE = 50
TOPE_NUCLEO = 1000
_PRIVADO = re.compile(r"\b([a-z_]\w*)\._[a-z]\w*")
_IMPORT_PRIVADO = re.compile(r"\bfrom\s+[\w.]+\s+import\s+([^#\n]+)")
_ARCHIVOS_FRONTERA = ("scripts/capas.txt", "scripts/frontera.txt")


def _texto(project: str, rev: str, ruta: str) -> str | None:
    """Contenido de un archivo en una revisión; None si no existe ahí."""
    try:
        return git(project, "show", f"{rev}:{ruta}")
    except Exception:
        return None


def _diff(project: str, base: str, head: str) -> dict:
    """Added/removed/hunks por archivo del diff neto `base...head`."""
    texto = git(project, "diff", "--unified=3", f"{base}...{head}", "--")
    archivos: dict = {}
    actual = None
    hunk = None
    for linea in texto.splitlines():
        if linea.startswith("diff --git "):
            ruta = linea.split(" b/", 1)[-1]
            actual = archivos.setdefault(ruta, {"added": [], "removed": [], "hunks": []})
            hunk = None
        elif linea.startswith("@@"):
            hunk = ([], [])
            actual["hunks"].append(hunk)
        elif actual is not None:
            if linea.startswith("+") and not linea.startswith("+++"):
                actual["added"].append(linea[1:])
                if hunk is not None:
                    hunk[1].append(linea[1:])
            elif linea.startswith("-") and not linea.startswith("---"):
                actual["removed"].append(linea[1:])
                if hunk is not None:
                    hunk[0].append(linea[1:])
    return archivos


def _ruta_modulo(nombre: str) -> str | None:
    entrada = MODULES.get(nombre)
    if not entrada:
        return None
    paquete, modulo = entrada
    return f"scripts/{paquete}/{modulo}.py" if modulo != "__init__" else f"scripts/{paquete}/__init__.py"


def _alias_modulos(fuente: str) -> dict:
    """alias -> módulo importado, para decidir si `x._y` cruza módulos."""
    alias = {}
    try:
        arbol = ast.parse(fuente)
    except SyntaxError:
        return alias
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import):
            for nombre in nodo.names:
                alias[nombre.asname or nombre.name.split(".")[0]] = nombre.name
        elif isinstance(nodo, ast.ImportFrom) and nodo.module:
            for nombre in nodo.names:
                if nombre.name != "*":
                    alias[nombre.asname or nombre.name] = f"{nodo.module}.{nombre.name}"
    return alias


def _accesos_privados(project: str, base: str, head: str, archivos: dict) -> list[str]:
    """Nombres privados nuevos accedidos desde OTRO módulo (self y el propio, fuera)."""
    hallados = []
    for ruta, datos in archivos.items():
        if not ruta.endswith(".py") or not datos["added"]:
            continue
        fuente = _texto(project, head, ruta) or "\n".join(datos["added"])
        alias = _alias_modulos(fuente)
        for linea in datos["added"]:
            for m in _PRIVADO.finditer(linea):
                nombre = m.group(1)
                if nombre == "self" or nombre not in alias:
                    continue
                destino = _ruta_modulo(alias[nombre])
                if destino is None or destino == ruta:
                    continue
                hallados.append(f"{ruta}: {m.group(0)} (módulo {alias[nombre]} ajeno)")
            if es_test(project, ruta):
                continue  # un test puede importar privados ajenos para probarlos
            for m in _IMPORT_PRIVADO.finditer(linea):
                for nombre in m.group(1).split(","):
                    privado = nombre.strip().strip("() ")
                    if not privado.startswith("_") or privado not in alias:
                        continue
                    resuelto = alias[privado]
                    if "." not in resuelto:
                        continue
                    modulo = resuelto.rsplit(".", 1)[0]
                    destino = _ruta_modulo(modulo)
                    if destino is None or destino == ruta:
                        continue
                    hallados.append(
                        f"{ruta}: from {modulo} import {privado} (módulo {modulo} ajeno)")
    return list(dict.fromkeys(hallados))


def _filas_frontera(archivos: dict) -> list[str]:
    hallados = []
    for ruta in _ARCHIVOS_FRONTERA:
        for linea in archivos.get(ruta, {}).get("added", []):
            if linea.strip() and not linea.lstrip().startswith("#"):
                hallados.append(f"{ruta}: +{linea.strip()}")
    return hallados


def _sentencias_por_linea(arbol: ast.AST) -> dict:
    """(ámbito por nombre, máximo de sentencias en una línea física).

    La compactación también ocurre a nivel de módulo o de clase, no solo
    dentro de un `def`.
    """
    def max_por_linea(ambito, bajar):
        conteo = Counter()
        pendientes = list(ast.iter_child_nodes(ambito))
        while pendientes:
            hijo = pendientes.pop()
            es_ambito = isinstance(hijo, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
            if es_ambito and not bajar:
                continue  # los cuerpos ajenos no cuentan para este ámbito
            if isinstance(hijo, ast.stmt) and not es_ambito:
                linea = getattr(hijo, "lineno", None)
                if linea is not None:
                    conteo[linea] += 1
            pendientes.extend(ast.iter_child_nodes(hijo))
        return max(conteo.values(), default=0)

    ambitos = {}
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Module):
            ambitos["<modulo>"] = max_por_linea(nodo, bajar=False)
        elif isinstance(nodo, ast.ClassDef):
            ambitos[nodo.name] = max_por_linea(nodo, bajar=False)
        elif isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef)):
            ambitos[nodo.name] = max_por_linea(nodo, bajar=True)
    return ambitos


def _deuda_r5(project: str, head: str) -> dict:
    """Topes R5 vigentes en el head, por ruta posix."""
    try:
        deuda = frontera.parse_deuda(git(project, "show", f"{head}:scripts/frontera.txt"))
    except Exception:
        deuda = {}
    return {ruta: int(det) for (reg, ruta, det) in deuda
            if reg == "R5" and det.isdigit()}


def _compactacion(project: str, base: str, head: str, archivos: dict) -> list[str]:
    """Sentencias pegadas en una línea del head que en main estaban separadas."""
    deuda = _deuda_r5(project, head)
    hallados = []
    for ruta, datos in archivos.items():
        if not ruta.endswith(".py") or not datos["added"]:
            continue
        nuevo = _texto(project, head, ruta)
        viejo = _texto(project, base, ruta)
        if not nuevo or not viejo:
            continue
        lineas = len(nuevo.splitlines())
        tope = deuda.get(ruta, TOPE_NUCLEO)
        if ruta not in deuda and lineas < tope - MARGEN_TOPE:
            continue
        try:
            nuevas, viejas = _sentencias_por_linea(ast.parse(nuevo)), _sentencias_por_linea(ast.parse(viejo))
        except SyntaxError:
            continue
        for nombre, maxima in nuevas.items():
            if maxima < 2 or nombre not in viejas or maxima <= viejas[nombre]:
                continue
            hallados.append(f"{ruta} :: {nombre}: {maxima} sentencias por línea "
                            f"(en main: {viejas[nombre]})")
    return hallados


def _lineas_doc(fuente: str) -> int:
    """Líneas de docstring o comentario, sin contarlas dos veces."""
    cubiertas: set[int] = set()
    try:
        arbol = ast.parse(fuente)
    except SyntaxError:
        return sum(1 for l in fuente.splitlines() if l.lstrip().startswith("#"))
    for nodo in ast.walk(arbol):
        if not isinstance(nodo, (ast.Module, ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            continue
        cuerpo = nodo.body[0] if nodo.body else None
        if isinstance(cuerpo, ast.Expr) and isinstance(cuerpo.value, ast.Constant) \
                and isinstance(cuerpo.value.value, str):
            cubiertas.update(range(cuerpo.lineno, cuerpo.end_lineno + 1))
    return len(cubiertas) + sum(1 for i, l in enumerate(fuente.splitlines(), 1)
                                if i not in cubiertas and l.lstrip().startswith("#"))


def _documentacion_borrada(project: str, base: str, head: str, archivos: dict) -> list[str]:
    deuda = _deuda_r5(project, head)
    hallados = []
    for ruta, datos in archivos.items():
        if not ruta.endswith(".py") or not datos["added"]:
            continue
        nuevo = _texto(project, head, ruta)
        viejo = _texto(project, base, ruta)
        if not nuevo or not viejo:
            continue
        tope = deuda.get(ruta, TOPE_NUCLEO)
        if len(nuevo.splitlines()) < tope - MARGEN_TOPE:
            continue
        codigo = sum(1 for l in datos["added"] if l.strip() and not l.lstrip().startswith("#"))
        borradas = _lineas_doc(viejo) - _lineas_doc(nuevo)
        if borradas > 10 and codigo > 0:
            hallados.append(f"{ruta}: {borradas} líneas de documentación borradas "
                            "para caber; mueve el código nuevo a un módulo propio")
    return hallados


def _candados_modificados(archivos: dict, project: str) -> list[str]:
    """Assert de un test que ya existía en main y cambia (no se borra)."""
    avisos = []
    for ruta, datos in archivos.items():
        if not es_test(project, ruta):
            continue
        for viejas, nuevas in datos["hunks"]:
            modificadas = [l.strip() for l in nuevas if ASSERTION.search(l)]
            borradas = [l for l in viejas if ASSERTION.search(l)]
            for linea in modificadas[:len(borradas)]:
                avisos.append(f"{ruta}: {linea}")
    return list(dict.fromkeys(avisos))


def chequear(project: str, base: str, head: str, *, commits=()) -> dict:
    """Corre los siete chequeos sobre `base...head`.

    Devuelve `ok`, `detalles` (una línea por chequeo, para «prefirma: ok»),
    `devoluciones` (hallazgos que devuelven la PR al PM) y `avisos` (lo que se
    cita en el aviso al PO sin devolver).
    """
    vacio = {"ok": True, "detalles": [], "devoluciones": [], "avisos": []}
    if not os.path.exists(os.path.join(project, ".git")):
        return vacio
    try:  # dobles con repo real pero shas falsos: no hay diff que medir
        git(project, "rev-parse", "--verify", f"{base}^{{commit}}")
        git(project, "rev-parse", "--verify", f"{head}^{{commit}}")
    except Exception:
        return vacio
    archivos = _diff(project, base, head)
    commits = list(commits) or [head]
    borrados = candados.borrados_por_shas(project, commits)

    fusion = subprocess.run(
        ["git", "-C", project, "merge-tree", "--write-tree", "--no-messages",
         "--name-only", base, head], capture_output=True, text=True)
    conflictos = [l for l in fusion.stdout.splitlines()[1:] if l.strip()] if fusion.returncode == 1 else []
    if fusion.returncode not in (0, 1):
        conflictos = [(fusion.stderr.strip() or "no se pudo pre-chequear la fusión")]

    privados = _accesos_privados(project, base, head, archivos)
    filas = _filas_frontera(archivos)
    compactadas = _compactacion(project, base, head, archivos)
    documentacion = _documentacion_borrada(project, base, head, archivos)
    modificados = _candados_modificados(archivos, project)

    devoluciones = []
    if conflictos:
        devoluciones.append(f"merge-tree: conflicto en {', '.join(conflictos[:5])}")
    if privados:
        devoluciones.append(f"accesos privados nuevos entre módulos: {'; '.join(privados[:5])}")
    if filas:
        devoluciones.append(f"filas nuevas en capas/frontera: {'; '.join(filas[:5])}")
    devoluciones.extend(f"compactación: {h}" for h in compactadas)
    devoluciones.extend(f"documentación: {h}" for h in documentacion)

    avisos = []
    if borrados:
        avisos.append(f"asserts borrados: {candados._resumen(borrados)}")
        avisos.extend(f"{sha[:12]} {ruta}: {linea}" for sha, ruta, linea in borrados)
    avisos.extend(f"prefirma: candado modificado: {h}" for h in modificados)

    detalles = [
        f"merge-tree: {'conflicto' if conflictos else 'limpio'}",
        f"candados: {len(borrados)} asserts borrados",
        f"privados: {len(privados)} accesos nuevos entre módulos",
        f"frontera: {len(filas)} filas nuevas",
        f"compactación: {len(compactadas)} funciones compactadas",
        f"documentación: {len(documentacion)} archivos con borrado para caber",
        f"candado modificado: {len(modificados)} asserts cambiados",
    ]
    return {"ok": not devoluciones, "detalles": detalles,
            "devoluciones": devoluciones, "avisos": avisos}


def aplicar(root: str, entry: dict, data: dict) -> tuple[dict | None, object]:
    """M-92236/M-92237: el hook completo de `registrar-pr`, fuera de `register.py`.

    Corre `prefirma_de_pr`, escribe detalles y avisos en el recibo **solo** a
    through `proyectar_recibo` (MOTOR-RECIBO-UNICO, M-5935), returns the PR to the PM
    con el hallazgo literal si hay devoluciones y entrega una función que
    envuelve el cuerpo con la marca compacta (M-92207), sumando su margen antes
    de armarlo. Sin devolución, el resultado es el dict de `chequear`; con
    devolución, `None` y el aviso al PO no se emite.
    """
    from worktree import approvals as aprobaciones
    from worktree.state import receipt
    from messaging.store import proyectar_recibo
    import messaging.routing as ruteo

    resultado = aprobaciones.prefirma_de_pr(root, entry, data)
    registro = {"detalles": list(resultado.get("detalles", [])),
                "avisos": list(resultado.get("avisos", []))}
    if (registro["detalles"] or registro["avisos"]) and receipt(root, entry["id"]).is_file():
        proyectar_recibo(root, entry["id"], None, prefirma=registro)
    if resultado["devoluciones"]:
        ruteo.devolucion_prefirma(root, entry, data, resultado)
        return None, None
    etiqueta, marca = "[encargo] ", " {clase:firma}"  # la marca la agrega ruteo.enviar
    marca_prefirma = ruteo.marca_prefirma(resultado)
    extra = len(" · ") + len(marca_prefirma) if marca_prefirma else 0
    margen = len(etiqueta) + len(marca) + extra

    def envolver(cuerpo, *args, **kwargs):
        """Arma el margen y envuelve el cuerpo con la marca; el constructor se pasa aparte."""
        if callable(cuerpo):
            kwargs["margen"] = kwargs.get("margen", 0) + margen
            cuerpo = etiqueta + cuerpo(*args, **kwargs)
        return ruteo.texto_con_prefirma(cuerpo, resultado)

    return resultado, envolver


def aviso_sin_ui(root: str, data: dict, envolver, alcance: str, token: str,
                 por_buzon: dict) -> str | None:
    """Constancia al PO sin UI: la escribe el hook, con la misma marca que el encargo."""
    import core.roles as roles
    import messaging.routing as ruteo
    if roles.po(root) in por_buzon:
        return None  # ese buzón ya recibió el encargo y no recibe una segunda línea
    texto = (f"[aviso] PR #{data['pr']} registrado sin UI {alcance} "
             f"head {data['pr_head'][:12]}): sin preview, el encargo fue a la "
             f"firma tecnica; sin acción requerida. {token}")
    return ruteo.enviar(root, "estado", "registrar-pr", envolver(texto), pr=data["pr"])
