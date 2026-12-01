#!/usr/bin/env python3
"""Métricas sinceras de una gestión: DORA, retrabajo, rojos y despliegue.

Solo lectura sobre la gestión y el repo; la única escritura es el archivo
`observabilidad/METRICAS-<fecha>.md`. Cada métrica nombra su fuente y su
denominador. Si falta un dato dice «sin dato: …»: nunca estima ni rellena.

Fuentes (todas de solo lectura):
  · alta del ticket: `git log` de la gestión (`status.py alta <ID>`);
  · merges: `git log --merges` del repo (sin red);
  · rondas y firma: recibos de entrega del directorio de cola de la gestión;
  · rojos: `.sesiones/gates.jsonl`, agrupado por PR y head;
  · releases: `gh release list` (solo lectura, con timeout corto);
  · decisiones: fecha escrita en el buzón y en `.sesiones/estado-avisos.jsonl`.

El punto 4 (costo por PR) queda «sin dato» hasta que TOKENS-SIN-HUECO esté en
main: no hay registro de tokens completo para la ventana.
"""
from __future__ import annotations

import argparse
import json
import math
import re
import subprocess
import sys
from dataclasses import dataclass, field
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Callable

from core.paths import QUEUE_DIRNAME  # único literal del directorio de cola

SIN = "sin dato"
FUENTE_ENTREGAS = "inbox/%s/*.delivery" % QUEUE_DIRNAME
REPO_POR_DEFECTO = "agent-relay"
RELEASES_REPO = "mcalza96/agent-relay-releases"
ETAPAS_MERGE = {"mergear", "mergear-total", "main-post-merge"}
VERBOS_ESCRITURA = re.compile(
    r"\b(merge|close|create|delete|edit|push|commit|checkout|rebase|reset|"
    r"approve|review|comment|publish|update\s+--rollback)\b", re.I)

RE_ALTA = re.compile(r"status\.py alta\s+([A-Za-z0-9][A-Za-z0-9_\-]*)")
RE_PR = re.compile(r"^Merge pull request #(\d+) from [^/]+/(\S+)")
RE_RAMA_TICKET = re.compile(r"dev/([A-Za-z0-9][A-Za-z0-9_\-]*?)--PM-")
RE_ROL = re.compile(r"\{clase:(al-dueno|decision-dueno)\}")
RE_MENSAJE = re.compile(
    r"^\|\s*(M-\d+)\s*\|\s*([^|]+?)\s*\|\s*"
    r"(\d{4}-\d{2}-\d{2} \d{2}:\d{2} [+-]\d{4})\s*\|\s*"
    r"\[(al-dueño|decisión-dueño)\]\s*(.*?)\s*\|")
RE_LOG_FECHA = re.compile(r"^(\d{4}-\d{2}-\d{2} \d{2}:\d{2} [+-]\d{4})")
RE_RONDA = re.compile(r"-R([2-9]\d*)\b")


# ---ute -------------------------------------------------------------------

def fecha(valor) -> datetime | None:
    """Fecha con zona horaria desde los formatos que usan las fuentes."""
    if valor is None or valor == "":
        return None
    if isinstance(valor, (int, float)):
        return datetime.fromtimestamp(float(valor), tz=timezone.utc)
    texto = str(valor).strip()
    try:
        return datetime.fromisoformat(texto.replace("Z", "+00:00"))
    except ValueError:
        pass
    for formato in ("%Y-%m-%d %H:%M %z", "%Y-%m-%d %H:%M:%S %z",
                    "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%d"):
        try:
            dt = datetime.strptime(texto, formato)
            return dt if dt.tzinfo else dt.replace(tzinfo=timezone.utc)
        except ValueError:
            continue
    return None


def ejecutar(argv: list[str], *, cwd: Path | None = None,
             timeout: int = 10) -> str:
    """Runner real: stdout o excepción. Punto de inyección para los tests."""
    r = subprocess.run(argv, cwd=str(cwd) if cwd else None,
                       capture_output=True, text=True, timeout=timeout)
    if r.returncode != 0:
        raise RuntimeError(" ".join(argv) + ": rc=%d %s"
                           % (r.returncode, r.stderr.strip()[:200]))
    return r.stdout


def _porcentaje(parte: int | None, total: int | None) -> str:
    if parte is None or not total:
        return SIN + ": denominador sin datos"
    return "%.1f %% (%d/%d)" % (100.0 * parte / total, parte, total)


def _horas(inicio: datetime | None, fin: datetime | None) -> float | None:
    if inicio is None or fin is None:
        return None
    delta = (fin - inicio).total_seconds() / 3600.0
    return delta if delta >= 0 else None


def _p50_p90(valores: list[float]) -> str:
    if not valores:
        return SIN
    orden = sorted(valores)

    def cuantil(q: float) -> float:
        return orden[max(0, math.ceil(q * len(orden)) - 1)]

    return "p50 %.2f h · p90 %.2f h · n=%d" % (
        cuantil(0.5), cuantil(0.9), len(orden))


# ---ventana y medidas ------------------------------------------------------

@dataclass(frozen=True)
class Ventana:
    """Un único corte, compartido por todas las métricas."""
    inicio: datetime
    fin: datetime
    dias: int

    @classmethod
    def nueva(cls, dias: int, ahora: datetime | None = None) -> "Ventana":
        fin = ahora or datetime.now().astimezone()
        if fin.tzinfo is None:
            fin = fin.replace(tzinfo=timezone.utc)
        return cls(fin - timedelta(days=dias), fin, dias)

    def dentro(self, valor) -> bool:
        ts = fecha(valor)
        return ts is not None and self.inicio <= ts <= self.fin

    def texto(self) -> str:
        return "%s → %s (%d días)" % (self.inicio.isoformat(),
                                     self.fin.isoformat(), self.dias)

    def desde(self) -> str:
        return self.inicio.date().isoformat()

    def calendario(self) -> int:
        """Fechas calendario que toca la ventana (7 días rodantes suelen ser 8)."""
        return (self.fin.date() - self.inicio.date()).days + 1


@dataclass
class Medida:
    nombre: str
    valor: str
    fuente: str
    denominador: str
    desde: str

    def fila(self) -> str:
        return "| %s | %s | %s | %s | %s |" % (
            self.nombre, self.valor, self.fuente, self.denominador, self.desde)


@dataclass
class Contexto:
    gestion: Path
    repo: Path | None
    ventana: Ventana
    ejecutar: Callable = ejecutar
    skill_root: Path | None = None

    def cmd(self, argv: list[str], *, cwd: Path | None = None,
            timeout: int = 10) -> str | None:
        """None = fuente no disponible; '' = disponible pero vacía."""
        try:
            return self.ejecutar(argv, cwd=cwd, timeout=timeout) or ""
        except Exception:
            return None

    def git(self, argv: list[str], cwd: Path | None = None,
            timeout: int = 10) -> str | None:
        return self.cmd(["git", *(argv if cwd is None else
                                  ["-C", str(cwd), *argv])],
                        cwd=None, timeout=timeout)


@dataclass
class Fuentes:
    """Una sola lectura de cada fuente; todas las métricas comparten ventana."""
    ctx: Contexto
    entregas: list[dict] = field(default_factory=list)
    altas: dict = field(default_factory=dict)
    merges: list[dict] = field(default_factory=list)
    commits: dict = field(default_factory=dict)
    gates: list[dict] = field(default_factory=list)
    mensajes: list[dict] = field(default_factory=list)
    releases: list[dict] | None = None
    rollback: list[str] = field(default_factory=list)
    head: str | None = None
    cambios: list[dict] = field(default_factory=list)

    def __post_init__(self):
        v = self.ctx.ventana
        self.entregas = _leer_entregas(self.ctx.gestion)
        self.repo = self.ctx.repo or _repo_de(self.ctx.gestion, self.entregas)
        self.altas = _leer_altas(self.ctx)
        self.merges = _leer_merges(self.ctx, self.repo, self.entregas)
        self.commits = _leer_commits(self.ctx, self.repo, self.entregas)
        self.gates = _leer_gates(self.ctx.gestion)
        self.mensajes = _leer_mensajes(self.ctx.gestion)
        self.releases = _leer_releases(self.ctx)
        self.rollback = _leer_rollback(self.ctx.gestion, v)
        self.head = (self.ctx.git(["rev-parse", "HEAD"], self.repo) or "").strip() \
            if self.repo else None


def _leer_entregas(gestion: Path) -> list[dict]:
    base = gestion / "inbox" / QUEUE_DIRNAME
    if not base.is_dir():
        return []
    entregas = []
    for ruta in base.glob("*.delivery"):
        try:
            dato = json.loads(ruta.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        dato["_archivo"] = str(ruta)
        entregas.append(dato)
    return entregas


def _repo_de(gestion: Path, entregas: list[dict]) -> Path | None:
    for entrega in sorted(entregas, key=lambda e: str(e.get("created", "")),
                          reverse=True):
        candidato = Path(str(entrega.get("project") or ""))
        if (candidato / ".git").exists():
            return candidato
    candidato = gestion.parent / REPO_POR_DEFECTO
    return candidato if (candidato / ".git").exists() else None


def _leer_altas(ctx: Contexto) -> dict:
    """Alta = primer commit de la gestión que agrega la fila (hasta 90 d atrás)."""
    if not (ctx.gestion / ".git").exists():
        return {}
    desde = (ctx.ventana.inicio - timedelta(days=90)).isoformat()
    salida = ctx.git(["log", "--since=" + desde, "--format=%cI|%s",
                      "--grep=status.py alta"], ctx.gestion)
    altas: dict = {}
    if salida is None:
        return altas
    for linea in salida.splitlines():
        if "|" not in linea:
            continue
        ts, asunto = linea.split("|", 1)
        m = RE_ALTA.search(asunto)
        if m:
            when = fecha(ts)
            ticket = m.group(1)
            if when is not None and (ticket not in altas or when < altas[ticket]):
                altas[ticket] = when
    return altas


def _leer_merges(ctx: Contexto, repo: Path | None,
                 entregas: list[dict]) -> list[dict]:
    if repo is None:
        return []
    salida = ctx.git(["log", "--merges", "--since=" + ctx.ventana.inicio.isoformat(),
                      "--format=%H|%cI|%s"], repo)
    merges = []
    for linea in (salida or "").splitlines():
        partes = linea.split("|", 2)
        if len(partes) != 3:
            continue
        sha, ts, asunto = partes
        m = RE_PR.match(asunto)
        if not m:  # sync-merges no son despliegues ni PRs
            continue
        rama = m.group(2)
        t = RE_RAMA_TICKET.search(rama)
        merges.append({"sha": sha, "ts": fecha(ts), "pr": int(m.group(1)),
                       "rama": rama, "ticket": t.group(1) if t else None})
    por_pr = {e.get("pr"): e for e in entregas if e.get("pr")}
    por_rama = {e.get("branch"): e for e in entregas if e.get("branch")}
    for merge in merges:
        entrega = por_pr.get(merge["pr"]) or por_rama.get(merge["rama"])
        if entrega and entrega.get("ticket"):
            merge["ticket"] = entrega["ticket"]
        merge["entrega"] = entrega
    return merges


def _leer_commits(ctx: Contexto, repo: Path | None,
                  entregas: list[dict]) -> dict:
    """Fechas de entrega (commit del recibo) en una sola llamada por tanda."""
    shas = sorted({str(e["commit"]) for e in entregas if e.get("commit")})
    if repo is None or not shas:
        return {}
    tiempos: dict = {}
    for i in range(0, len(shas), 100):
        salida = ctx.git(["log", "--no-walk", "--format=%H|%cI", *shas[i:i + 100]],
                         repo)
        for linea in (salida or "").splitlines():
            sha, ts = linea.split("|", 1)
            tiempos[sha] = fecha(ts)
    return tiempos


def _leer_gates(gestion: Path) -> list[dict]:
    ruta = gestion / ".sesiones" / "gates.jsonl"
    filas = []
    if not ruta.is_file():
        return filas
    try:
        with ruta.open(encoding="utf-8") as fh:
            for linea in fh:
                try:
                    dato = json.loads(linea)
                except ValueError:
                    continue
                dato["_ts"] = fecha(dato.get("inicio"))
                filas.append(dato)
    except OSError:
        pass
    return filas


def _leer_mensajes(gestion: Path) -> list[dict]:
    """Mensajes con fecha escrita; un aviso difundido a varios buzones cuenta una vez."""
    mensajes = []
    vistos = set()

    def anadir(clase, ts, texto, ident):
        if ts is None:
            return
        clave = (clase, ts, " ".join(str(texto).split())[:200])
        if clave in vistos:
            return
        vistos.add(clave)
        mensajes.append({"clase": clase, "ts": ts, "id": ident, "texto": texto})

    for patron in ("inbox/*.md", "inbox/archivo/*.md"):
        for ruta in gestion.glob(patron):
            try:
                texto = ruta.read_text(encoding="utf-8")
            except OSError:
                continue
            for linea in texto.splitlines():
                m = RE_MENSAJE.match(linea)
                if m:
                    anadir(m.group(4), fecha(m.group(3)), m.group(5), m.group(1))
                    continue
                m2 = RE_ROL.search(linea)
                log = RE_LOG_FECHA.match(linea)
                if m2 and log:
                    anadir("al-dueño" if m2.group(1) == "al-dueno"
                           else "decisión-dueño", fecha(log.group(1)),
                           linea[log.end():], "log")
    ruta = gestion / ".sesiones" / "estado-avisos.jsonl"
    if ruta.is_file():
        try:
            with ruta.open(encoding="utf-8") as fh:
                for linea in fh:
                    try:
                        dato = json.loads(linea)
                    except ValueError:
                        continue
                    texto = str(dato.get("texto", ""))
                    for clase in ("al-dueño", "decisión-dueño"):
                        if "[" + clase + "]" in texto:
                            anadir(clase, fecha(dato.get("desde")), texto, "aviso")
        except OSError:
            pass
    return mensajes


def _leer_releases(ctx: Contexto) -> list[dict] | None:
    salida = ctx.cmd(["gh", "release", "list", "-R", RELEASES_REPO,
                      "--json", "tagName,publishedAt"], timeout=5)
    if salida is None:
        return None
    try:
        return json.loads(salida or "[]")
    except ValueError:
        return None


def _leer_rollback(gestion: Path, ventana: Ventana) -> list[str]:
    encontrados = []
    for ruta in list(gestion.glob("inbox/*.md")) + \
            list(gestion.glob("inbox/*.log")):
        try:
            for linea in ruta.read_text(encoding="utf-8").splitlines():
                if "relay update --rollback" in linea and ventana.dentro(
                        RE_LOG_FECHA.match(linea).group(1)
                        if RE_LOG_FECHA.match(linea) else None):
                    encontrados.append(linea[:160])
        except OSError:
            continue
    return encontrados


# ---mé tricas --------------------------------------------------------------

def m1_lead_time(f: Fuentes, v: Ventana) -> Medida:
    """Alta → merge, con los cuatro tramos."""
    pares = []
    tramos: dict[str, list[float]] = {
        "alta→lanzamiento": [], "lanzamiento→entrega": [],
        "entrega→firma": [], "firma→merge": []}
    sin_alta = 0
    vistos = set()
    for merge in f.merges:
        ticket = merge.get("ticket")
        if not ticket or ticket in vistos or not v.dentro(merge["ts"]):
            continue
        vistos.add(ticket)
        alta = f.altas.get(ticket)
        if alta is None:
            sin_alta += 1
            continue
        total = _horas(alta, merge["ts"])
        if total is not None:
            pares.append(total)
        entrega = merge.get("entrega") or {}
        lanz = fecha(entrega.get("created"))
        entrega_ts = f.commits.get(str(entrega.get("commit")))
        firma = fecha((entrega.get("revision") or {}).get("fecha"))
        for nombre, ini, fin in (
                ("alta→lanzamiento", alta, lanz),
                ("lanzamiento→entrega", lanz, entrega_ts),
                ("entrega→firma", entrega_ts, firma),
                ("firma→merge", firma, merge["ts"])):
            horas = _horas(ini, fin)
            if horas is not None:
                tramos[nombre].append(horas)
    if not pares:
        valor = (SIN + ": lead time alta→merge (sin altas crucadas con merges; "
                 "sin alta en %d tickets)" % sin_alta)
    else:
        valor = _p50_p90(pares) + "; tramos: " + "; ".join(
            "%s %s" % (nombre, _p50_p90(vals) if vals else
                       SIN + ": sin pares observados")
            for nombre, vals in tramos.items())
    return Medida(
        "1. Lead time alta→merge", valor,
        "git log gestión (status.py alta, 90 d) + git log --merges repo + .delivery",
        "tickets con alta y merge en la ventana (n=%d de %d merges con ticket)"
        % (len(pares), len(vistos)), v.desde())


def m2_rondas(f: Fuentes, v: Ventana) -> Medida:
    """Entregas por ticket mergeado y rendimiento a la primera."""
    tickets = {m["ticket"] for m in f.merges
               if m.get("ticket") and v.dentro(m["ts"])}
    por_ticket: dict[str, int] = {}
    entregas = [e for e in f.entregas
                if e.get("ticket") in tickets and v.dentro(e.get("created"))]
    for entrega in entregas:
        ticket = entrega["ticket"]
        por_ticket[ticket] = por_ticket.get(ticket, 0) + 1
    for ruta in f.ctx.gestion.glob("epic-*/reports/*.md"):
        for ticket in tickets:
            if ruta.name.startswith(ticket + "-") or ruta.name.startswith(ticket + " "):
                m = RE_RONDA.search(ruta.stem)
                if m:
                    ronda = int(m.group(1))
                    por_ticket[ticket] = max(por_ticket.get(ticket, 0), ronda)
    conocidos = {t: n for t, n in por_ticket.items() if n > 0}
    primeros = sum(1 for n in conocidos.values() if n == 1)
    causas: dict[str, int] = {}
    devueltas = 0
    for entrega in entregas:
        revision = entrega.get("revision") or {}
        if str(revision.get("veredicto", "")).lower() != "devuelve":
            continue
        devueltas += 1
        motivo = str(revision.get("motivo", ""))
        causa = ("PREFIRMA-MECANICA" if "PREFIRMA-MECANICA" in motivo
                 else "sin clasificar")
        causas[causa] = causas.get(causa, 0) + 1
    if conocidos:
        valor = "a la primera %s · rondas: %s · devoluciones: %s" % (
            _porcentaje(primeros, len(conocidos)),
            ", ".join("%s=%d" % (t, n) for t, n in sorted(conocidos.items())),
            ", ".join("%s=%d" % (c, n) for c, n in sorted(causas.items()))
            or SIN + ": veredicto de devolución en recibos")
    else:
        valor = SIN + ": rondas por ticket (sin recibos ni reportes R2 en la ventana)"
    return Medida(
        "2. Rondas / rendimiento a la primera", valor,
        FUENTE_ENTREGAS + " + epic-*/reports/*-R2..Rn.md",
        "tickets mergeados con entrega observable (n=%d de %d)"
        % (len(conocidos), len(tickets)), v.desde())


def m3_rojos(f: Fuentes, v: Ventana) -> Medida:
    """Rojos por PR, tasa de fallas de cambio y recuperación de main rojo."""
    grupos: dict[tuple, list[dict]] = {}
    for fila in f.gates:
        if not v.dentro(fila.get("_ts")) or fila.get("etapa") not in ETAPAS_MERGE:
            continue
        if not fila.get("pr"):
            continue
        clave = (fila["pr"], fila.get("head") or fila.get("sha"))
        grupos.setdefault(clave, []).append(fila)
    con_rojo = sum(1 for filas in grupos.values()
                   if any(x.get("resultado") == "rojo" for x in filas))
    merges = sorted((m for m in f.merges if v.dentro(m["ts"]) and m["ts"]),
                    key=lambda m: m["ts"])
    # Una señal de falla se atribuye a UN merge: el último anterior en 24 h.
    # Contar todos los merges que preceden a la señal inflaría la tasa.
    senales = [x["_ts"] for x in f.cambios
               if x.get("_ts") and re.search(
                   r"revert|main rojo", str(x.get("asunto", "")), re.I)]
    senales += [x["_ts"] for x in f.gates
                if x.get("_ts") and x.get("etapa") == "main-post-merge"
                and x.get("resultado") == "rojo"]
    fallidos = set()
    for ts in senales:
        previos = [m for m in merges
                   if m["ts"] <= ts <= m["ts"] + timedelta(hours=24)]
        if previos:
            fallidos.add(max(previos, key=lambda m: m["ts"])["sha"])
    rojos_main = sorted((x for x in f.gates
                         if v.dentro(x.get("_ts"))
                         and x.get("etapa") == "main-post-merge"
                         and x.get("resultado") == "rojo"
                         and x.get("_ts") is not None),
                        key=lambda x: x["_ts"])
    recuperacion = SIN + ": main rojo en la ventana"
    if rojos_main:
        primero = rojos_main[0]
        verde = next((x for x in f.gates
                      if x.get("_ts") and x["_ts"] > primero["_ts"]
                      and x.get("etapa") == "main-post-merge"
                      and x.get("resultado") in ("ok", "verde", "ok-incremental")),
                     None)
        if verde is not None:
            recuperacion = "%.2f h" % _horas(primero["_ts"], verde["_ts"])
        else:
            recuperacion = SIN + ": main verde tras el rojo"
    valor = "rojos por PR %s · fallas de cambio %s · recuperación %s" % (
        _porcentaje(con_rojo, len(grupos)),
        _porcentaje(len(fallidos), len(merges)), recuperacion)
    return Medida(
        "3. Rojos por PR / fallas de cambio", valor,
        ".sesiones/gates.jsonl (PR+head, etapas merge) + git log --merges "
        "(señal revert/main rojo → último merge en 24 h)",
        "PRs con gate de merge en la ventana (n=%d); merges (n=%d)"
        % (len(grupos), len(merges)), v.desde())


def m4_costo(f: Fuentes, v: Ventana) -> Medida:
    merges = [m for m in f.merges if v.dentro(m["ts"])]
    return Medida(
        "4. Costo por PR",
        SIN + ": tokens y US$/PR — TOKENS-SIN-HUECO aún no está en main; "
        "se agrega cuando ese ticket mergee",
        "observabilidad/GASTO-TOKENS.md (cobertura parcial 24→27-11)",
        "merges de la ventana (n=%d), sin registro de tokens completo" % len(merges),
        v.desde())


def m5_despliegue(f: Fuentes, v: Ventana) -> list[Medida]:
    merges = [m for m in f.merges if v.dentro(m["ts"])]
    por_dia: dict[str, int] = {}
    for merge in merges:
        dia = merge["ts"].date().isoformat()
        por_dia[dia] = por_dia.get(dia, 0) + 1
    cal = v.calendario()
    tasa = "%.1f/día" % (len(merges) / cal) if cal else SIN
    marca = (f.ctx.skill_root / f.head[:12]) if (f.ctx.skill_root and f.head) else None
    skill = ("sí (%s)" % f.head[:12]) if (marca and marca.exists()) else \
        (SIN + ": marca de SKILL-SIGUE-MAIN en el head de main")
    interno = Medida(
        "5a. Despliegue interno (main)",
        "%s merges (n=%d; por día %s) · skill local en head: %s" %
        (tasa, len(merges),
         ", ".join("%s=%d" % (d, n) for d, n in sorted(por_dia.items())) or "0",
         skill),
        "git log --merges repo + ~/.agent-relay/skill/<head12>",
        "fechas calendario que toca la ventana (n=%d)" % cal, v.desde())
    if f.releases is None:
        valor = SIN + ": releases externas (gh release list sin respuesta)"
    elif not f.releases:
        valor = "0 releases: sin despliegue externo"
    else:
        recientes = [r for r in f.releases if v.dentro(r.get("publishedAt"))]
        valor = "%d releases en la ventana · lead time commit→release %s" % (
            len(recientes),
            SIN + ": fecha de commit del tag" if not recientes else
            ", ".join(str(r.get("tagName")) for r in recientes))
    if f.rollback:
        valor += " · rollback: %d registro(s)" % len(f.rollback)
    else:
        valor += " · rollback: " + SIN + ": registro de relay update --rollback"
    externo = Medida(
        "5b. Despliegue a usuarios externos", valor,
        "gh release list -R " + RELEASES_REPO + " (solo lectura) + logs de rollback",
        "releases publicadas en la ventana (n=%d de %s)" % (
            len(f.releases or []), "sin dato" if f.releases is None else "gh"),
        v.desde())
    return [interno, externo]


def m6_decisiones(f: Fuentes, v: Ventana) -> Medida:
    por_dia: dict[str, dict[str, int]] = {}
    for mensaje in f.mensajes:
        if not v.dentro(mensaje["ts"]):
            continue
        dia = mensaje["ts"].date().isoformat()
        clase = mensaje["clase"]
        por_dia.setdefault(dia, {"al-dueño": 0, "decisión-dueño": 0})
        por_dia[dia][clase] = por_dia[dia].get(clase, 0) + 1
    total = {"al-dueño": 0, "decisión-dueño": 0}
    for dia in por_dia.values():
        for clase in total:
            total[clase] += dia.get(clase, 0)
    cal = v.calendario()
    dias = cal or len(por_dia) or 1
    valor = "a dueño %.2f/día · decisión dueño %.2f/día · por día %s" % (
        total["al-dueño"] / dias, total["decisión-dueño"] / dias,
        ", ".join("%s:%s" % (d, dict(c)) for d, c in sorted(por_dia.items()))
        or SIN + ": mensajes con fecha en la ventana")
    return Medida(
        "6. Decisiones del dueño", valor,
        "inbox/*.md + .sesiones/estado-avisos.jsonl (fecha del mensaje, no mtime; "
        "un aviso difundido cuenta una vez)",
        "fechas calendario de la ventana (n=%d; con mensajes %d)" % (cal, len(por_dia)),
        v.desde())


# ---informe ----------------------------------------------------------------

@dataclass
class Informe:
    gestion: Path
    repo: Path | None
    ventana: Ventana
    comando: str
    medidas: list[Medida]

    def tabla(self) -> str:
        return "\n".join([
            "| métrica | valor | fuente | denominador | desde |",
            "|---|---|---|---|---|",
            *(m.fila() for m in self.medidas)])

    def markdown(self) -> str:
        return "\n".join([
            "# Métricas sinceras — %s" % self.ventana.fin.date().isoformat(),
            "",
            "- Comando: `%s`" % self.comando,
            "- Ventana: %s" % self.ventana.texto(),
            "- Repo: `%s`" % (self.repo or SIN + ": repo de la gestión"),
            "",
            self.tabla(),
            "",
            "Regla: cada métrica declara fuente y denominador; lo que no está "
            "registrado se dice `sin dato`, nunca se estima. "
            "El punto 4 se agrega cuando TOKENS-SIN-HUECO mergee en main.",
            "",
        ])


def medir(gestion: Path, dias: int = 7, ahora: datetime | None = None,
          ejecutar_cmd: Callable = ejecutar, repo: Path | None = None,
          skill_root: Path | None = None) -> Informe:
    """Mide una gestión. Punto único de inyección para pruebas unitarias."""
    gestion = Path(gestion).expanduser().resolve()
    ventana = Ventana.nueva(dias, ahora)
    ctx = Contexto(gestion, Path(repo).resolve() if repo else None,
                   ventana, ejecutar_cmd,
                   Path(skill_root).expanduser() if skill_root else
                   Path.home() / ".agent-relay" / "skill")
    f = Fuentes(ctx)
    f.cambios = _cambios(ctx, repo or f.repo)
    comando = "relay metricas %s --dias %d" % (gestion, dias)
    medidas = [m1_lead_time(f, ventana), m2_rondas(f, ventana),
               m3_rojos(f, ventana), m4_costo(f, ventana),
               *m5_despliegue(f, ventana), m6_decisiones(f, ventana)]
    return Informe(gestion, repo or f.repo, ventana, comando, medidas)


def _cambios(ctx: Contexto, repo: Path | None) -> list[dict]:
    """Commits de la ventana con asunto, para detectar revert / 'main rojo'."""
    if repo is None:
        return []
    salida = ctx.git(["log", "--since=" + ctx.ventana.inicio.isoformat(),
                      "--format=%cI|%s"], repo)
    cambios = []
    for linea in (salida or "").splitlines():
        if "|" not in linea:
            continue
        ts, asunto = linea.split("|", 1)
        cambios.append({"_ts": fecha(ts), "asunto": asunto})
    return cambios


def escribir(informe: Informe, gestion: Path | None = None) -> Path:
    """Única escritura: observabilidad/METRICAS-<fecha>.md dentro de la gestión."""
    base = Path(gestion or informe.gestion).resolve()
    destino = base / "observabilidad" / (
        "METRICAS-%s.md" % informe.ventana.fin.date().isoformat())
    destino.parent.mkdir(parents=True, exist_ok=True)
    destino.write_text(informe.markdown(), encoding="utf-8")
    return destino


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(
        prog="relay metricas",
        description="Métricas sinceras de una gestión (solo lectura).")
    ap.add_argument("gestion", help="raíz de la gestión")
    ap.add_argument("--dias", type=int, default=7, help="ventana en días (por defecto 7)")
    args = ap.parse_args(argv)
    gestion = Path(args.gestion).expanduser().resolve()
    if not gestion.is_dir():
        print("metricas: no existe la gestión %s" % gestion, file=sys.stderr)
        return 2
    if args.dias <= 0:
        print("metricas: --dias debe ser positivo", file=sys.stderr)
        return 2
    informe = medir(gestion, args.dias)
    print("# Métricas sinceras — %s" % informe.ventana.fin.date().isoformat())
    print("Comando: `%s`" % informe.comando)
    print("Ventana: %s" % informe.ventana.texto())
    print("Repo: `%s`" % (informe.repo or SIN))
    print()
    print(informe.tabla())
    ruta = escribir(informe, gestion)
    print()
    print("escrito: %s" % ruta)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
