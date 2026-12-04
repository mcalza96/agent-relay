"""Lector único del JUnit del gate: conteo, nombres y tiempos en un solo parseo.

Puente (RUST-41): la misma API pública; el parseo vive en
`relay gate --payload-json` (`junit.leer`, `junit.unir`, `junit.conteo`,
`junit.fallos`). Los umbrales, los conocidos del árbol, los avisos y el
JSONL de tiempos siguen aquí.
"""
from __future__ import annotations

import json
import os

import core.thresholds as umbrales

JUNIT_TOPE_BYTES = 20 * 1024 * 1024


def tiempos(ruta: str) -> dict[str, list[float]]:
    """Historial de tiempos en ms por id, desde el JSONL del cronómetro.

    El JUnit se lee una sola vez en `_parsear`; aquí solo se lee el JSONL
    hermano de `gates.jsonl` (TIEMPOS-JUNIT, enmienda 1).
    """
    historial: dict[str, list[float]] = {}
    try:
        with open(ruta, encoding="utf-8") as f:
            for linea in f:
                try:
                    fila = json.loads(linea)
                    id_test, ms = fila["id"], float(fila["ms"])
                except (ValueError, KeyError, TypeError):
                    continue
                historial.setdefault(id_test, []).append(ms)
    except OSError:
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


def _llamar(carga: dict) -> dict:
    from core import rust_puente
    return rust_puente.llamar("gate", carga)


def _parsear(ruta: str, test_max_s: float = 0, conocidos: frozenset = frozenset()) -> tuple:
    """Único parseo del JUnit: (resumen|None, aviso|None, tiempos por id).

    `nombres` usa `classname > name`, el formato de `fallos-conocidos.txt` de
    vitest. `flaky` cuenta `<flakyFailure>`/`<rerunFailure>` aparte: son aviso,
    no cambian `fallos` ni el veredicto. Por encima del tope no se parsea
    ninguna parte, incluidos los tiempos (enmienda 1).
    """
    salida = _llamar({"op": "junit.leer", "ruta": ruta,
                      "test_max_s": test_max_s, "conocidos": sorted(conocidos)})
    return salida["resumen"], salida["aviso"], salida["tiempos"]


def _leer_junit_xml(ruta: str, test_max_s: float = 0) -> tuple:
    """(resumen|None, aviso|None) para el trinquete; un solo parseo."""
    resumen, aviso, _ = _parsear(ruta, test_max_s)
    return resumen, aviso


def _conocidos(temporal: str, project: str) -> frozenset:
    """Nombres de `fallos_conocidos` (contrato), leídos del árbol probado: un nombre por línea, `#` comenta."""
    from core import receipt_contract as contrato
    relativo = contrato.fallos_conocidos(project)
    try:
        with open(os.path.join(temporal, relativo), encoding="utf-8") as f:
            return frozenset(ln.strip() for ln in f if ln.strip() and not ln.lstrip().startswith("#"))
    except (OSError, TypeError):
        return frozenset()


def _leer_junit(temporal: str, relativo: str, project: str) -> tuple:
    """(resumen|None, avisos) del JUnit declarado. Nunca lanza.

    El único parseo devuelve el resultado y los tiempos a la vez: el JUnit
    grande no se vuelve a abrir para tomar los tiempos (enmienda 1).
    """
    criterios = umbrales.leer(project)
    conocidos = _conocidos(temporal, project)
    resumen, aviso, corrida = _parsear(os.path.join(temporal, relativo),
                                       criterios["pt_test_max_s"], conocidos)
    if resumen is None:
        return None, [aviso]
    fallos_max, test_max_s = criterios["pt_fallos_max"], criterios["pt_test_max_s"]
    avisos = []
    if conocidos - set(resumen["conocidos"]):
        avisos.append(f"{len(conocidos - set(resumen['conocidos']))} fallos conocidos ya pasan: sácalos de la lista")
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
    # TIEMPOS-JUNIT (solo aviso): el mismo parseo alimenta el JSONL hermano de
    # `gates.jsonl`; `frontera` juzga la mediana de las últimas 5 corridas.
    try:
        import gate.boundary as frontera
        import core.config as gestion
        ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", frontera.DURACIONES)
        _registrar_tiempos(ruta, corrida)
        avisos.extend(frontera.avisos_tiempo(tiempos(ruta), project))
    except Exception:
        pass
    return resumen, avisos


# LIBRO-GATE-INDEXADO: un solo tope (el K del ticket) para los avisos de tiempo de la fila.
LIBRO_AVISOS_TIEMPO = umbrales.libro_gate_avisos_k


def para_libro(avisos: list | None) -> list | None:
    """Avisos tal como van a la fila de `gates.jsonl` (LIBRO-SIN-AVISOS-GLOBALES).

    Los avisos de tiempo de `frontera` juzgan el historial global, no la
    corrida: cada fila copiaba la misma lista de ~530 tests (108 de 111 MB
    del libro). La fila guarda los primeros y un resumen; el detalle vive en
    el JSONL de duraciones y `frontera.avisos_tiempo` lo recalcula.
    """
    if not avisos:
        return avisos
    tiempo = [a for a in avisos if isinstance(a, str) and " ms en " in a and ": mediana " in a]
    if len(tiempo) <= LIBRO_AVISOS_TIEMPO:
        return avisos
    resto = [a for a in avisos if a not in tiempo]
    return resto + tiempo[:LIBRO_AVISOS_TIEMPO] + [
        f"{len(tiempo) - LIBRO_AVISOS_TIEMPO} avisos de tiempo más ({len(tiempo)} en total; "
        "detalle en frontera.avisos_tiempo)"]


TOPE_FILA_BYTES = 64 * 1024


def fila_para_libro(fila: dict) -> dict:
    """La fila tal como se escribe en `gates.jsonl`: única puerta de tamaño del libro.

    LIBRO-SIN-AVISOS-GLOBALES + LIBRO-GATE-INDEXADO. Del libro solo se leen
    conteos y `fallos`; el detalle completo vive en el log del gate. Sin mutar la fila del llamador:
    - `avisos`: acotados por `para_libro`; `avisos_n` guarda la cantidad real.
    - `junit`: sin las listas (`nombres` duplica `fallos`; `errores_mensajes`,
      `lentos`, etc. se descartan); quedan los contadores.
    """
    out = dict(fila)
    if isinstance(out.get("avisos"), list):
        out["avisos_n"] = len(out["avisos"])
        out["avisos"] = para_libro(out["avisos"])
    junit = out.get("junit")
    if isinstance(junit, dict) and any(isinstance(v, list) for v in junit.values()):
        out["junit"] = {k: v for k, v in junit.items() if not isinstance(v, list)}
    return out


def conteo(resumen: dict | None) -> dict | None:
    """El conteo de la fila, siempre del JUnit leído por `_leer_junit`."""
    return _llamar({"op": "junit.conteo", "resumen": resumen})["conteo"]


def _fallos(resumen: dict | None) -> list | None:
    """Nombres del JUnit: único lector de fallos del gate."""
    return _llamar({"op": "junit.fallos", "resumen": resumen})["nombres"]


def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0
