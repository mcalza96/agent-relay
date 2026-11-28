#!/usr/bin/env python3
"""BASE-ROJA-UNA-VEZ: un rojo de main se detecta y se avisa una vez por SHA.

Primitiva única `de_base`: dice qué fallos nombrados también fallan en main
puro (`refs/remotes/origin/main`, sin fetch), los guarda en
`<gestion>/.sesiones/base-roja.json` por SHA de main y avisa una vez a
urgencias; los PM que chocan con ese rojo esperan el arreglo y reciben un solo
aviso. Un rojo de base NO pasa solo: los puntos de llamada cambian texto,
registro y avisos, nunca el rechazo. Fail-closed: sin dato (excepción, main
ilegible, re-corrida sin resultado) la primitiva devuelve None y vale el texto
de hoy; entonces no se escribe el registro.
"""
from __future__ import annotations

import contextlib
import fcntl
import json
import os
import re
from datetime import datetime

REGISTRO = "base-roja.json"
REMITENTE = "base-roja"  # único remitente de sistema de este módulo (inbox.SISTEMA)
TOPE_SHAS = 20
_NOMBRE_FRONTERA = re.compile(r"^(?:violación sin deuda|entrada muerta) (\S+) ([^:\s]+):(\S+)")


def _gate():
    from . import gate
    return gate


def detalle_frontera(faltan: list, muertas: list) -> list:
    """Texto único de las violaciones de frontera: también es su nombre en el registro."""
    return ([f"violación sin deuda {r} {p}:{d}" for r, p, d in faltan]
            + [f"entrada muerta {r} {p}:{d}" for r, p, d in muertas])


def _ruta(project: str) -> str:
    import gestion
    base = os.path.join(gestion.raiz_gestion(project), ".sesiones")
    os.makedirs(base, exist_ok=True)
    return os.path.join(base, REGISTRO)


@contextlib.contextmanager
def _candado(ruta: str):
    with open(ruta + ".lock", "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(f, fcntl.LOCK_UN)


def _cargar(ruta: str) -> dict:
    try:
        with open(ruta, encoding="utf-8") as f:
            reg = json.load(f)
    except (OSError, ValueError):
        reg = {}
    reg = reg if isinstance(reg, dict) else {}
    reg.setdefault("shas", {})
    return reg


def _guardar(ruta: str, reg: dict) -> None:
    """Escritura atómica (tmp + replace); el llamador trae el candado."""
    shas = reg["shas"]
    for sha in [s for s, e in shas.items() if e.get("estado") == "resuelta" or e.get("traspasada")]:
        if len(shas) <= TOPE_SHAS:
            break
        del shas[sha]
    tmp = f"{ruta}.tmp-{os.getpid()}"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(reg, f, ensure_ascii=False, indent=1)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, ruta)


def _entrada() -> dict:
    return {"rojos": [], "verdes": [], "kinds": {}, "commit": {}, "esperando": [], "urgencias": []}


def _abierta(entrada: dict) -> bool:
    return bool(entrada.get("rojos")) and not entrada.get("traspasada") and entrada.get("estado") != "resuelta"


def _rojos_de(project: str, head: str, tree: str, nombres: list, frontera: bool) -> set:
    """Subconjunto de `nombres` que falla en el árbol `head`; ValueError si falta dato."""
    g = _gate()
    if frontera:
        import frontera as regla
        from . import frontera_pr
        _t, violaciones, deuda, _c = frontera_pr._frontera_en(project, head, head)
        return set(nombres) & set(detalle_frontera(*regla.conciliar(deuda, violaciones)))
    from . import repite
    fila = repite.rojo_en_arbol(project, tree)
    if fila is not None:
        return set(nombres) & set(fila.get("fallos") or [])
    resultado = g._fallos_en_destino(project, head, list(nombres))
    if not resultado:
        raise ValueError("base roja: la re-corrida en main no dio resultado")
    return set(nombres) & set(resultado.get("nombres") or [])


def _main(project: str) -> tuple:
    g = _gate()
    sha = g.git(project, "rev-parse", g.MAIN)
    return sha, g.git(project, "rev-parse", f"{sha}^{{tree}}")


def _introdujo(project: str, main: str, nombre: str, frontera: bool, _rango: dict | None = None) -> str:
    """Commit que introdujo el rojo (best-effort): blame en frontera, rango first-parent en tests.

    El rango de tests no depende del nombre: `_rango` lo guarda entre llamadas
    de un mismo `de_base`, así el libro se lee una vez y no una por rojo
    (GATE-ROJOS-SIN-RELECTURA).
    """
    if not frontera and _rango is not None:
        if main not in _rango:
            _rango[main] = _introdujo(project, main, nombre, frontera)
        return _rango[main]
    g = _gate()
    try:
        if frontera:
            _r, ruta, detalle = _NOMBRE_FRONTERA.match(nombre).groups()
            if detalle.isdigit():
                linea = detalle
            else:
                linea = g.git(project, "grep", "-n", "-F", "--max-count", "1", detalle, main, "--", ruta
                              ).splitlines()[0].split(":")[2]
            return g.git(project, "blame", "-L", f"{linea},{linea}", "--porcelain", main, "--", ruta
                         ).split()[0][:12]
        verdes = {f.get("tree") for f in g._filas_gate(project)
                  if f.get("resultado") == "ok" and f.get("modo") == "completa" and g.verde(f) and f.get("tree")}
        nuevos = []
        for linea in g.git(project, "log", "--first-parent", "--format=%H %T", "-n", "200", main).splitlines():
            sha, tree = linea.split()
            if tree in verdes:
                return (nuevos[0][:12] if len(nuevos) == 1
                        else f"entre {sha[:12]} y {main[:12]}, {len(nuevos)} commits")
            nuevos.append(sha)
    except Exception:
        pass
    return "desconocido"


def _enviar(project: str, para: str, texto: str) -> bool:
    import gestion
    import ruteo
    try:
        ruteo.enviar(gestion.inbox_root(project), "resultado", REMITENTE, texto, pm=para)
        return True
    except Exception:
        return False


def _urgencias(project: str) -> str:
    import gestion
    import roles
    raiz = gestion.inbox_root(project)
    return roles.buzon_de_rol("urgencias", raiz) or roles.po(raiz)


def _lista(entrada: dict) -> str:
    commits = ", ".join(dict.fromkeys(entrada["commit"].get(n, "desconocido") for n in entrada["rojos"]))
    return "; ".join(entrada["rojos"]) + f" (commit {commits})"


def _avisar_urgencias(project: str, sha: str, entrada: dict) -> None:
    """Un [encargo] al abrir el registro y otro solo si la lista crece."""
    if set(entrada["rojos"]) <= set(entrada["urgencias"]):
        return
    if _enviar(project, _urgencias(project), f"[encargo] base roja de main {sha[:12]}: {_lista(entrada)}; "
               "abre o enmienda el ticket de arreglo"):
        entrada["urgencias"] = list(entrada["rojos"])


def _avanzar(reg: dict, project: str, main: str, tree: str) -> None:
    """Revisa los rojos abiertos de SHAs viejos contra el main actual (una vez por SHA nuevo)."""
    for viejo, entrada in list(reg["shas"].items()):
        if viejo == main or not _abierta(entrada):
            continue
        siguen = set()
        for frontera in (False, True):
            nombres = [n for n in entrada["rojos"] if (entrada["kinds"].get(n) == "frontera") == frontera]
            if nombres:
                siguen |= _rojos_de(project, main, tree, nombres, frontera)
        nuevo = reg["shas"].setdefault(main, _entrada())
        resueltos = [n for n in entrada["rojos"] if n not in siguen]
        nuevo["verdes"] += [n for n in resueltos if n not in nuevo["verdes"]]
        entrada["traspasada"] = main
        if siguen:
            for n in entrada["rojos"]:
                if n in siguen and n not in nuevo["rojos"]:
                    nuevo["rojos"].append(n)
                    nuevo["kinds"][n] = entrada["kinds"].get(n, "tests")
                    nuevo["commit"][n] = entrada["commit"].get(n, "desconocido")
            nuevo["urgencias"] = list(dict.fromkeys(nuevo["urgencias"] + [n for n in entrada["urgencias"] if n in siguen]))
            nuevo["esperando"] += [e for e in entrada["esperando"] if e not in nuevo["esperando"]]
            continue
        entrada["estado"] = "resuelta"
        for espera in entrada["esperando"]:
            if not espera.get("resuelto") and _enviar(
                    project, espera["quien"], f"[aviso] base roja {viejo[:12]} resuelta en {main[:12]}: "
                    f"repite {espera.get('ref') or 'tu último comando'}"):
                espera["resuelto"] = True
        if not entrada.get("urgencias_resuelta"):
            entrada["urgencias_resuelta"] = _enviar(
                project, _urgencias(project),
                f"[aviso] base roja {viejo[:12]} resuelta en {main[:12]}: {'; '.join(entrada['rojos'])}")


def de_base(project: str, nombres, *, quien: str | None, ref: str | None, frontera: bool = False) -> dict | None:
    """{"sha", "nombres", "commit"}: los `nombres` que también fallan en main puro; None sin dato."""
    nombres = list(dict.fromkeys(map(str, nombres or [])))
    if not nombres:
        return None
    try:
        main, tree = _main(project)
        ruta = _ruta(project)
        with _candado(ruta):
            reg = _cargar(ruta)
            reg["project"] = project
            with contextlib.suppress(Exception):
                _avanzar(reg, project, main, tree)
            entrada = reg["shas"].setdefault(main, _entrada())
            pendientes = [n for n in nombres if n not in entrada["rojos"] and n not in entrada["verdes"]]
            if pendientes:
                rojos = _rojos_de(project, main, tree, pendientes, frontera)
                rango: dict = {}
                for n in pendientes:
                    if n in rojos:
                        entrada["rojos"].append(n)
                        entrada["kinds"][n] = "frontera" if frontera else "tests"
                        entrada["commit"][n] = _introdujo(project, main, n, frontera, rango)
                    else:
                        entrada["verdes"].append(n)
            en_main = [n for n in nombres if n in entrada["rojos"]]
            if en_main:
                if quien and not any(e["quien"] == quien and e.get("ref") == ref for e in entrada["esperando"]):
                    entrada["esperando"].append({"quien": quien, "ref": ref, "avisado": False})
                _avisar_urgencias(project, main, entrada)
            _guardar(ruta, reg)
            return {"sha": main, "nombres": en_main,
                    "commit": {n: entrada["commit"].get(n, "desconocido") for n in en_main}}
    except Exception:
        return None


def en_destino(project: str, destino: str, fallos: list) -> list:
    """Los `fallos` que ya fallan en el head de `destino`; [] sin dato (rige el rojo de hoy)."""
    g = _gate()
    try:
        if destino == g.MAIN:
            return (de_base(project, fallos, quien=None, ref=None) or {}).get("nombres") or []
        head = g.git(project, "rev-parse", destino)
        return sorted(_rojos_de(project, head, g.git(project, "rev-parse", f"{head}^{{tree}}"), list(fallos), False))
    except Exception:
        return []


def clasificar(estado: str, pedido: dict) -> str:
    """`rojo` pasa a `rojo-base` si todos los fallos nombrados del pedido ya fallan en main."""
    if estado != "rojo" or not pedido.get("project"):
        return estado
    try:
        g = _gate()
        from . import repite
        shas = {pedido.get("sha"), pedido.get("head")} - {None}
        inicio = datetime.fromisoformat(pedido["inicio"]) if pedido.get("inicio") else None
        fila = next((f for f in reversed(g._filas_gate(pedido["project"]))
                     if repite.rojo_real(f) and (f.get("sha") in shas or f.get("sha_dev") in shas)
                     and (inicio is None or datetime.fromisoformat(f["inicio"]) >= inicio)), None)
        if fila is None:
            return estado
        fallos = [str(n) for n in fila["fallos"]]
        comando = {"registro": "registrar-pr", "entrega": "entregar", "merge": "mergear"}.get(pedido.get("tipo"), "")
        ref = f"{comando} {pedido.get('ticket') or pedido.get('pr') or ''}".strip() or None
        de = de_base(pedido["project"], fallos, quien=pedido.get("quien"), ref=ref)
        return "rojo-base" if de and set(fallos) <= set(de["nombres"]) else estado
    except Exception:
        return estado


def aviso_pm(pedido: dict, sha: str) -> str | None:
    """Un solo [aviso] por (PM, SHA de main) para `rojo-base`; los siguientes solo suman al registro."""
    quien, project = pedido.get("quien"), pedido.get("project")
    if not quien or not project:
        return None
    try:
        ruta = _ruta(project)
        with _candado(ruta):
            reg = _cargar(ruta)
            for main, entrada in reversed(list(reg["shas"].items())):
                esperas = [e for e in entrada["esperando"] if e["quien"] == quien]
                if _abierta(entrada) and esperas:
                    if any(e.get("avisado") for e in esperas):
                        return None
                    if _enviar(project, quien, f"[aviso] base roja de main {main[:12]}: espera el arreglo; "
                               f"te aviso cuando entre ({'; '.join(entrada['rojos'])})"):
                        for e in esperas:
                            e["avisado"] = True
                        _guardar(ruta, reg)
                        return main
                    return None
    except Exception:
        pass
    return None


def revisar(gestion: str) -> None:
    """Si el arreglo ya entró en main, avisa una vez a los que esperaban (best-effort)."""
    ruta = os.path.join(gestion, ".sesiones", REGISTRO)
    try:
        if not os.path.exists(ruta):
            return
        with _candado(ruta):
            reg = _cargar(ruta)
            project = reg.get("project")
            if not project or not any(_abierta(e) for e in reg["shas"].values()):
                return
            main, tree = _main(project)
            _avanzar(reg, project, main, tree)
            _guardar(ruta, reg)
    except Exception:
        return
