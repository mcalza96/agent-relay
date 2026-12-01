#!/usr/bin/env python3
"""`observa devs`: por pedido del dev, dónde gasta (DEV-TOKENS).

Movimiento puro desde `scripts/observa.py` (R5, cero excepciones nuevas):
las funciones `_dev_*` y `observa_devs` vivían al final de `observa.py` y
se movieron acá sin cambios; en `observa.py` queda solo la reexportación.
Los ayudantes genéricos (`_parse_iso`, `_consciente`, `_p90`) viven en
`firmas.py` (punto único DREAM-PODA): se usan como alias de módulo.
"""

from __future__ import annotations

import datetime
import json
import os
import re
import statistics

import firmas
from dw.nucleo import recibos as leer_recibos

# DREAM-PODA: punto único en `firmas` (igual que en `observa.py`).
_parse_iso = firmas._parse_iso
_consciente = firmas._consciente
_p90 = firmas._p90


# DEV-TOKENS (dueño 2026-11-24): por pedido del dev, dónde gasta: turnos,
# contexto, tokens, herramientas y costo acumulado. El pedido sale del recibo
# en la cola de `inbox` (log con `session`); la sesión se lee por el puerto
# (`detalle_sesion`, capacidad HISTORIAL). Un harness sin lector informa
# «sin datos», nunca ceros inventados. Solo lee (base en modo ro por el
# adapter) y escribe el detalle en `<gestion>/observabilidad/`; no toca
# buzones ni sesiones.
_DEV_TOPE_PANTALLA = 2048
_DEV_ENTREGADO = frozenset({"delivered", "finished", "closed", "verified",
                            "reported"})
_DEV_DEVUELTO = frozenset({"superseded", "returned"})
_DEV_DESCARTADO = frozenset({"descartado", "dropped", "abortado"})
_DEV_TEST_RE = re.compile(r"unittest|pytest|gate")


def _dev_num(valor):
    """Entero si es integral (la mediana de n par puede dar .5)."""
    if isinstance(valor, float) and valor.is_integer():
        return int(valor)
    return valor


def _dev_stat(vals: list):
    """(mediana, p90) o (None, None) sin valores."""
    if not vals:
        return None, None
    return (_dev_num(statistics.median(vals)), _dev_num(_p90(vals)))


def _dev_celda(valor) -> str:
    return "s/d" if valor is None else str(valor)


def _dev_tool(nombre: str) -> str:
    """Nombre canónico: el `bash` de opencode es el `shell` del reporte."""
    return "shell" if nombre == "bash" else (nombre or "desconocida")


def _dev_resultado(status) -> str:
    """Resultado del pedido desde el estado del recibo (lector único)."""
    if status in _DEV_ENTREGADO:
        return "entregado"
    if status in _DEV_DEVUELTO:
        return "devuelto"
    if status in _DEV_DESCARTADO:
        return "descartado"
    return "en curso"


def _dev_pedidos(root: str, desde=None) -> list[dict]:
    """Pedidos con sesión del log de la cola (uno por id, el último manda),
    filtrados por `ts >= desde` cuando hay fecha (sin ts parseable no se
    excluye nada: no se inventa antigüedad)."""
    import inbox as inbox_mod
    por_id: dict[str, dict] = {}
    for e in inbox_mod.launch_records(root):
        if isinstance(e, dict) and e.get("id") and e.get("session"):
            por_id[e["id"]] = e
    pedidos = list(por_id.values())
    if desde is not None:
        viejos = []
        for e in pedidos:
            ts = _parse_iso(e.get("ts")) if isinstance(e.get("ts"), str) else None
            if ts is None or _consciente(ts) >= desde:
                viejos.append(e)
        pedidos = viejos
    return pedidos


def _dev_recibo(root: str, pid: str):
    """Estado del recibo del pedido, o None sin recibo legible (lector único)."""
    return next((datos.get("status") for rid, datos, _ in leer_recibos(root)
                 if rid == pid), None)


def _dev_lector_puerto(nombre: str, root: str):
    """El adapter del harness por el puerto (el nombre viene de los datos)."""
    import harness as puerto
    return puerto.cargar(puerto._dir_adapters(), nombre).crear(root)


def _dev_fila(pedido: dict, detalle: dict, resultado: str) -> dict:
    """Fila del pedido desde el detalle del puerto (pura, sin E/S)."""
    turnos = detalle.get("turnos") or []
    n = len(turnos)
    ctx = [t.get("contexto") for t in turnos
           if isinstance(t.get("contexto"), int)
           and not isinstance(t.get("contexto"), bool)]
    contexto = ({"primero": ctx[0], "p50": _dev_num(statistics.median(ctx)),
                 "max": max(ctx), "ultimo": ctx[-1]} if ctx
                else {"primero": None, "p50": None, "max": None,
                      "ultimo": None})
    toks = ("entrada", "cache", "salida", "razonamiento")
    fila_tots = detalle.get("totales") or {}
    if all(isinstance(fila_tots.get(c), int)
           and not isinstance(fila_tots.get(c), bool) for c in toks):
        totales = {c: fila_tots[c] for c in toks}
    else:
        totales = {c: sum((t.get(c) or 0) for t in turnos) for c in toks}
    if n:
        fin = turnos[-1].get("fin_ms")
        ini = turnos[0].get("inicio_ms")
        if (isinstance(fin, int) and not isinstance(fin, bool)
                and isinstance(ini, int) and not isinstance(ini, bool)):
            dur = max(0.0, (fin - ini) / 1000)
        else:
            dur = None
    else:
        dur = None
    herr: dict[str, dict] = {}
    tests = reads = 0
    bytes_tests = bytes_reads = 0
    vistos: set[str] = set()
    repetidos: set[str] = set()
    turnos_relectura = 0
    costo = {"total": 0, "read": 0, "tests": 0, "resto": 0}
    for t in turnos:
        k = t.get("k") or 0
        peso = max(0, n - k)
        relee = False
        for h in t.get("herramientas") or []:
            nombre = _dev_tool(h.get("herramienta"))
            b = h.get("bytes") or 0
            g = herr.setdefault(nombre, {"llamadas": 0, "bytes": 0})
            g["llamadas"] += 1
            g["bytes"] += b
            det = h.get("detalle") or {}
            es_test = (nombre == "shell"
                       and _DEV_TEST_RE.search(det.get("comando") or ""))
            es_read = (nombre == "read" and det.get("sin_rango")
                       and isinstance(det.get("archivo"), str))
            if es_test:
                tests += 1
                bytes_tests += b
                fuente = "tests"
            elif es_read:
                reads += 1
                bytes_reads += b
                fuente = "read"
                if det["archivo"] in vistos:
                    repetidos.add(det["archivo"])
                    relee = True
                vistos.add(det["archivo"])
            else:
                fuente = "resto"
            c = b * peso
            costo["total"] += c
            costo[fuente] += c
        if relee:
            turnos_relectura += 1
    for g in herr.values():
        g["promedio"] = round(g["bytes"] / g["llamadas"], 1) if g["llamadas"] else 0
    return {
        "pedido": pedido.get("id"), "ticket": pedido.get("ticket"),
        "pm": pedido.get("pm"), "harness": pedido.get("harness"),
        "resultado": resultado, "estado": "ok",
        "turnos": n, "duracion_s": dur, "contexto": contexto,
        "tokens": totales, "compactaciones": detalle.get("compactaciones") or 0,
        "herramientas": herr,
        "tests": {"corridas": tests, "bytes": bytes_tests},
        "read_completo": {"llamadas": reads, "bytes": bytes_reads},
        "relecturas": {"turnos": turnos_relectura,
                       "archivos": sorted(repetidos)},
        "costo": costo,
    }


def _dev_sin_datos(pedido: dict, resultado: str, motivo: str) -> dict:
    """Fila honesta sin números: el harness no tiene lector o la sesión no
    se observa. Los agregados la cuentan aparte, nunca como ceros."""
    return {
        "pedido": pedido.get("id"), "ticket": pedido.get("ticket"),
        "pm": pedido.get("pm"), "harness": pedido.get("harness"),
        "resultado": resultado, "estado": "sin datos", "motivo": motivo,
        "turnos": None, "duracion_s": None,
        "contexto": {"primero": None, "p50": None, "max": None, "ultimo": None},
        "tokens": {"entrada": None, "cache": None, "salida": None,
                   "razonamiento": None},
        "compactaciones": None, "herramientas": {},
        "tests": {"corridas": None, "bytes": None},
        "read_completo": {"llamadas": None, "bytes": None},
        "relecturas": {"turnos": None, "archivos": []},
        "costo": {"total": None, "read": None, "tests": None, "resto": None},
    }


def _dev_tabla(gestion: str, filas: list[dict], ruta_detalle: str,
               desde=None) -> str:
    """Agregada en pantalla: p50/p90 por métrica + top 10 por costo.
    Nunca pasa de 2 KB (se recorta el top)."""
    ok = [f for f in filas if f.get("estado") == "ok"]
    cab = (f"devs {gestion}: n={len(filas)}"
           f" sin-datos={len(filas) - len(ok)}"
           + (f" desde={desde}" if desde else ""))
    if not ok:
        return cab + "\nsin pedidos con datos.\n"
    med = lambda vals: _dev_celda(_dev_stat(vals)[0])  # noqa: E731
    p90 = lambda vals: _dev_celda(_dev_stat(vals)[1])  # noqa: E731
    turnos = [f["turnos"] for f in ok]
    durs = [f["duracion_s"] for f in ok if f["duracion_s"] is not None]
    ctx = [f["contexto"]["ultimo"] for f in ok
           if f["contexto"]["ultimo"] is not None]
    toks = {c: sum(f["tokens"][c] for f in ok
                   if f["tokens"][c] is not None)
            for c in ("entrada", "cache", "salida", "razonamiento")}
    costo = {c: sum((f["costo"][c] or 0) for f in ok)
             for c in ("total", "read", "tests", "resto")}
    relee = sum((f["relecturas"]["turnos"] or 0) for f in ok)
    ped_relee = sum(1 for f in ok if (f["relecturas"]["turnos"] or 0) > 0)
    def pct(v):
        return f"{round(100 * v / costo['total'])}%" if costo["total"] else "s/d"
    L = [cab,
         f"turnos p50={med(turnos)} p90={p90(turnos)}"
         f" | dur_s p50={med(durs)} p90={p90(durs)}",
         f"ctx_ult p50={med(ctx)} p90={p90(ctx)}"
         f" | tok ent={toks['entrada']} cache={toks['cache']}"
         f" sal={toks['salida']} raz={toks['razonamiento']}",
         f"costo={costo['total']} (read {pct(costo['read'])}"
         f" tests {pct(costo['tests'])} resto {pct(costo['resto'])})"
         f" | relectura {relee}t en {ped_relee}p",
         "top:"]
    top = sorted(ok, key=lambda f: f["costo"]["total"] or 0, reverse=True)[:10]
    lineas_top = [f"{f['ticket']} {f['costo']['total']}" for f in top]
    while (sum(len(x) for x in L + lineas_top + [ruta_detalle])
           > _DEV_TOPE_PANTALLA - 64 and lineas_top):
        lineas_top.pop()
    L += lineas_top
    L.append(f"detalle: {ruta_detalle}")
    return "\n".join(L) + "\n"


def _detalle_tokens(lector, sid: str) -> tuple[dict | None, str | None]:
    """Totales y modelo de UNA sesión, en una sola lectura del puerto.

    Punto único de lectura del fondo (PULSO-TOKENS): ni el panel ni el
    muestreador abren la base ni el transcript. Sin capacidad, sin sesión,
    sin totales o sin modelo devuelve `(None, None)` — nunca ceros ni un
    modelo inventado. El `lector` lo da el puerto; los tests usan un doble.
    """
    try:
        detalle = lector.detalle_sesion(sid) or {}
    except Exception:
        return None, None
    brutos = detalle.get("totales") or {}
    claves = ("entrada", "cache", "salida")
    totales = ({c: brutos[c] for c in claves}
               if all(isinstance(brutos.get(c), int)
                      and not isinstance(brutos.get(c), bool) for c in claves)
               else None)
    modelo = detalle.get("modelo")
    return totales, modelo if isinstance(modelo, str) and modelo else None


def totales_sesion(lector, sid: str) -> dict | None:
    """Totales de tokens de UNA sesión, leídos por el puerto del harness.

    Envoltura del punto único para los llamadores que solo quieren números.
    """
    return _detalle_tokens(lector, sid)[0]


def observa_devs(gestion: str, desde: str | None = None,
                 crear_lector=None) -> str:
    """`observa devs <gestion> [--desde FECHA]`: gasto por pedido del dev.

    Una fila por pedido con sesión en el log de la cola de `inbox` (ticket, PM,
    resultado, turnos, duración, contexto primero/p50/máx/último, tokens,
    compactaciones, herramientas, corridas de tests, read sin rango,
    relecturas y costo acumulado bytes × turnos que quedan). La sesión se
    lee por el puerto; sin lector o sin fila observable el pedido sale
    «sin datos». En pantalla la agregada (≤2 KB); el detalle por pedido va
    a `<gestion>/observabilidad/devs-<fecha>.jsonl`. `crear_lector` es el
    doble de los tests (por defecto, el puerto real).
    """
    root = os.path.join(gestion, "inbox")
    if not os.path.isdir(gestion):
        raise ValueError(f"sin gestión: {gestion}")
    if not os.path.isdir(root):
        raise ValueError(f"sin buzón en {gestion}")
    fecha_desde = None
    if desde:
        fecha_desde = _parse_iso(desde)
        if fecha_desde is None:
            try:
                fecha_desde = _parse_iso(desde + "T00:00:00")
            except Exception:
                fecha_desde = None
        if fecha_desde is None:
            raise ValueError(f"--desde inválido: {desde!r} (ISO o AAAA-MM-DD)")
        fecha_desde = _consciente(fecha_desde)
    crear = crear_lector or _dev_lector_puerto
    import harness as puerto
    lectores: dict = {}
    filas = []
    from dw.nucleo import lanzar_modulo
    lanzar = lanzar_modulo()
    for pedido in _dev_pedidos(root, fecha_desde):
        nombre = pedido.get("harness") or lanzar._dev_config(pedido.get("project") or root)[0]  # registros viejos: null
        resultado = _dev_resultado(_dev_recibo(root, pedido["id"]))
        if not nombre:
            filas.append(_dev_sin_datos(
                pedido, resultado, "harness sin lector"))
            continue
        if nombre not in lectores:
            try:
                lectores[nombre] = crear(nombre, root)
            except Exception as e:
                lectores[nombre] = e
        lector = lectores[nombre]
        if isinstance(lector, Exception):
            filas.append(_dev_sin_datos(
                pedido, resultado, f"harness sin lector: {lector}"))
            continue
        try:
            detalle = lector.detalle_sesion(pedido["session"])
        except puerto.NoSoportado:
            filas.append(_dev_sin_datos(pedido, resultado,
                                        "harness sin lector"))
            continue
        except Exception as e:
            filas.append(_dev_sin_datos(pedido, resultado, str(e)[:160]))
            continue
        filas.append(_dev_fila(pedido, detalle or {}, resultado))
    hoy = datetime.date.today().isoformat()
    rel = os.path.join("observabilidad", f"devs-{hoy}.jsonl")
    destino = os.path.join(gestion, rel)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    tmp = destino + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        for fila in filas:
            f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
    os.replace(tmp, destino)
    return _dev_tabla(gestion, filas, rel,
                      desde=fecha_desde.date().isoformat()
                      if fecha_desde is not None else None)


# PULSO-TOKENS (enmienda del dueño): PO/PM no cierran, así que el fondo toma
# totales cada 10 min como máximo y escribe la diferencia contra la muestra
# anterior en `.sesiones/tokens.jsonl`. El último total vive en un estado
# aparte; sin dato la fila dice `null`, nunca 0.
MUESTRA_INTERVALO_S = 600
TOKEN_CLAVES = ("entrada", "cache", "salida")


def ruta_muestras(gestion: str) -> str:
    return os.path.join(gestion, ".sesiones", "tokens-muestras.json")


def _rotador_adapter(nombre: str, root: str, lector):
    """Dependencias de `configure` desde el puerto, por datos y sin privados.

    El puerto entrega `sesiones_de(nombre)`: las tripas del adapter quedan tras
    su frontera, el núcleo solo conoce esa función pública. Sin ella, o sin
    primitivas, no hay dato (None) y la sesión queda marcada pero no se rota.
    La política (repo, estado y creación vía CLI) sigue en el núcleo.
    """
    try:
        import harness as puerto
        import proyectos
        import pm_sessions as sesiones
        estado = getattr(lector, "estado", None)
        repo = next((e.get("repo") for e in proyectos.lista()
                     if sesiones.home(e.get("repo"), root)), None)
        if not callable(estado) or not repo:
            return None
        sesiones_de = getattr(puerto, "sesiones_de", None)
        if not callable(sesiones_de):
            return None
        primitivas = sesiones_de(nombre)
        if primitivas is None:
            return None
        db, candidatas, ocupada, despertar, binario = primitivas

        def crear(sid, pm):
            datos = {"id": sid, "title": pm, "location": {"directory": repo}}
            if sesiones.api(binario(), "session.create", data=datos)["id"] != sid:
                raise RuntimeError("ID inesperado al crear la sesión del PM")

        return (db, crear, candidatas, ocupada, estado, despertar)
    except Exception:
        return None


def _rotar_pm(root: str, buzon: str, sid: str, cache: int, lector, tope: int) -> bool:
    """Marca y rota un PM; True solo si el relevo se ejecutó.

    El puerto puede traer las dependencias (candados con dobles) o resolverse
    desde el adapter. Sin muestra, sin idle o sin dependencias no hay relevo.
    """
    import pm_sessions as sesiones
    dependencias = None
    if not isinstance(lector, Exception):
        abrir = getattr(lector, "db", None)
        crear = getattr(lector, "crear_sesion", None)
        candidatas = getattr(lector, "candidatas", None)
        ocupada = getattr(lector, "ocupada", None)
        estado = getattr(lector, "estado", None)
        if all(callable(f) for f in (abrir, crear, candidatas, ocupada, estado)):
            dependencias = (abrir, crear, candidatas, ocupada, estado,
                            getattr(lector, "despertar", None))
    if dependencias is None:
        dependencias = _rotador_adapter(
            (getattr(lector, "harness", None) or _harness_de_entry(root, sid)), root, lector)
    if dependencias is None:
        return False
    abrir, crear, candidatas, ocupada, estado, despertar = dependencias
    try:
        db = abrir()
        try:
            nueva = sesiones.rotar_pm(
                root, buzon, sid, cache, db=db, crear=crear, candidates=candidatas,
                busy=ocupada, estado=estado, despertar=despertar, tope=tope)
        finally:
            db.close()
    except Exception:
        return False
    return nueva is not None


def _harness_de_entry(root: str, sid: str) -> str | None:
    """Harness del registro por sid (el nombre viene de los datos)."""
    import pm_sessions as sesiones
    return next((e.get("harness") for e in sesiones.registry(root).values()
                 if isinstance(e, dict) and e.get("id") == sid), None)


def muestrear_tokens(gestion: str, *, ahora=None, crear_lector=None) -> list[dict]:
    """Una pasada del muestreador de PO/PM; devuelve las filas escritas.

    La fase 1 del fondo (`barrido`) la invoca por gestión. `crear_lector` y
    `ahora` son los dobles de los candados.
    """
    import pm_sessions
    import registros
    import roles
    ahora = ahora or datetime.datetime.now().astimezone()
    ts, root = ahora.timestamp(), os.path.join(gestion, "inbox")
    estado = ruta_muestras(gestion)
    try:
        with open(estado, encoding="utf-8") as f:
            muestras = json.load(f)
        if not isinstance(muestras, dict):
            muestras = {}
    except (OSError, ValueError):
        muestras = {}
    crear = crear_lector or _dev_lector_puerto
    tope = pm_sessions.tope_contexto_pm(gestion)
    lectores: dict = {}
    escritas: list[dict] = []
    for buzon, entry in sorted(pm_sessions.registry(root).items()):
        if not isinstance(entry, dict) or entry.get("creating"):
            continue
        sid, nombre = entry.get("id"), entry.get("harness")
        if not sid or not nombre:
            continue
        anterior = muestras.get(sid)
        if (isinstance(anterior, dict)
                and ts - (anterior.get("ts") or 0) < MUESTRA_INTERVALO_S):
            continue
        if nombre not in lectores:
            try:
                lectores[nombre] = crear(nombre, root)
            except Exception as exc:
                lectores[nombre] = exc
        lector = lectores[nombre]
        totales, modelo_detalle = ((None, None) if isinstance(lector, Exception)
                                   else _detalle_tokens(lector, sid))
        base = (anterior or {}).get("totales")
        dif = None
        if (isinstance(base, dict) and isinstance(totales, dict)
                and all(isinstance(base.get(c), int) for c in TOKEN_CLAVES)):
            d = {c: totales[c] - base[c] for c in TOKEN_CLAVES}
            dif = d if all(v >= 0 for v in d.values()) else None
        muestras[sid] = {"ts": ts, "totales": totales}
        if anterior is None and totales is not None:
            continue  # primera muestra con dato: solo línea base
        if totales is None and base is None and anterior is not None:
            continue  # ya se informó CIEGO para esta sesión
        fila = {
            "ts": ahora.isoformat(timespec="seconds"),
            "rol": "po" if buzon == roles.po(root) else "pm",
            "buzon": buzon, "harness": nombre,
            "modelo": entry.get("modelo") or modelo_detalle,
            "sesion": sid, "tokens": dif, "totales": totales,
        }
        # PM-SESION-ROTA: sobre el tope se marca para rotar; el relevo solo se
        # ejecuta si el puerto observa idle (fail-closed en `rotar_pm`).
        if fila["rol"] == "pm" and isinstance(totales, dict):
            cache = totales.get("cache")
            if (isinstance(cache, int) and not isinstance(cache, bool)
                    and cache >= tope):
                muestras[sid]["rotar"] = cache
                fila["rotar"] = True
                if _rotar_pm(root, buzon, sid, cache, lector, tope):
                    muestras.pop(sid, None)
        # TOKENS-SIN-HUECO: si el fondo no corrió en 2 intervalos o más, el delta
        # acumulado no es de un día: se acota para que el panel no lo adscriba a hoy.
        prev_ts = anterior.get("ts") if isinstance(anterior, dict) else None
        if isinstance(prev_ts, (int, float)) and ts - prev_ts > 2 * MUESTRA_INTERVALO_S:
            fila["hueco"] = True
            fila["desde"] = datetime.datetime.fromtimestamp(
                prev_ts, ahora.tzinfo).isoformat(timespec="seconds")
            fila["hasta"] = fila["ts"]
        escritas.append(fila)
    if muestras:
        os.makedirs(os.path.dirname(estado), exist_ok=True)
        tmp = estado + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(muestras, f, ensure_ascii=False, sort_keys=True)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, estado)
    if escritas:
        ruta = registros.ruta(gestion, "tokens")
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "a", encoding="utf-8") as f:
            for fila in escritas:
                f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
    return escritas


def tokens_en_ventana(ev, desde, hasta, tz) -> tuple | None:
    """Tokens de una muestra dentro de [desde, hasta]; un hueco se reparte por día.

    TOKENS-SIN-HUECO: el delta de una muestra normal se cuenta entero (el llamador
    ya filtró su sello). El de un hueco se prorratea entre los días que cubre: la
    parte de ayer cae fuera de la ventana de hoy, nunca se le carga entera. El
    redondeo es acumulado para que la suma de todos los días vuelva a dar el delta.
    Sin tramo fiable se devuelve None (CIEGO), no se inventa un reparto.
    """
    import registros
    tok = ev.get("tokens")
    if not isinstance(tok, dict):
        return None
    vals = [tok.get(c) for c in TOKEN_CLAVES]
    if not all(isinstance(v, int) and not isinstance(v, bool) for v in vals):
        return None
    if not ev.get("hueco"):
        return tuple(vals)
    ini, fin = registros.epoch(ev.get("desde")), registros.epoch(ev.get("hasta"))
    if ini is None or fin is None or fin <= ini:
        return None
    lo, hi, total = max(desde, ini), min(hasta, fin), fin - ini
    if hi <= lo:
        return None
    cortes = [ini]
    dia = datetime.datetime.fromtimestamp(ini, tz).replace(
        hour=0, minute=0, second=0, microsecond=0)
    while True:
        borde = (dia + datetime.timedelta(days=1)).timestamp()
        if borde >= fin:
            break
        cortes.append(borde)
        dia += datetime.timedelta(days=1)
    cortes.append(fin)
    out = []
    for i in range(3):
        parte = 0
        for a, b in zip(cortes, cortes[1:]):
            a2, b2 = max(a, lo), min(b, hi)
            if b2 > a2:
                parte += (round(vals[i] * (b2 - ini) / total)
                          - round(vals[i] * (a2 - ini) / total))
        out.append(parte)
    return tuple(out)
