#!/usr/bin/env python3
"""Lectura de fallos del gate: salida unittest y reportes JUnit (lector único)."""
from __future__ import annotations

import json
import os
import re
import xml.etree.ElementTree as ET

_FALLO_RE = re.compile(r"^(?:FAIL|ERROR): .+$", re.MULTILINE)
# unittest delimita cada detalle de fallo con una línea de 70 '=' antes del
# encabezado FAIL/ERROR. Ese marco es del runner principal, no de los
# `OK`/`FAILED` que puedan intercalar subprocesos anidados en el traceback.
_ENCABEZADO_FALLO_RE = re.compile(r"^={20,}[ \t]*\r?\n((?:FAIL|ERROR): .+)$", re.MULTILINE)
_RAN_RE = re.compile(r"^Ran (\d+) tests? in ", re.MULTILINE)
_RESUMEN_RE = re.compile(r"^(?:OK|FAILED)\b(?: \(([^)]*)\))?", re.MULTILINE)


def _fallos_unittest(salida: str) -> list | None:
    """Líneas FAIL/ERROR del runner principal (el de más tests): sin JUnit el
    conteo dice «2 fallidos» pero no dice cuáles; ignora resúmenes anidados.

    Si la principal cerró en OK, sus FAIL/ERROR visibles son de corridas
    anidadas (rojos esperados que los tests capturan e imprimen): nombrarlos
    culparía al test equivocado y el rojo real es post-suite, así que None (la
    causa queda en el log completo que guarda el gate). Solo la principal en
    FAILED (o sin resumen legible) nombra.
    """
    ran = list(_RAN_RE.finditer(salida or ""))
    if not ran:
        return None
    fin = max(ran, key=lambda m: int(m.group(1))).start()
    principal = max(ran, key=lambda m: int(m.group(1)))
    resumen = _RESUMEN_RE.search(salida, principal.end())
    if (resumen is not None and resumen.group(0).startswith("OK")
            and not _RAN_RE.search(salida, principal.end(), resumen.start())):
        return None  # la suite pasó: el rojo vino después, ver el log
    # Ancla el inicio en el encabezado real de unittest, no en el último
    # resumen: una corrida anidada puede imprimir su `OK` entre el FAIL de la
    # principal y el `Ran N` principal y, antes, eso dejaba el rango vacío.
    marca = _ENCABEZADO_FALLO_RE.search(salida, 0, fin)
    if marca:
        inicio = marca.start(1)
    else:
        resumenes = list(_RESUMEN_RE.finditer(salida, 0, fin))
        inicio = resumenes[-1].end() if resumenes else 0
    return [m.group(0).strip() for m in _FALLO_RE.finditer(salida, inicio, fin)] or None


JUNIT_TOPE_BYTES = 20 * 1024 * 1024


def tiempos(ruta: str) -> dict[str, list[float]]:
    """Historial de tiempos en ms por id, desde un JUnit o desde un JSONL.

    Lector único de tiempos (GATE-JUNIT-FALLOS), hermano del lector de fallos:
    toma `time` de cada `testcase` (segundos) o `ms` de cada fila del JSONL que
    escribe el cronómetro. El id `archivo::test` conserva el archivo y el test.
    Nunca lanza: lo que no se puede leer simplemente no aporta tiempos.
    """
    historial: dict[str, list[float]] = {}
    try:
        if str(ruta).endswith(".xml"):
            for caso in ET.parse(ruta).getroot().iter("testcase"):
                try:
                    ms = round(float(caso.get("time", 0) or 0) * 1000, 3)
                except (TypeError, ValueError):
                    continue
                id_test = caso.get("name") or "?"
                if caso.get("classname"):
                    id_test = f"{caso.get('classname')}::{id_test}"
                historial.setdefault(id_test, []).append(ms)
        elif os.path.isfile(ruta):
            with open(ruta, encoding="utf-8") as f:
                for linea in f:
                    try:
                        fila = json.loads(linea)
                        id_test, ms = fila["id"], float(fila["ms"])
                    except (ValueError, KeyError, TypeError):
                        continue
                    historial.setdefault(id_test, []).append(ms)
    except (OSError, ET.ParseError, ValueError):
        return {}
    return historial


def _registrar_tiempos(ruta: str, corrida: dict[str, list[float]]) -> None:
    """Anexa al JSONL los tiempos de una corrida, sin cambiar el veredicto."""
    if not corrida:
        return
    try:
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "a", encoding="utf-8") as f:
            for id_test, valores in corrida.items():
                for ms in valores:
                    f.write(json.dumps({"id": id_test, "ms": ms},
                                       ensure_ascii=False) + "\n")
    except OSError:
        pass


def _leer_junit_xml(ruta: str, test_max_s: float = 0) -> tuple:
    """Único parseo del JUnit: (resumen|None, aviso|None). Nunca lanza.

    `nombres` usa `classname > name`, el formato de `fallos-conocidos.txt` de
    vitest. `flaky` cuenta `<flakyFailure>`/`<rerunFailure>` aparte: son aviso,
    no cambian `fallos` ni el veredicto.
    """
    if not os.path.isfile(ruta) or os.path.getsize(ruta) == 0:
        return None, "junit declarado y no generado"
    if os.path.getsize(ruta) > JUNIT_TOPE_BYTES:
        return None, "reporte demasiado grande, no se parsea"
    try:
        raiz = ET.parse(ruta).getroot()
    except Exception:
        return None, "junit inválido, no se pudo parsear"
    casos = list(raiz.iter("testcase"))

    def _entero(nodo, clave: str) -> int:
        try:
            return int(float(nodo.get(clave, 0)))
        except (TypeError, ValueError):
            return 0

    nombres, flaky, fallos, saltados = [], 0, 0, 0
    if casos:
        tests = len(casos)
        for c in casos:
            if c.find("failure") is not None or c.find("error") is not None:
                fallos += 1
                nombre = c.get("name", "?")
                if c.get("classname"):
                    nombre = f"{c.get('classname')} > {nombre}"
                nombres.append(nombre)
            if c.find("skipped") is not None:
                saltados += 1
            flaky += len(c.findall("flakyFailure")) + len(c.findall("rerunFailure"))
    else:
        tests = _entero(raiz, "tests")
        fallos = _entero(raiz, "failures") + _entero(raiz, "errors")
        saltados = _entero(raiz, "skipped")
    lentos: list = []
    if casos and test_max_s > 0:
        for c in casos:
            try:
                seg = float(c.get("time", 0) or 0)
            except (TypeError, ValueError):
                continue
            if seg > test_max_s:
                nombre = c.get("name", "?")
                if c.get("classname"):
                    nombre = f"{c.get('classname')}::{nombre}"
                lentos.append((nombre, seg))
        lentos.sort(key=lambda t: -t[1])
        lentos = lentos[:10]
    resumen = {"tests": tests, "fallos": fallos, "saltados": saltados,
               "nombres": nombres, "flaky": flaky,
               "lentos": [{"nombre": n, "segundos": round(s, 3)} for n, s in lentos]}
    return resumen, None


def _leer_junit(temporal: str, relativo: str, project: str) -> tuple:
    """(resumen|None, avisos) del JUnit declarado. Nunca lanza: lo que falte
    o no se pueda leer es un aviso, no un rojo."""
    import umbrales
    criterios = umbrales.leer(project)
    resumen, aviso = _leer_junit_xml(os.path.join(temporal, relativo),
                                     criterios["pt_test_max_s"])
    if resumen is None:
        return None, [aviso]
    fallos_max, test_max_s = criterios["pt_fallos_max"], criterios["pt_test_max_s"]
    avisos = []
    if resumen["tests"] == 0:
        avisos.append("el JUnit no trae ningún test")
    if resumen["fallos"] > fallos_max:
        avisos.append(f"gate verde con {resumen['fallos']} tests fallando en el JUnit")
    if resumen["flaky"]:
        avisos.append(f"flaky: {resumen['flaky']}")
    if resumen["lentos"]:
        tope_txt = str(int(test_max_s)) if float(test_max_s) == int(test_max_s) else str(test_max_s)
        detalle = ", ".join(f"{d['nombre']} ({d['segundos']:.1f} s)" for d in resumen["lentos"])
        avisos.append(f"{len(resumen['lentos'])} tests sobre {tope_txt} s: {detalle}")
    # TIEMPOS-JUNIT (solo aviso): el mismo lector acumula los tiempos del
    # JUnit en el JSONL hermano de `gates.jsonl`; `frontera` juzga la mediana
    # de las últimas 5 corridas. Ningún fallo aquí cambia el veredicto.
    try:
        import frontera
        import gestion
        ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", frontera.DURACIONES)
        corrida = tiempos(os.path.join(temporal, relativo))
        _registrar_tiempos(ruta, corrida)
        avisos.extend(frontera.avisos_tiempo(tiempos(ruta), project))
    except Exception:
        pass
    return resumen, avisos


def _fallos(salida: str, politica=None) -> list | None:
    """Nombres del JUnit cuando hay; si no, los del log con regex de unittest."""
    if politica and politica[0] is not None:
        return politica[0].get("nombres") or None
    return _fallos_unittest(salida)
