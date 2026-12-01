#!/usr/bin/env python3
"""Fotos de mejora y mediciones posteriores para una gestión registrada."""
from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import sys
import tomllib

import observe.observe as observa
import core.thresholds as umbrales

ARCHIVO = "indicadores.jsonl"


def configuracion(gestion: str) -> dict:
    for nombre in (".agent-relay/config.toml", ".scrum.toml", "scrum.toml"):
        try:
            with open(os.path.join(gestion, nombre), "rb") as f:
                seccion = tomllib.load(f).get("mejora", {})
            return seccion if isinstance(seccion, dict) else {}
        except (OSError, tomllib.TOMLDecodeError):
            continue
    return {}


def medir(gestion: str, proyecto: str | None = None, ahora: dt.datetime | None = None) -> dict:
    """Método único de medición para la foto y el seguimiento."""
    cfg = dict(umbrales.MEJORA_POR_DEFECTO)
    declarada = configuracion(gestion)
    if isinstance(declarada.get("intervalo_h"), (int, float)) and declarada["intervalo_h"] > 0:
        cfg["intervalo_h"] = declarada["intervalo_h"]
    if isinstance(declarada.get("n_minima"), int) and declarada["n_minima"] >= 0:
        cfg["n_minima"] = declarada["n_minima"]
    indicadores = observa.indicadores(gestion)
    activados = declarada.get("indicadores")
    if isinstance(activados, list):
        indicadores = {k: v for k, v in indicadores.items() if k in activados}
    return {"fecha": (ahora or dt.datetime.now(dt.timezone.utc)).isoformat(),
            "proyecto": proyecto or os.path.basename(os.path.abspath(gestion)),
            "intervalo_h": cfg["intervalo_h"], "n_minima": cfg["n_minima"],
            "indicadores": indicadores}


def registrar(gestion: str, fila: dict) -> None:
    carpeta = os.path.join(gestion, ".sesiones")
    os.makedirs(carpeta, exist_ok=True)
    with open(os.path.join(carpeta, ARCHIVO), "a", encoding="utf-8") as f:
        f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")


def programar(gestion: str, cierre: str, indicador: str, proyecto: str | None = None) -> dict:
    cerrado = dt.datetime.fromisoformat(cierre.replace("Z", "+00:00"))
    if cerrado.tzinfo is None:
        cerrado = cerrado.replace(tzinfo=dt.timezone.utc)
    fila = {"tipo": "medicion_programada", "proyecto": proyecto or os.path.basename(os.path.abspath(gestion)),
            "indicador": indicador, "cierre": cerrado.isoformat(),
            "fecha_programada": (cerrado + dt.timedelta(days=2)).isoformat(), "metodo": "medir"}
    registrar(gestion, fila)
    return fila


def medir_programada(gestion: str, programacion: dict, ahora: dt.datetime | None = None) -> dict:
    """Mide con la función compartida y registra una sola vez por programación."""
    ruta_datos = os.path.join(gestion, ".sesiones", ARCHIVO)
    if os.path.isfile(ruta_datos):
        with open(ruta_datos, encoding="utf-8") as f:
            for linea in f:
                previa = json.loads(linea)
                if (previa.get("tipo") == "medicion_realizada"
                        and previa.get("medicion_de") == programacion["fecha_programada"]
                        and previa.get("indicador_objetivo") == programacion["indicador"]
                        and previa.get("proyecto") == programacion.get("proyecto")):
                    return previa
    fila = medir(gestion, programacion.get("proyecto"), ahora)
    nombre = programacion["indicador"]
    fila.update(tipo="medicion_realizada", medicion_de=programacion["fecha_programada"],
                indicador_objetivo=nombre)
    fila["resultado"] = fila["indicadores"].get(nombre, {"valor": None, "n": 0, "ciego": True})
    ruta = os.path.join(gestion, "observabilidad", "MECANISMOS.md")
    if os.path.isfile(ruta):
        with open(ruta, encoding="utf-8") as f:
            lineas = f.readlines()
        for i, linea in enumerate(lineas):
            if linea.startswith("|") and nombre in linea:
                sufijo = f"; medición {fila['fecha']}: {fila['resultado']['valor']} (n={fila['resultado']['n']})"
                lineas[i] = linea.rstrip("\n")[:-2] + sufijo + " |\n" if linea.endswith("|\n") else linea + sufijo + "\n"
                with open(ruta, "w", encoding="utf-8") as f:
                    f.writelines(lineas)
                break
    registrar(gestion, fila)
    return fila


def main(argv=None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("gestion")
    parser.add_argument("--proyecto")
    sub = parser.add_subparsers(dest="accion", required=True)
    sub.add_parser("foto")
    programar_parser = sub.add_parser("programar")
    programar_parser.add_argument("--cierre", required=True)
    programar_parser.add_argument("--indicador", required=True)
    sub.add_parser("mediciones-pendientes")
    args = parser.parse_args(argv)
    if args.accion == "foto":
        fila = medir(args.gestion, args.proyecto)
        registrar(args.gestion, fila)
    elif args.accion == "programar":
        fila = programar(args.gestion, args.cierre, args.indicador, args.proyecto)
    else:
        ruta = os.path.join(args.gestion, ".sesiones", ARCHIVO)
        try:
            with open(ruta, encoding="utf-8") as f:
                filas = [json.loads(linea) for linea in f if linea.strip()]
        except FileNotFoundError:
            filas = []
        hechas = {(f.get("medicion_de"), f.get("indicador_objetivo"), f.get("proyecto"))
                  for f in filas if f.get("tipo") == "medicion_realizada"}
        ahora = dt.datetime.now(dt.timezone.utc)
        resultados = []
        for pendiente in filas:
            if pendiente.get("tipo") != "medicion_programada":
                continue
            clave = (pendiente["fecha_programada"], pendiente["indicador"], pendiente.get("proyecto"))
            vence = dt.datetime.fromisoformat(pendiente["fecha_programada"])
            if vence <= ahora and clave not in hechas:
                resultado = medir_programada(args.gestion, pendiente, ahora)
                resultados.append(resultado)
                hechas.add(clave)
        print(json.dumps(resultados, ensure_ascii=False, sort_keys=True))
        return 0
    print(json.dumps(fila, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
