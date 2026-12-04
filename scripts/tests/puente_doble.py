"""Doble común del puente Rust para tests unitarios (M-2918).

En los tests unitarios el puente no lanza el binario real: `llamar` se
sustituye por esta proyección Python, que escribe el recibo en `_ruta` sin
`subprocess` (el guardia `[protocolo-tests]` rechaza procesos reales en
unitarios). Solo lo marcado `@integracion` usa el binario real; producción
no pasa por aquí.

Paridad con `relay request transition --payload-json` (RUST-22): el recibo
es `datos` sin las claves `_`, con `id` y `status`, escrito atómico en
`_ruta`. Sin binario utilizable falla igual que el puente real (RUST-22 R3):
`transition` lo convierte en `ValueError`.
"""
from __future__ import annotations

import json
import os
import re
import xml.etree.ElementTree as ET


SUBCOMANDOS = frozenset({"request transition", "inbox send", "inbox ack", "gate"})


def proyectar(subcomando: str, carga: dict, binario) -> dict:
    """Emula el subcomando del puente sin lanzar procesos.

    `binario` es lo que resolvió `rust_puente._binario()`: si es `None`, se
    falla con el mismo mensaje del puente real. No se ejecuta nada: un
    `release` presente (M-2918) o ausente da el mismo resultado.
    """
    if subcomando not in SUBCOMANDOS:
        raise RuntimeError(f"{subcomando} no va por el doble unitario")
    if subcomando == "gate":
        return _proyectar_gate(carga)
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    if subcomando == "inbox send":
        return _inbox_send(carga)
    if subcomando == "inbox ack":
        return _inbox_ack(carga)
    datos = dict(carga.get("datos") or {})
    ruta = datos.get("_ruta")
    if not ruta:
        raise RuntimeError("request transition sin _ruta (puente-doble)")
    recibo = {k: v for k, v in datos.items() if not k.startswith("_")}
    recibo["id"] = carga["id"]
    if "status" not in recibo:
        recibo["status"] = datos.get("status", "encolado")
    texto = json.dumps(recibo, ensure_ascii=False)
    tmp = str(ruta) + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(texto)
    os.replace(tmp, str(ruta))
    return recibo


# RUST-30 (TESTS-CARGA): `relay inbox send|ack` escriben `inbox/<pm>.md`. En
# un unitario el doble hace la misma escritura con las primitivas de
# `messaging.store` (fila, cabecera, candado y secuencia), sin binario. Así
# un unitario que envía o lee un mensaje no lanza un proceso por mensaje.
def _inbox_send(carga: dict) -> dict:
    from messaging import store
    root, pm = carga["root"], carga["pm"]
    store.ensure_mailbox(root)

    def cambio(viejo: str):
        viejo = viejo or store.HEADER.format(pm=pm)
        seq = store.path_of(root, pm) + ".seq"
        try:
            with open(seq, encoding="utf-8") as f:
                n = int(f.read())
        except (OSError, ValueError):
            n = 0
        n = max([n] + [int(m.id[2:]) for m in store.parse(viejo)] + [store._archived_max(root, pm)])
        mid = f"M-{n + 1}"
        with open(seq, "w", encoding="utf-8") as f:
            f.write(str(n + 1))
        fila = store.Message(mid, carga["sender"], carga["when"], carga["texto"], "unread").row()
        return viejo.rstrip("\n") + "\n" + fila + "\n", mid

    return {"id": store._locked_update(store.path_of(root, pm), cambio)}


def _inbox_ack(carga: dict) -> dict:
    from messaging import store
    root, pm, ids = carga["root"], carga["pm"], list(carga["ids"])
    ruta = store.path_of(root, pm)
    if not os.path.exists(ruta):
        return {"faltan": sorted(ids)}
    archivado = store._archived_max(root, pm)

    def cambio(viejo: str):
        vistos, salida = set(), []
        for linea in viejo.splitlines():
            m = store.ROW.match(linea)
            if m and m.group(1) in ids:
                msgs = store.parse(linea)
                if msgs:
                    msg = msgs[0]
                    vistos.add(msg.id)
                    if msg.unread:
                        msg.read, msg.ack_by = carga["when"], carga.get("actor", "")
                        linea = msg.row()
            salida.append(linea)
        faltan = sorted(i for i in ids if i not in vistos
                        and not (i[2:].isdigit() and int(i[2:]) <= archivado))
        return "\n".join(salida) + "\n", faltan

    return {"faltan": store._locked_update(ruta, cambio)}
# PUENTE-DOBLE-GATE (RUST-41): proyección Python de las operaciones puras del
# puente `gate`, para unitarios. Es la lógica que el puente delega al binario
# (copiada del Python previo al puente, sin `subprocess` ni git): paridad con
# `relay gate --payload-json`, cubierta por los snapshots `insta` del crate.
# `correr.ejecutar` NO se proyecta: el doble no lanza procesos; el unitario
# que lo necesite lo dobla (`patch.object`) o se marca @integracion.

_ASSERTION = re.compile(r"\b(assert\w*|expect)\s*[.(]|\.should\b|\bassert\s")
_SKIP = re.compile(r"@unittest\.skip\w*\b|self\.skipTest\s*\(|pytest\.mark\.skip\w*\b")
_NUEVO_TEST = re.compile(r"\+\s*(?:def test_\w*|class\s+\w*Test\b|test\s*\()")
_JUNIT_TOPE = 20 * 1024 * 1024


def _escanear_borrados(diff: str, ref: str, pruebas: set) -> list:
    out, path = [], None
    for linea in diff.splitlines():
        if linea.startswith("diff --git "):
            path = linea.split(" a/", 1)[-1].split(" b/", 1)[0]
        elif (linea.startswith("-") and not linea.startswith("---") and path
                and path in pruebas and _ASSERTION.search(linea)):
            out.append({"referencia": ref, "ruta": path, "linea": linea[1:].strip()})
    return out


def _escanear_omisiones(diff: str, ref: str, pruebas: set) -> list:
    out, path, hunk = [], None, []

    def volcar():
        if not hunk or not path or path not in pruebas:
            return
        if any(_NUEVO_TEST.search(linea) for linea in hunk):
            return
        out.extend({"referencia": ref, "ruta": path, "linea": linea[1:].strip()}
                   for linea in hunk if _SKIP.search(linea))

    for linea in diff.splitlines():
        if linea.startswith("diff --git "):
            volcar()
            hunk = []
            path = linea.split(" a/", 1)[-1].split(" b/", 1)[0]
        elif linea.startswith("@@"):
            volcar()
            hunk = []
        elif linea.startswith("+") and not linea.startswith("+++"):
            hunk.append(linea)
    volcar()
    return out


def _parsear_junit(ruta: str, test_max_s: float, conocidos) -> tuple:
    conocidos = set(conocidos or ())
    if not os.path.isfile(ruta) or os.path.getsize(ruta) == 0:
        return None, "junit declarado y no generado", {}
    if os.path.getsize(ruta) > _JUNIT_TOPE:
        return None, "reporte demasiado grande, no se parsea", {}
    try:
        raiz = ET.parse(ruta).getroot()
    except Exception:
        return None, "junit inválido, no se pudo parsear", {}
    casos = list(raiz.iter("testcase"))

    def entero(nodo, clave: str) -> int:
        try:
            return int(float(nodo.get(clave, 0)))
        except (TypeError, ValueError):
            return 0

    nombres, vistos, flaky, fallidos, errores = [], [], 0, 0, 0
    saltados, mensajes = 0, []
    corrida: dict = {}
    lentos: list = []
    if casos:
        for c in casos:
            base = c.get("name") or "?"
            id_test = f"{c.get('classname')}::{base}" if c.get("classname") else base
            try:
                seg = float(c.get("time", 0) or 0)
            except (TypeError, ValueError):
                seg = 0.0
            corrida.setdefault(id_test, []).append(round(seg * 1000, 3))
            fallo, error = c.find("failure"), c.find("error")
            if fallo is not None or error is not None:
                nombre = (f"{c.get('classname')} > {c.get('name', '?')}"
                          if c.get("classname") else c.get("name", "?"))
                if nombre in conocidos:
                    vistos.append(nombre)
                    continue
                if error is not None:
                    errores += 1
                    mensajes.append(error.get("message") or "")
                else:
                    fallidos += 1
                nombres.append(nombre)
            if c.find("skipped") is not None:
                saltados += 1
            flaky += len(c.findall("flakyFailure")) + len(c.findall("rerunFailure"))
            if test_max_s > 0 and seg > test_max_s:
                lentos.append((id_test, seg))
        tests = entero(raiz, "tests") or len(casos)
    else:
        tests = entero(raiz, "tests")
        fallidos = entero(raiz, "failures")
        errores = entero(raiz, "errors")
        saltados = entero(raiz, "skipped")
    lentos.sort(key=lambda t: -t[1])
    lentos = lentos[:10]
    return ({"tests": tests, "fallos": fallidos + errores, "fallidos": fallidos,
             "errores": errores, "saltados": saltados, "nombres": nombres,
             "conocidos": vistos, "errores_mensajes": mensajes, "flaky": flaky,
             "lentos": [{"nombre": n, "segundos": round(s, 3)} for n, s in lentos]},
            None, corrida)


def _unir(primero: dict | None, segundo: dict) -> dict:
    if primero is None:
        return {**segundo, "nombres": list(segundo.get("nombres") or []),
                "conocidos": list(segundo.get("conocidos") or []),
                "errores_mensajes": list(segundo.get("errores_mensajes") or []),
                "lentos": list(segundo.get("lentos") or [])}
    lentos = sorted((primero.get("lentos") or []) + (segundo.get("lentos") or []),
                    key=lambda d: -d.get("segundos", 0))[:10]
    return {**primero,
            **{k: (primero.get(k) or 0) + (segundo.get(k) or 0)
               for k in ("tests", "fallos", "fallidos", "errores", "saltados", "flaky")},
            "nombres": list(primero.get("nombres") or []) + list(segundo.get("nombres") or []),
            "conocidos": list(primero.get("conocidos") or []) + list(segundo.get("conocidos") or []),
            "errores_mensajes": (list(primero.get("errores_mensajes") or [])
                                 + list(segundo.get("errores_mensajes") or [])),
            "lentos": lentos}


def _proyectar_gate(carga: dict) -> dict:
    op = carga.get("op")
    if op == "carril.cupo":
        valor = carga.get("valor")
        if valor is None:
            valor = carga.get("defecto", 1)
        return {"cupo": max(0, valor)}
    if op == "carril.reclamar":
        pedidos = list(carga.get("pedidos") or [])
        concurrencia, carril = carga.get("concurrencia", 0), carga.get("carril", 0)
        por_id = {p.get("id"): p for p in pedidos}
        corriendo = [p for p in pedidos if p.get("estado") == "corriendo"]
        merges = sum(1 for p in corriendo if p.get("tipo") == "merge")
        tope = concurrencia + (carril if merges else 0)
        for pid in carga.get("orden") or []:
            p = por_id.get(pid)
            if p is None:
                continue
            if p.get("tipo") == "merge":
                if merges < concurrencia:
                    return {"id": pid}
            elif len(corriendo) < tope:
                return {"id": pid}
        return {"id": None}
    if op == "candado.escanear":
        pruebas = set(carga.get("pruebas") or [])
        solo = carga.get("solo")
        hallados = []
        if solo != "omisiones":
            hallados.extend(_escanear_borrados(carga.get("diff") or "",
                                               carga.get("referencia") or "", pruebas))
        if solo != "borrados":
            hallados.extend(_escanear_omisiones(carga.get("diff") or "",
                                                carga.get("referencia") or "", pruebas))
        return {"hallados": hallados}
    if op == "candado.resumir":
        hallados = list(carga.get("hallados") or [])
        archivos = carga.get("archivos", 3)
        rutas = sorted({h.get("ruta") for h in hallados})
        mas = f" y {len(rutas) - archivos} más" if len(rutas) > archivos else ""
        return {"texto": f"{len(hallados)} assert borrados en "
                f"{', '.join(r for r in rutas[:archivos])}{mas}"}
    if op == "junit.leer":
        resumen, aviso, tiempos = _parsear_junit(carga.get("ruta") or "",
                                                carga.get("test_max_s") or 0,
                                                carga.get("conocidos") or [])
        return {"resumen": resumen, "aviso": aviso, "tiempos": tiempos}
    if op == "junit.unir":
        return {"unido": _unir(carga.get("primero"), carga.get("segundo"))}
    if op == "junit.conteo":
        resumen = carga.get("resumen")
        if resumen is None:
            return {"conteo": None}
        return {"conteo": {"corridos": resumen["tests"], "fallidos": resumen["fallidos"],
                           "errores": resumen["errores"], "saltados": resumen["saltados"]}}
    if op == "junit.fallos":
        return {"nombres": (carga.get("resumen") or {}).get("nombres") or None}
    if op == "veredicto.verde":
        sin = carga.get("sin") or []
        verde = (carga.get("resultado") in ("ok", "ok-incremental")
                 and bool(carga.get("sha"))
                 and not ("resultados" not in sin
                          and (carga.get("modo") or "completa") == "completa"
                          and carga.get("tiene_tests") and carga.get("tests_nulo"))
                 and not carga.get("cruza"))
        return {"verde": verde}
    if op == "veredicto.conteo":
        return {"con_fallos": bool((carga.get("fallidos") or 0) or (carga.get("errores") or 0))}
    if op == "veredicto.detalle":
        nombre = "gate incremental rechazado" if carga.get("incremental") else "gate rechazado"
        detalle = f"{nombre} ({carga.get('codigo')}); se conserva el worktree"
        fallos = list(carga.get("fallos") or [])
        if fallos:
            detalle += "; tests fallidos: " + ", ".join(str(f) for f in fallos[:3])
        return {"detalle": detalle}
    if op == "repite.revisar":
        registrado, actual = carga.get("registrado"), carga.get("actual")
        if (carga.get("pr") is None or not registrado or not actual
                or registrado == actual):
            return {"fila": None}
        return {"fila": {"etapa": "reemplazado", "resultado": "reemplazado",
                         "modo": "reemplazado", "sha": registrado,
                         "tree": carga.get("tree") or "", "registrado": registrado,
                         "actual": actual, "fallos": []}}
    raise RuntimeError(f"gate/{op} sin proyección en el doble unitario")
