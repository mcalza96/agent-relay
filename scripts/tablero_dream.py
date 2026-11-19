#!/usr/bin/env python3
"""Tablero HTML estatico de avances y metricas (epica DREAM, F6).

Solo stdlib, sin servidor. Lee con los MISMOS parsers del flujo (los
reutiliza, no los duplica):

- `epic-*/STATUS.md`: `cierre_auto._celdas` + `status.estado_de`.
- `.sesiones/metricas.jsonl`: `dream._leer_filas` + `dream._agregar`.
- `inbox/.wakes.log`: ruta de `despertar_nucleo.ruta_log` (mismo formato).
- `inbox/.bloqueos.log`: `firmas._linea_bloqueo`.
- PR abiertos: `pr_watch._pulls` sobre `pr_watch._gh` (`gh` solo lectura).

Si una fuente falta, su seccion lo dice en vez de romperse. No escribe
gestion ni inbox: la salida va a `--salida` (por defecto
`./tablero-dream.html`).

Decision fuera del ticket: "espera al dueno" = fila cuyo estado del flujo es
`reported` o `returned` (espera revision/cierre del dueno); el resto no.
"""
from __future__ import annotations

import argparse
import datetime
import glob
import html
import json
import os
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cierre_auto  # noqa: E402
import despertar_nucleo  # noqa: E402
import dream  # noqa: E402
import firmas  # noqa: E402
import pr_watch  # noqa: E402
import status  # noqa: E402

RECENTES = 20
ESPERA_DUENO = ("reported", "returned")


class _Ausente(Exception):
    """La fuente no esta: la seccion lo dice en vez de romperse."""


def _hoy() -> datetime.date:
    return datetime.date.today()


def edad(updated: str, hoy: datetime.date | None = None) -> int | None:
    """Dias desde la fecha `Updated` (primer token `AAAA-MM-DD`). None si no parsea."""
    hoy = hoy or _hoy()
    token = (updated or "").strip().split()
    if not token:
        return None
    try:
        fecha = datetime.date.fromisoformat(token[0])
    except ValueError:
        return None
    return (hoy - fecha).days


def espera_dueno(estado: str | None) -> bool:
    """La fila espera revision/cierre del dueno: `reported` o `returned`."""
    return (estado or "") in ESPERA_DUENO


def lineas(gestion: str) -> tuple[list[dict], list[str]]:
    """Filas de los `epic-*/STATUS.md` con el parser del flujo.

    Retorna (filas, rutas). Cada fila: ticket, lane, estado (crudo), flujo
    (`status.estado_de`), espera (bool), agent, report, updated, edad.
    """
    rutas = sorted(glob.glob(os.path.join(gestion, "epic-*", "STATUS.md")))
    if not rutas:
        raise _Ausente(f"sin epic-*/STATUS.md en {gestion}")
    filas: list[dict] = []
    for ruta in rutas:
        try:
            with open(ruta, encoding="utf-8") as f:
                contenido = f.read()
        except OSError as exc:
            raise _Ausente(f"no se pudo leer {ruta}: {exc}")
        for linea in contenido.split("\n"):
            celdas = cierre_auto._celdas(linea)
            if not celdas or len(celdas) < 4:
                continue
            if celdas[0].strip().lower() == "ticket":
                continue
            flujo = status.estado_de(celdas[3])
            actualizado = celdas[6] if len(celdas) > 6 else ""
            filas.append({
                "ticket": celdas[0],
                "lane": celdas[1] if len(celdas) > 1 else "",
                "estado": celdas[3],
                "flujo": flujo,
                "espera": espera_dueno(flujo),
                "agent": celdas[4] if len(celdas) > 4 else "",
                "report": celdas[5] if len(celdas) > 5 else "",
                "updated": actualizado,
                "edad": edad(actualizado),
            })
    return filas, rutas


def resumen_firmas(gestion: str) -> dict:
    """Firmas agregadas con el parser del flujo (`dream` + `firmas`).

    Retorna {por_clase: {clase: {firmas, n, devs}}, top: [...]}.
    """
    try:
        filas = dream._leer_filas(gestion)
    except (ValueError, OSError) as exc:
        raise _Ausente(str(exc))
    agregadas = dream._agregar(filas)
    por_clase: dict[str, dict] = {}
    for f in agregadas:
        c = por_clase.setdefault(f["clase"], {"firmas": 0, "n": 0, "devs": set()})
        c["firmas"] += 1
        c["n"] += f["n"]
    for fila in filas:
        dev = fila.get("gen_ai.conversation.id")
        for firma in fila.get("firmas") or []:
            if isinstance(firma, dict) and firma.get("clase") and dev:
                por_clase.setdefault(firma["clase"],
                                     {"firmas": 0, "n": 0, "devs": set()})["devs"].add(dev)
    for c in por_clase.values():
        c["devs"] = len(c["devs"])
    top = sorted(agregadas, key=lambda f: (-f["n"], f["clase"], f["clave"]))[:5]
    return {"por_clase": por_clase, "top": top,
            "sesiones": len(filas)}


def recientes(path: str, n: int = RECENTES) -> list[str]:
    """Ultimas `n` lineas no vacias de un log. Falta el archivo -> _Ausente."""
    try:
        with open(path, encoding="utf-8") as f:
            lineas_log = [l.rstrip("\n") for l in f if l.strip()]
    except FileNotFoundError:
        raise _Ausente(f"fuente ausente: {path} no existe")
    except OSError as exc:
        raise _Ausente(f"fuente ausente: {path} no legible ({exc})")
    return lineas_log[-n:]


def bloqueos(path: str, n: int = RECENTES) -> list[dict]:
    """Lineas recientes de `.bloqueos.log` parseadas con `firmas._linea_bloqueo`."""
    out = []
    for linea in recientes(path, n):
        parsed = firmas._linea_bloqueo(linea)
        if parsed is None:
            out.append({"cruda": linea, "sid": "", "cmd": "", "regla": "?"})
        else:
            sid, cmd, regla = parsed
            out.append({"cruda": linea, "sid": sid, "cmd": cmd, "regla": regla})
    return out


def prs_abiertos(repo: str) -> tuple[str, list[dict]]:
    """PR abiertos contra main con el parser del flujo (`pr_watch._pulls`).

    Retorna (nombre_repo, prs). Sin origin o sin `gh` -> _Ausente.
    """
    proc = subprocess.run(["git", "-C", repo, "config", "--get",
                           "remote.origin.url"],
                          capture_output=True, text=True)
    if proc.returncode or not proc.stdout.strip():
        raise _Ausente("repo local sin origin: no se consulta red")
    try:
        esperado = pr_watch._origin_name(proc.stdout.strip())
        nombre, pulls = pr_watch._pulls(repo, esperado)
    except (ValueError, OSError) as exc:
        raise _Ausente(f"gh solo lectura fallo: {exc}")
    return nombre, [{
        "number": p["number"],
        "title": p["title"],
        "url": p["html_url"],
        "sha": p["head"]["sha"][:8],
    } for p in pulls]


def _esc(texto) -> str:
    return html.escape("" if texto is None else str(texto))


def _seccion(titulo: str, cuerpo: str) -> str:
    return f"<section>\n<h2>{_esc(titulo)}</h2>\n{cuerpo}\n</section>"


def _ausente(fuente: str, motivo: str) -> str:
    return (f'<p class="ausente">Fuente ausente: {_esc(fuente)}: '
            f'{_esc(motivo)}. Esta secci\u00f3n no pudo leerse.</p>')


def _tabla_lineas(filas: list[dict]) -> str:
    head = ("<table>\n<thead><tr><th>Ticket</th><th>Lane</th><th>Estado</th>"
            "<th>Espera al due\u00f1o</th><th>Edad (d\u00edas)</th>"
            "<th>Reporte</th></tr></thead>\n<tbody>")
    cuerpo = [head]
    for f in filas:
        espera = ("s\u00ed \u2014 revisi\u00f3n/cierre del due\u00f1o"
                  if f["espera"] else "no")
        ed = str(f["edad"]) if f["edad"] is not None else "desconocida"
        cuerpo.append(
            f'<tr><td>{_esc(f["ticket"])}</td><td>{_esc(f["lane"])}</td>'
            f'<td>{_esc(f["estado"])}</td><td>{espera}</td>'
            f'<td>{ed}</td><td>{_esc(f["report"])}</td></tr>')
    cuerpo.append("</tbody>\n</table>")
    return "\n".join(cuerpo)


def _tabla_firmas(resumen: dict) -> str:
    partes = [f'<p>{resumen["sesiones"]} sesiones archivadas.</p>',
               "<table>\n<thead><tr><th>Clase</th><th>Firmas</th>"
               "<th>n</th><th>devs</th></tr></thead>\n<tbody>"]
    for clase in sorted(resumen["por_clase"]):
        c = resumen["por_clase"][clase]
        partes.append(f'<tr><td>{_esc(clase)}</td><td>{c["firmas"]}</td>'
                      f'<td>{c["n"]}</td><td>{c["devs"]}</td></tr>')
    partes.append("</tbody>\n</table>\n<h3>Top claves</h3>\n<ul>")
    for f in resumen["top"]:
        partes.append(f'<li>{_esc(f["clase"])} | {_esc(f["clave"])} | '
                      f'n={f["n"]} devs={f["devs"]}</li>')
    partes.append("</ul>")
    return "\n".join(partes)


def _lista(items: list[str]) -> str:
    if not items:
        return "<p>Sin registros recientes.</p>"
    return "<ul>\n" + "\n".join(f"<li><code>{_esc(i)}</code></li>"
                                for i in items) + "\n</ul>"


def _tabla_bloqueos(filas: list[dict]) -> str:
    if not filas:
        return "<p>Sin registros recientes.</p>"
    partes = ["<table>\n<thead><tr><th>Sesi\u00f3n</th><th>Regla</th>"
              "<th>Comando</th></tr></thead>\n<tbody>"]
    for f in filas:
        partes.append(f'<tr><td>{_esc(f["sid"])}</td>'
                      f'<td>{_esc(f["regla"])}</td>'
                      f'<td><code>{_esc(f["cmd"] or f["cruda"])}</code></td></tr>')
    partes.append("</tbody>\n</table>")
    return "\n".join(partes)


def _tabla_prs(nombre: str, pulls: list[dict]) -> str:
    if not pulls:
        return f"<p>Sin PR abiertos contra main en {_esc(nombre)}.</p>"
    partes = ["<table>\n<thead><tr><th>PR</th><th>T\u00edtulo</th>"
              "<th>HEAD</th></tr></thead>\n<tbody>"]
    for p in pulls:
        partes.append(
            f'<tr><td><a href="{_esc(p["url"])}">#{p["number"]}</a></td>'
            f'<td>{_esc(p["title"])}</td><td><code>{_esc(p["sha"])}</code></td></tr>')
    partes.append("</tbody>\n</table>")
    return "\n".join(partes)


def generar(gestion: str, repo: str, salida: str,
            n: int = RECENTES) -> str:
    """Arma el tablero y lo escribe en `salida` (atomico). Retorna resumen.

    Nunca escribe gestion ni inbox; cada fuente que falta queda marcada
    ausente en su seccion en vez de romper la vista.
    """
    gestion = os.path.abspath(gestion)
    try:
        filas_status, _ = lineas(gestion)
        sec_lineas = _tabla_lineas(filas_status)
    except _Ausente as exc:
        sec_lineas = _ausente("epic-*/STATUS.md", str(exc))
    try:
        sec_firmas = _tabla_firmas(resumen_firmas(gestion))
    except _Ausente as exc:
        sec_firmas = _ausente(".sesiones/metricas.jsonl", str(exc))
    try:
        sec_wakes = _lista(recientes(despertar_nucleo.ruta_log(
            os.path.join(gestion, "inbox")), n))
    except _Ausente as exc:
        sec_wakes = _ausente("inbox/.wakes.log", str(exc))
    try:
        sec_bloqueos = _tabla_bloqueos(bloqueos(
            os.path.join(gestion, "inbox", ".bloqueos.log"), n))
    except _Ausente as exc:
        sec_bloqueos = _ausente("inbox/.bloqueos.log", str(exc))
    try:
        nombre, pulls = prs_abiertos(repo)
        sec_prs = _tabla_prs(nombre, pulls)
    except _Ausente as exc:
        sec_prs = _ausente("PR abiertos (gh solo lectura)", str(exc))

    ahora = datetime.datetime.now().astimezone().isoformat(timespec="seconds")
    doc = f"""<!DOCTYPE html>
<html lang="es">
<head>
<meta charset="utf-8">
<title>Tablero DREAM</title>
<style>body{{font-family:sans-serif;max-width:60rem;margin:auto;padding:1rem}}table{{border-collapse:collapse;width:100%}}th,td{{border:1px solid #ccc;padding:.25rem .5rem;text-align:left}}.ausente{{background:#fff3cd;padding:.5rem}}</style>
</head>
<body>
<h1>Tablero DREAM</h1>
<p>Generado {_esc(ahora)} desde {_esc(gestion)} (solo lectura).</p>
{_seccion("L\u00edneas (estado, espera al due\u00f1o, edad)", sec_lineas)}
{_seccion("Firmas por clase", sec_firmas)}
{_seccion("Wakes recientes", sec_wakes)}
{_seccion("Bloqueos recientes", sec_bloqueos)}
{_seccion("PR abiertos", sec_prs)}
</body>
</html>
"""
    directorio = os.path.dirname(os.path.abspath(salida))
    os.makedirs(directorio, exist_ok=True)
    tmp = salida + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(doc)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, salida)
    return f"tablero: {salida} ({len(doc)} bytes)"


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("gestion", help="raiz de gestion (lee epic-*/STATUS.md, .sesiones, inbox)")
    ap.add_argument("--repo", default=".", help="repo para PR abiertos (gh solo lectura)")
    ap.add_argument("--salida", default="tablero-dream.html",
                    help="ruta del tablero.html (por defecto ./tablero-dream.html; nunca dentro de gestion/inbox)")
    ap.add_argument("--recientes", type=int, default=RECENTES,
                    help="lineas recientes de wakes/bloqueos")
    args = ap.parse_args(argv)
    try:
        print(generar(args.gestion, args.repo, args.salida, args.recientes))
    except (OSError, ValueError) as exc:
        print(f"tablero_dream: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
