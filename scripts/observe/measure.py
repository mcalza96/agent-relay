#!/usr/bin/env python3
"""`medir buzon …` y `medir rojos-post-merge …`: observación solo lectura.

`buzon` mide mensajes, caracteres, tokens, lotes de `ack`, tabla por
emisor/etiqueta/clase y porcentaje citado. `rojos-post-merge` cuenta PRs con
firma, quién firmó (`.sesiones/aprobaciones.jsonl`) y gates posteriores con
`rojo_heredado` (`.sesiones/gates.jsonl`): la línea base para el cambio de
buzón técnico. Ninguno escribe en buzones, archivo, `.sesiones/` ni estado.

El recorrido buzón vivo + archivo mensual es `observa.lee_buzon` (único
lector, compartido con `observa_ack`). El buzón de un rol lo decide
`roles.buzon_de_rol`, sin literales de buzón ni de harness acá.
"""
from __future__ import annotations

import argparse
import datetime
import glob
import json
import os
import re
import sys

import messaging.mailbox as inbox
import observe.observe as observa
import core.roles as roles

# La marca de clase que deja RUTEO-POR-CLASE. Sin marca, la columna dice
# «sin clase»: el comando funciona antes y después de que ese ticket aterrice.
CLASE_RE = re.compile(r"(?:\[\s*clase\s*:\s*|\bclase\s*=\s*)([\w.-]+)", re.IGNORECASE)
SIN_CLASE = "sin clase"
SIN_ETIQUETA = "sin etiqueta"
ID_RE = re.compile(r"\bM-\d+\b")


def _dia(sent: str) -> str | None:
    """AAAA-MM-DD del sello (`inbox.FMT`); sin fecha válida = None."""
    try:
        return datetime.datetime.strptime(sent, inbox.FMT).date().isoformat()
    except (ValueError, TypeError):
        m = re.match(r"(\d{4}-\d{2}-\d{2})", sent or "")
        return m.group(1) if m else None


def _minuto(read: str) -> str | None:
    """Minuto del sello de lectura (`AAAA-MM-DD HH:MM`); sin lectura = None."""
    if read == "unread":
        return None
    m = re.match(r"(\d{4}-\d{2}-\d{2} \d{2}:\d{2})", read or "")
    return m.group(1) if m else None


def _etiqueta(texto: str) -> str:
    m = inbox.ETIQUETA_RE.match(texto or "")
    return m.group(1) if m else SIN_ETIQUETA


def _clase(texto: str) -> str:
    m = CLASE_RE.search(texto or "")
    return m.group(1).lower() if m else SIN_CLASE


def _metricas(mensajes: list) -> dict:
    caracteres = sum(len(m.text) for m in mensajes)
    lotes = {r for m in mensajes if (r := _minuto(m.read)) is not None}
    return {"mensajes": len(mensajes), "caracteres": caracteres,
            "tokens": caracteres // 4, "lotes_ack": len(lotes)}


def _buzzes(gestion: str, excluir: str | None = None) -> set[str]:
    """Buzones con filas vivas o archivadas, salvo `excluir`."""
    raiz = os.path.join(gestion, "inbox")
    nombres = set(inbox.mailboxes(raiz))
    for path in glob.glob(os.path.join(raiz, "archivo", "*.md")):
        m = inbox.ARCHIVED.match(os.path.basename(path))
        if m:
            nombres.add(m.group("pm"))
    if excluir is not None:
        nombres.discard(excluir)
    return nombres


def _citados(gestion: str, buzon: str, ventana: list, desde: str, hasta: str) -> int:
    """Recibidos cuyo `M-NNN` aparece en un envío del buzón a otro buzón."""
    ids = {m.id for m in ventana}
    citados: set[str] = set()
    for pm in sorted(_buzzes(gestion, excluir=buzon)):
        for m in observa.lee_buzon(gestion, pm):
            if m.sender != buzon:
                continue
            dia = _dia(m.sent)
            if dia is None or not (desde <= dia <= hasta):
                continue
            citados.update(mid for mid in ID_RE.findall(m.text) if mid in ids)
    return len(citados)


def medir_buzon(gestion: str, buzon: str, desde: str, hasta: str) -> dict:
    """Medición de `buzon` en la ventana cerrada [desde, hasta]."""
    for fecha in (desde, hasta):
        try:
            datetime.date.fromisoformat(fecha)
        except ValueError as exc:
            raise ValueError(f"fecha inválida: {fecha}") from exc
    if desde > hasta:
        raise ValueError(f"ventana invertida: {desde} > {hasta}")

    ventana = []
    for m in observa.lee_buzon(gestion, buzon):
        dia = _dia(m.sent)
        if dia is not None and desde <= dia <= hasta:
            ventana.append(m)

    por_dia: dict[str, list] = {}
    for m in ventana:
        por_dia.setdefault(_dia(m.sent), []).append(m)
    diario = {dia: _metricas(msgs) for dia, msgs in sorted(por_dia.items())}

    tabla: dict[tuple[str, str, str], list[int]] = {}
    for m in ventana:
        clave = (m.sender, _etiqueta(m.text), _clase(m.text))
        fila = tabla.setdefault(clave, [0, 0])
        fila[0] += 1
        fila[1] += len(m.text)
    filas = [{"emisor": emisor, "etiqueta": etiqueta, "clase": clase,
              "mensajes": n, "tokens": chars // 4}
             for (emisor, etiqueta, clase), (n, chars) in sorted(tabla.items())]

    n_citados = _citados(gestion, buzon, ventana, desde, hasta)
    total = len(ventana)
    return {"buzon": buzon, "desde": desde, "hasta": hasta,
            "por_dia": diario, "total": _metricas(ventana),
            "por_emisor_etiqueta_clase": filas,
            "citados": {"n": n_citados, "de": total,
                        "pct": round(100 * n_citados / total) if total else 0}}


def _texto(r: dict) -> str:
    lineas = [f"buzón: {r['buzon']}", f"ventana: {r['desde']} → {r['hasta']}", ""]
    lineas.append(f"{'día':<12}{'mensajes':>10}{'caracteres':>12}{'tokens':>10}{'lotes_ack':>11}")
    for dia, m in [*r["por_dia"].items(), ("total", r["total"])]:
        lineas.append(f"{dia:<12}{m['mensajes']:>10}{m['caracteres']:>12}"
                      f"{m['tokens']:>10}{m['lotes_ack']:>11}")
    lineas += ["", "por emisor / etiqueta / clase:",
               f"{'emisor':<20}{'etiqueta':<16}{'clase':<16}{'mensajes':>10}{'tokens':>10}"]
    for f in r["por_emisor_etiqueta_clase"]:
        lineas.append(f"{f['emisor']:<20}{f['etiqueta']:<16}{f['clase']:<16}"
                      f"{f['mensajes']:>10}{f['tokens']:>10}")
    c = r["citados"]
    lineas += ["", f"citados: {c['n']}/{c['de']} ({c['pct']}%)"]
    return "\n".join(lineas)


def _jsonl(ruta: str) -> list[dict]:
    """Filas dict de un jsonl; archivo ausente o roto = sin datos (solo lectura)."""
    try:
        with open(ruta, encoding="utf-8") as archivo:
            lineas = archivo.read().splitlines()
    except OSError:
        return []
    filas = []
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict):
            filas.append(fila)
    return filas


def medir_rojos_post_merge(gestion: str, desde: str, hasta: str) -> dict:
    """PRs firmados y gates con `rojo_heredado` posteriores, por día.

    Solo lectura de `.sesiones/aprobaciones.jsonl` y `.sesiones/gates.jsonl`.
    La UI se infiere de la política que dejó huella en la firma: si aparece
    `po` la PR es con UI (`merge_autoriza`); si solo `tecnica`, sin UI
    (`merge_autoriza_sin_ui`). Un gate con `rojo_heredado` cuenta solo si su
    día está en la ventana y no es anterior al de la firma de esa PR.
    """
    for fecha in (desde, hasta):
        try:
            datetime.date.fromisoformat(fecha)
        except ValueError as exc:
            raise ValueError(f"fecha inválida: {fecha}") from exc
    if desde > hasta:
        raise ValueError(f"ventana invertida: {desde} > {hasta}")

    sesiones = os.path.join(gestion, ".sesiones")
    por_pr: dict[int, dict] = {}
    for fila in _jsonl(os.path.join(sesiones, "aprobaciones.jsonl")):
        pr = fila.get("pr")
        dia = _dia(fila.get("fecha") or "")
        if not isinstance(pr, int) or isinstance(pr, bool) or dia is None:
            continue
        if not (desde <= dia <= hasta):
            continue
        dato = por_pr.setdefault(pr, {"dia": dia, "por": set()})
        if dia < dato["dia"]:
            dato["dia"] = dia
        if fila.get("por") in ("po", "tecnica"):
            dato["por"].add(fila["por"])

    merges = [{"pr": pr, "dia": d["dia"], "con_ui": "po" in d["por"],
               "firmas": sorted(d["por"])} for pr, d in sorted(por_pr.items())]

    rojos = []
    for fila in _jsonl(os.path.join(sesiones, "gates.jsonl")):
        if not fila.get("rojo_heredado"):
            continue
        dia = _dia(fila.get("inicio") or fila.get("fin") or "")
        if dia is None or not (desde <= dia <= hasta):
            continue
        merge_dia = por_pr.get(fila.get("pr"), {}).get("dia")
        if merge_dia is not None and dia < merge_dia:
            continue
        rojos.append({"pr": fila.get("pr"), "dia": dia})

    def filas_del_dia(dia: str) -> dict:
        ms = [m for m in merges if m["dia"] == dia]
        firmas: dict[str, int] = {}
        for m in ms:
            for rol in m["firmas"]:
                firmas[rol] = firmas.get(rol, 0) + 1
        return {"merges": len(ms),
                "sin_ui": sum(not m["con_ui"] for m in ms),
                "con_ui": sum(m["con_ui"] for m in ms),
                "firmas": firmas,
                "rojos_heredados": sum(r["dia"] == dia for r in rojos)}

    diario = {dia: filas_del_dia(dia) for dia in sorted(
        {m["dia"] for m in merges} | {r["dia"] for r in rojos})}
    total = {"merges": len(merges),
             "sin_ui": sum(not m["con_ui"] for m in merges),
             "con_ui": sum(m["con_ui"] for m in merges),
             "firmas": {rol: sum(rol in m["firmas"] for m in merges)
                        for rol in ("po", "tecnica")},
             "rojos_heredados": len(rojos)}
    return {"desde": desde, "hasta": hasta, "por_dia": diario,
            "total": total, "merges": merges, "rojos": rojos}


def _texto_rojos(r: dict) -> str:
    lineas = [f"ventana: {r['desde']} → {r['hasta']}", "",
              f"{'día':<12}{'merges':>8}{'sin_ui':>8}{'con_ui':>8}{'rojos_heredados':>17}"]
    for dia, m in [*r["por_dia"].items(), ("total", r["total"])]:
        lineas.append(f"{dia:<12}{m['merges']:>8}{m['sin_ui']:>8}{m['con_ui']:>8}"
                      f"{m['rojos_heredados']:>17}")
    lineas += ["", "firmas (por PR): " + ", ".join(
        f"{rol}={n}" for rol, n in sorted(r["total"]["firmas"].items()))]
    return "\n".join(lineas)


def _parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(prog="medir", description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="comando", required=True)
    p = sub.add_parser("buzon", help="mide el buzón de un rol o uno dado")
    p.add_argument("gestion", help="carpeta de la gestión (la que contiene inbox/)")
    orig = p.add_mutually_exclusive_group(required=True)
    orig.add_argument("--rol", help="rol cuyo buzón declara la config")
    orig.add_argument("--buzon", help="nombre del buzón a medir")
    p.add_argument("--desde", required=True, help="AAAA-MM-DD (inclusive)")
    p.add_argument("--hasta", help="AAAA-MM-DD (inclusive)")
    p.add_argument("--json", action="store_true", help="salida JSON")
    r = sub.add_parser("rojos-post-merge", help="PRs mergeados y rojos heredados posteriores")
    r.add_argument("gestion", help="carpeta de la gestión (la que contiene .sesiones/)")
    r.add_argument("--desde", required=True, help="AAAA-MM-DD (inclusive)")
    r.add_argument("--hasta", help="AAAA-MM-DD (inclusive)")
    r.add_argument("--json", action="store_true", help="salida JSON")
    return ap


def main(argv=None) -> int:
    args = _parser().parse_args(sys.argv[1:] if argv is None else argv)
    if args.comando == "rojos-post-merge":
        hasta = args.hasta or datetime.date.today().isoformat()
        try:
            r = medir_rojos_post_merge(args.gestion, args.desde, hasta)
        except ValueError as exc:
            print(f"medir: {exc}", file=sys.stderr)
            return 2
        print(json.dumps(r, ensure_ascii=False, indent=2, sort_keys=True) if args.json
              else _texto_rojos(r))
        return 0
    if args.buzon:
        buzon = args.buzon
    else:
        buzon = roles.buzon_de_rol(args.rol, args.gestion)
        if not buzon:
            print(f"sin buzón declarado para el rol {args.rol}", file=sys.stderr)
            return 2
    hasta = args.hasta or datetime.date.today().isoformat()
    try:
        r = medir_buzon(args.gestion, buzon, args.desde, hasta)
    except ValueError as exc:
        print(f"medir: {exc}", file=sys.stderr)
        return 2
    print(json.dumps(r, ensure_ascii=False, indent=2, sort_keys=True) if args.json
          else _texto(r))
    return 0


if __name__ == "__main__":
    sys.exit(main())
