#!/usr/bin/env python3
"""`observa <gestion>`: tabla de mecanismos de observabilidad (OBSERVA).

Movimiento puro desde `scripts/dream.py` (OBSERVA-TABLA, post-116): las
funciones `observa_*` y `observa` vivían en `dream.py` y se movieron acá
sin cambios; en `dream.py` queda solo la fila de DESPACHO. Los ayudantes
genéricos (`_repo_dream`, `_parse_iso`, `_consciente`, `_filas_jsonl`,
`_p90`) viven en `firmas.py` (punto único DREAM-PODA, antes copiados acá
y en `dream.py`): se usan como `firmas._parse_iso(...)` (o alias de
módulo) para no tocar cada sitio de llamada.
"""

from __future__ import annotations

import datetime
import glob
import json
import os
import re
import statistics
import subprocess

import firmas

DIR = ".sesiones"
GATES = "gates.jsonl"

# DREAM-PODA: punto único en `firmas` (antes copiados acá y en `dream.py`).
_repo_dream = firmas._repo_dream
_parse_iso = firmas._parse_iso
_consciente = firmas._consciente
_filas_jsonl = firmas._filas_jsonl
_p90 = firmas._p90


# OBSERVA § (dueño, ticket OBSERVA): `dream.py observa <gestion>` calcula los
# indicadores de `observabilidad/MECANISMOS.md` desde los logs que ya
# existen. Solo mide: sin umbrales ni avisos. Un mecanismo sin fuente sale
# CIEGO con el nombre del log que falta. Los parsers de cada log viven acá
# (el de `.bloqueos.log` se reutiliza desde `firmas`, punto único).
_SOLO_LECTURA = re.compile(r"^\s*(grep|ls)\b")
_ESCAPE_RE = re.compile(r"fix|revert|corrige", re.IGNORECASE)
_PR_RE = re.compile(r"(?:pull request\s+)?#(\d+)", re.IGNORECASE)
_ZOMBIS_RE = re.compile(r"zombis\s*=\s*(\d+)", re.IGNORECASE)
_DIA_RE = re.compile(r"(\d{4}-\d{2}-\d{2})")


def _leer_log(path: str) -> str | None:
    """Texto del log o None si no existe (el mecanismo sale ciego)."""
    try:
        with open(path, encoding="utf-8") as f:
            return f.read()
    except OSError:
        return None


def _dia(ts: str) -> str:
    """AAAA-MM-DD del sello o 'sin-fecha' (nunca inventa fecha)."""
    dt = _parse_iso(ts) if isinstance(ts, str) else None
    if dt is not None:
        return dt.date().isoformat()
    m = _DIA_RE.search(ts or "")
    return m.group(1) if m else "sin-fecha"


def _linea_dia(linea: str) -> str:
    """Día del primer token (`fecha sid ...`); las líneas rotas no aportan."""
    partes = linea.split(None, 1)
    return _dia(partes[0]) if partes else "sin-fecha"


def observa_bloqueos(texto: str | None) -> dict | None:
    """Bloqueos por día y regla desde `.bloqueos.log` (None = ausente).

    Parser punto único (`firmas._linea_bloqueo`): `fecha sid "cmd" regla`.
    `solo_lectura` = segundo-plano sobre `grep`/`ls`; `inbox_py` = sobre
    `inbox.py` (candidatos a falso positivo de la fila 1 del catálogo).
    """
    if texto is None:
        return None
    por_dia: dict[str, dict] = {}
    por_regla: dict[str, int] = {}
    segundo = solo = inbox_py = noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        if linea.rstrip().endswith("segundo-plano"):
            # Líneas pre-DREAM-F7 con `"` sin escapar (p. ej. `grep "import …"`):
            # `firmas` las corta mal; la cola manda (el guard no agrega
            # detalle a esta regla).
            parsed = firmas._linea_bloqueo(linea)
            cmd = parsed[1] if parsed else ""
            regla = "segundo-plano"
        else:
            parsed = firmas._linea_bloqueo(linea)
            if parsed is None:
                # Línea vieja que ni siquiera parsea: la cola manda si
                # nombra una regla del catálogo (`…"" pkill-bloqueado`).
                cola = linea.rpartition('"')[2].split()
                if cola and cola[0] in firmas.REGLAS_GUARD:
                    cmd, regla = "", cola[0]
                else:
                    noparse += 1
                    continue
            else:
                _, cmd, regla = parsed
                if regla not in firmas.REGLAS_GUARD:
                    # Misma clase de línea vieja con otra regla: la cola
                    # manda si nombra una regla del catálogo.
                    cola = linea.rpartition('"')[2].split()
                    if cola and cola[0] in firmas.REGLAS_GUARD:
                        regla = cola[0]
                        cmd = ""
        dia = _linea_dia(linea)
        d = por_dia.setdefault(dia, {"bloqueos": 0, "segundo_plano": 0})
        d["bloqueos"] += 1
        por_regla[regla] = por_regla.get(regla, 0) + 1
        if regla == "segundo-plano":
            segundo += 1
            d["segundo_plano"] += 1
            if _SOLO_LECTURA.match(cmd or ""):
                solo += 1
            if "inbox.py" in (cmd or ""):
                inbox_py += 1
    return {"segundo_plano": segundo, "por_dia": por_dia,
            "por_regla": por_regla, "solo_lectura": solo,
            "inbox_read": inbox_py, "no_parsean": noparse}


# Rojos reales (DREAM-PODA): el gate falló de verdad. No cuentan `cache`
# (no corrió), `ok-incremental` (pasó por reuso) ni `rojo-sin-fix` (ese
# flujo mide cobertura, no el gate), ni filas sin resultado.
_ROJOS_REALES = frozenset({"rojo", "error", "excepcion", "tope"})
_NO_ROJO = frozenset({"ok", "cache", "ok-incremental"})


def _es_rojo_real(fila: dict) -> bool:
    """Falla real del gate (punto único: tabla, resumen e indicadores)."""
    if not isinstance(fila, dict):
        return False
    if fila.get("etapa") == "rojo-sin-fix":
        return False
    resultado = fila.get("resultado")
    if resultado in _NO_ROJO or resultado is None:
        return False
    return resultado in _ROJOS_REALES or isinstance(resultado, str)


def gates_resumen(filas: list[dict]) -> dict:
    """Resumen del gate para el paquete: lee `gates.jsonl`, sin copiarlo.

    Rojos reales (excluye `cache`, `ok-incremental` y `rojo-sin-fix`), top
    de tests en `fallos`, rojos sin `fallos` y árboles con rojo y verde.
    """
    from collections import Counter
    rojos = [f for f in filas if _es_rojo_real(f)]
    top: Counter = Counter()
    sin = 0
    for f in rojos:
        fallos = f.get("fallos")
        if isinstance(fallos, list) and fallos:
            for t in fallos:
                top[str(t)[:160]] += 1
        else:
            sin += 1
    por_arbol: dict[str, dict] = {}
    for f in filas:
        arbol = f.get("tree") or f.get("arbol")
        if not arbol:
            continue
        g = por_arbol.setdefault(str(arbol), {"ok": 0, "rojo": 0})
        if _es_rojo_real(f):
            g["rojo"] += 1
        elif f.get("resultado") == "ok":
            g["ok"] += 1
    mixtos = sum(1 for g in por_arbol.values() if g["ok"] and g["rojo"])
    return {"rojos": len(rojos), "sin_fallos": sin,
            "top_fallos": [{"test": t, "n": n}
                           for t, n in top.most_common(5)],
            "arboles_mixtos": mixtos, "arboles": len(por_arbol)}


def observa_gates(filas: list[dict]) -> dict:
    """Gates desde `gates.jsonl`: volumen, duración, rojos, cola y avisos."""
    resumen = gates_resumen(filas)
    durs = sorted(f.get("duracion_s") for f in filas
                  if isinstance(f.get("duracion_s"), (int, float))
                  and not isinstance(f.get("duracion_s"), bool))
    cola = [f for f in filas if f.get("pr") is None]
    cola_durs = sorted(f.get("duracion_s") for f in cola
                       if isinstance(f.get("duracion_s"), (int, float))
                       and not isinstance(f.get("duracion_s"), bool))
    por_dia: dict[str, int] = {}
    for f in filas:
        por_dia[_dia(f.get("inicio"))] = por_dia.get(_dia(f.get("inicio")), 0) + 1
    sin_rep = sum(1 for f in filas if isinstance(f.get("avisos"), list)
                  and any("sin reporte" in str(a) for a in f["avisos"]))
    return {"n": len(filas),
            "ok": sum(1 for f in filas if f.get("resultado") == "ok"),
            "rojos": resumen["rojos"],
            "mediana_s": statistics.median(durs) if durs else None,
            "max_s": max(durs) if durs else None,
            "cola_n": len(cola),
            "cola_rojos": sum(1 for f in cola if _es_rojo_real(f)),
            "cola_mediana_s": (statistics.median(cola_durs)
                               if cola_durs else None),
            "sin_reporte": sin_rep, "por_dia": por_dia,
            "sin_fallos": resumen["sin_fallos"],
            "top_fallos": resumen["top_fallos"],
            "arboles_mixtos": resumen["arboles_mixtos"],
            "arboles": resumen["arboles"]}


def observa_ticks(texto: str | None) -> dict | None:
    """Ticks omitidos por día desde `.lanzar/tick.log` (None = ausente)."""
    if texto is None:
        return None
    por_dia: dict[str, int] = {}
    sellos = []
    noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        dia = _linea_dia(linea)
        if dia == "sin-fecha":
            noparse += 1
            continue
        por_dia[dia] = por_dia.get(dia, 0) + 1
        dt = _parse_iso(linea.split(None, 1)[0])
        if dt is not None:
            sellos.append(_consciente(dt))
    total = sum(por_dia.values())
    ritmo = None
    if len(sellos) >= 2:
        minutos = (max(sellos) - min(sellos)).total_seconds() / 60
        ritmo = total / minutos if minutos > 0 else None
    return {"omitidos": total, "por_dia": por_dia,
            "por_minuto": ritmo, "no_parsean": noparse}


def observa_wakes(texto: str | None) -> dict | None:
    """`.wakes.log`: despertares (`woke … for`) más otras líneas de actividad.

    `wakes` = solo despertares reales; `lineas` = todo lo bien formado
    (reap, skipped, borrado también ocupan el log); el resto no parsea.
    """
    if texto is None:
        return None
    por_dia: dict[str, int] = {}
    por_buzon: dict[str, int] = {}
    otras: dict[str, int] = {}
    mensajes = noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        partes = linea.split()
        if len(partes) < 4:
            noparse += 1
            continue
        if not (len(partes) >= 8 and partes[4] == "woke"
                and partes[6] == "for"):
            tipo = (f"{partes[3]}/{partes[4]}" if len(partes) >= 5
                    else partes[3])
            otras[tipo] = otras.get(tipo, 0) + 1
            continue
        dia = _dia(" ".join(partes[:3]))
        por_dia[dia] = por_dia.get(dia, 0) + 1
        por_buzon[partes[3]] = por_buzon.get(partes[3], 0) + 1
        mensajes += len(partes[7:])
    lineas = sum(por_dia.values()) + sum(otras.values())
    return {"wakes": sum(por_dia.values()), "lineas": lineas,
            "por_dia": por_dia, "por_buzon": por_buzon,
            "otras": otras, "mensajes": mensajes, "no_parsean": noparse}


def observa_wake_bloqueos(texto: str | None) -> dict | None:
    """`buzon ticket` por línea desde `.wake-bloqueos.log`."""
    if texto is None:
        return None
    por_buzon: dict[str, int] = {}
    noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        partes = linea.split()
        if len(partes) < 2:
            noparse += 1
            continue
        por_buzon[partes[0]] = por_buzon.get(partes[0], 0) + 1
    return {"total": sum(por_buzon.values()), "por_buzon": por_buzon,
            "no_parsean": noparse}


def _latencias_buzon(mensajes, fmt: str) -> list[float]:
    """Segundos de enviado a leído (sin-leer e inválidos fuera, piso 0)."""
    out = []
    for m in mensajes:
        if m.unread:
            continue
        try:
            env = datetime.datetime.strptime(m.sent, fmt)
            lei = datetime.datetime.strptime(m.read, fmt)
        except ValueError:
            continue
        out.append(max(0.0, (lei - env).total_seconds()))
    return out


def observa_ack(gestion: str) -> dict:
    """Latencia de envío a ack por buzón (buzón vivo + archivo).

    Reutiliza `inbox.parse` y `ARCHIVED` (punto único del formato del
    buzón). Sin buzones = {} (el mecanismo sale ciego en `observa`).
    """
    import inbox as inbox_mod
    raiz = os.path.join(gestion, "inbox")
    if not os.path.isdir(raiz):
        return {}
    grupos: dict[str, list] = {}
    for pm in inbox_mod.mailboxes(raiz):
        grupos.setdefault(pm, []).extend(
            inbox_mod.messages(raiz, pm))
    try:
        archivados = glob.glob(os.path.join(raiz, "archivo", "*.md"))
    except OSError:
        archivados = []
    for path in sorted(archivados):
        m = inbox_mod.ARCHIVED.match(os.path.basename(path))
        if not m:
            continue
        try:
            with open(path, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            continue
        grupos.setdefault(m.group("pm"), []).extend(
            inbox_mod.parse(texto))
    out = {}
    for buzon in sorted(grupos):
        lats = sorted(_latencias_buzon(grupos[buzon], inbox_mod.FMT))
        if lats:
            out[buzon] = {"n": len(lats),
                          "mediana_s": statistics.median(lats),
                          "p90_s": _p90(lats)}
    return out


def observa_zombis(texto: str | None) -> dict | None:
    """Máximo de zombis por día desde `.zombis-pty.log` (None = ausente).

    Formato mínimo propuesto: `<stamp> zombis=<n> [reinicio …]`.
    """
    if texto is None:
        return None
    max_dia: dict[str, int] = {}
    reinicios = total = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        m = _ZOMBIS_RE.search(linea)
        if m is None:
            continue
        total += 1
        dia = _linea_dia(linea)
        max_dia[dia] = max(int(m.group(1)), max_dia.get(dia, 0))
        if "reinicio" in linea.lower():
            reinicios += 1
    return {"max_dia": max_dia, "reinicios": reinicios, "total": total}


def observa_vigilante(texto: str | None) -> dict | None:
    """Destrabes e interrupciones desde `.vigilante-turnos.log`.

    Formato mínimo propuesto: `<stamp> destrabe|interrupcion …`.
    """
    if texto is None:
        return None
    por_dia: dict[str, int] = {}
    destrabes = interrupciones = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        bajo = linea.lower()
        if "destrabe" in bajo:
            destrabes += 1
        elif "interrupcion" in bajo or "interrupción" in bajo:
            interrupciones += 1
        else:
            continue
        dia = _linea_dia(linea)
        por_dia[dia] = por_dia.get(dia, 0) + 1
    return {"destrabes": destrabes, "interrupciones": interrupciones,
            "por_dia": por_dia}


def observa_entregas(gestion: str) -> dict:
    """Recibos `inbox/.lanzar/*.delivery`: estado y despliegue (fila 27)."""
    por_status: dict[str, int] = {}
    por_despliegue: dict[str, int] = {}
    con_pr = noparse = 0
    recibos = sorted(glob.glob(os.path.join(
        gestion, "inbox", ".lanzar", "*.delivery")))
    for path in recibos:
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (ValueError, OSError):
            noparse += 1
            continue
        if not isinstance(datos, dict):
            noparse += 1
            continue
        por_status[str(datos.get("status"))] = (
            por_status.get(str(datos.get("status")), 0) + 1)
        desp = datos.get("despliegue")
        estado = desp.get("estado") if isinstance(desp, dict) else None
        por_despliegue[str(estado)] = por_despliegue.get(str(estado), 0) + 1
        if datos.get("pr") is not None:
            con_pr += 1
    return {"total": len(recibos) - noparse, "por_status": por_status,
            "por_despliegue": por_despliegue, "con_pr": con_pr,
            "sin_desplegar": por_despliegue.get("sin_estado", 0),
            "no_parsean": noparse}


def _mencion_pr(texto: str | None) -> int | None:
    m = _PR_RE.search(texto or "")
    return int(m.group(1)) if m else None


def _origen_por_blame(repo: str, sha: str, archivos: list[str]) -> int | None:
    """PR que introdujo el bug: blame del padre sobre las líneas que el fix
    quita (`git blame -L` por hunk borrado); el origen más repetido manda.
    Sin líneas quitadas o sin mención en el origen = None (sin atribuir)."""
    from collections import Counter
    origenes: Counter = Counter()
    for archivo in archivos:
        try:
            r = subprocess.run(
                ["git", "show", "-U0", "--format=", sha, "--", archivo],
                cwd=repo, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode != 0:
            continue
        for linea in r.stdout.splitlines():
            if not linea.startswith("@@ "):
                continue
            m = re.match(r"@@ -(\d+)(?:,(\d+))?", linea)
            if not m or int(m.group(2) or "1") <= 0:
                continue
            ini, n = int(m.group(1)), int(m.group(2) or "1")
            try:
                b = subprocess.run(
                    ["git", "blame", "-L", f"{ini},+{n}", f"{sha}^",
                     "--", archivo],
                    cwd=repo, capture_output=True, text=True, timeout=60)
            except (OSError, subprocess.SubprocessError):
                continue
            if b.returncode != 0:
                continue
            for bl in b.stdout.splitlines():
                h = bl.split(" ", 1)[0].lstrip("^")
                if re.fullmatch(r"[0-9a-f]{7,40}", h) and not h.startswith(sha):
                    origenes[h] += 1
    for origen, _ in origenes.most_common():
        try:
            r = subprocess.run(
                ["git", "log", "-1", "--format=%s", origen],
                cwd=repo, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and r.stdout.strip() != sha:
            pr = _mencion_pr(r.stdout)
            if pr is not None:
                return pr
    return None


def observa_escapes(repo: str, dias: int = 7) -> list[dict]:
    """Fix/revert sobre código mergeado (fila 20): `git log` de `dias` días.

    Atribuye por mención `#N` en el mensaje o por blame de las líneas que
    el fix quita; lo demás sale «sin atribuir», sin adivinar.
    """
    r = subprocess.run(
        ["git", "log", f"--since={dias} days ago",
         "--format=%H%x00%s%x00%cI"], cwd=repo,
        capture_output=True, text=True, timeout=120)
    if r.returncode != 0:
        raise ValueError(f"sin git log en {repo}: {r.stderr.strip()[:120]}")
    fijos = []
    for linea in r.stdout.splitlines():
        partes = linea.split("\x00")
        if len(partes) != 3:
            continue
        sha, titulo, _ = partes
        if not _ESCAPE_RE.search(titulo):
            continue
        pr = _mencion_pr(titulo)
        if pr is None:
            try:
                fr = subprocess.run(
                    ["git", "show", "--format=", "--name-only", sha],
                    cwd=repo, capture_output=True, text=True, timeout=60)
            except (OSError, subprocess.SubprocessError):
                fr = None
            archivos = ([a for a in (fr.stdout.splitlines() if fr
                                     and fr.returncode == 0 else [])
                         if a.strip()]
                        if fr is not None else [])
            pr = _origen_por_blame(repo, sha, archivos)
        fijos.append({"sha": sha, "titulo": titulo,
                      "pr": pr if pr is not None else "sin atribuir"})
    return fijos


def _ciego(num: int, nombre: str, falta: str, registro: str) -> str:
    return (f"{num} {nombre}: CIEGO (falta {falta}; registro mínimo: "
            f"{registro})")


def _por_dia(por_dia: dict) -> str:
    return ", ".join(f"{d}: {por_dia[d]}" for d in sorted(por_dia))


def _fuentes(gestion: str) -> dict:
    """Lee y analiza todas las fuentes compartidas por ambas vistas."""
    if not os.path.isdir(gestion):
        raise ValueError(f"sin gestión: {gestion}")
    bloq = observa_bloqueos(_leer_log(
        os.path.join(gestion, "inbox", ".bloqueos.log")))
    gates = observa_gates(_filas_jsonl(gestion, GATES))
    ticks = observa_ticks(_leer_log(
        os.path.join(gestion, "inbox", ".lanzar", "tick.log")))
    wakes = observa_wakes(_leer_log(
        os.path.join(gestion, "inbox", ".wakes.log")))
    wbloq = observa_wake_bloqueos(_leer_log(
        os.path.join(gestion, "inbox", ".wake-bloqueos.log")))
    zombis = observa_zombis(_leer_log(
        os.path.join(gestion, ".zombis-pty.log")))
    vig = observa_vigilante(_leer_log(
        os.path.join(gestion, ".vigilante-turnos.log")))
    try:
        ack = observa_ack(gestion)
    except (ValueError, OSError):
        ack = {}
    entregas = observa_entregas(gestion)
    try:
        escapes = observa_escapes(_repo_dream())
    except (ValueError, OSError, subprocess.SubprocessError):
        escapes = None
    return {
        "bloq": bloq, "gates": gates, "ticks": ticks, "wakes": wakes,
        "wbloq": wbloq, "zombis": zombis, "vig": vig, "ack": ack,
        "entregas": entregas, "escapes": escapes,
    }


def observa(gestion: str) -> str:
    """Tabla de mecanismos con fuente + ciegos (solo mide, sale 0)."""
    fuentes = _fuentes(gestion)
    bloq, gates, ticks = fuentes["bloq"], fuentes["gates"], fuentes["ticks"]
    wakes, wbloq = fuentes["wakes"], fuentes["wbloq"]
    zombis, vig = fuentes["zombis"], fuentes["vig"]
    ack, entregas, escapes = (fuentes["ack"], fuentes["entregas"],
                              fuentes["escapes"])
    L = [f"observa: {gestion}"]
    if glob.glob(os.path.join(gestion, "epic-*", "tickets", "HARNESS-MATRIZ.md")):
        try:
            import sys
            sys.path.insert(0, os.path.join(os.path.dirname(__file__)))
            import harness as puerto
            root = os.path.join(os.path.dirname(__file__), "..", "adapters")
            for nombre in puerto.adaptadores(root):
                m = puerto.validar_matriz(puerto.cargar(root, nombre), nombre)
                pendientes = sum(v["estado"] == "pendiente" for v in m.values())
                no_soporta = sum(v["estado"] == "no-soporta" for v in m.values())
                L.append(f"harness {nombre}: pendientes={pendientes} no-soporta={no_soporta}")
        except (ImportError, OSError, ValueError):
            L.append("harness: matriz no disponible")
    if bloq is None:
        L.append(_ciego(1, "segundo-plano", "inbox/.bloqueos.log",
                        "el guard ya escribe `fecha sid \"cmd\" regla`"))
    else:
        L.append(f"1 segundo-plano: bloqueos={bloq['segundo_plano']} "
                 f"({_por_dia({d: v['segundo_plano'] for d, v in bloq['por_dia'].items()})}); "
                 f"solo-lectura={bloq['solo_lectura']} "
                 f"inbox.py={bloq['inbox_read']} (candidatos a falso positivo)")
    if bloq is None:
        L.append(_ciego(2, "guard-otras-reglas", "inbox/.bloqueos.log",
                        "el guard ya escribe `fecha sid \"cmd\" regla`"))
    else:
        reglas = ", ".join(f"{r}={bloq['por_regla'][r]}"
                            for r in sorted(bloq["por_regla"])
                            if r != "segundo-plano") or "-"
        L.append(f"2 guard-otras-reglas: {reglas}; "
                 f"no-parsean={bloq['no_parsean']}")
    top = ", ".join(f"{t['test'][:60]}={t['n']}"
                    for t in gates["top_fallos"][:3]) or "-"
    L.append(f"3 gate: gates={gates['n']} mediana_s={gates['mediana_s']} "
             f"max_s={gates['max_s']} rojos={gates['rojos']} "
             f"(sin_fallos={gates['sin_fallos']} top={top}); cache: CIEGO "
             f"(falta registro de aciertos en mergear/cerrar; registro "
             f"mínimo: fila en gates.jsonl con etapa=gate y cache=hit|miss)")
    L.append(_ciego(4, "candado",
                    "duración de launch_lock",
                    "línea por toma y suelta en .lanzar/candado.log: "
                    "`<stamp> toma|suelta <pedido>`"))
    if ticks is None:
        L.append(_ciego(5, "tick", "inbox/.lanzar/tick.log",
                        "el lanzador ya escribe `tick omitido …`"))
    else:
        ritmo = (f"{ticks['por_minuto']:.2f}/min"
                 if ticks["por_minuto"] is not None else "s/d")
        L.append(f"5 tick: omitidos={ticks['omitidos']} "
                 f"({_por_dia(ticks['por_dia'])}); ritmo={ritmo}")
    if vig is None:
        L.append(_ciego(6, "vigilante", ".vigilante-turnos.log",
                        "`<stamp> destrabe|interrupcion <sesion> "
                        "<ticket|motivo>` (una línea por evento)"))
    else:
        L.append(f"6 vigilante: destrabes={vig['destrabes']} "
                 f"interrupciones={vig['interrupciones']} "
                 f"({_por_dia(vig['por_dia'])})")
    L.append(_ciego(7, "reap-sweep", "log propio de reap/sweep/borrado",
                    "`<stamp> reap|sweep|borro <sesion>` "
                    "(una línea por evento)"))
    if zombis is None:
        L.append(_ciego(8, "zombis", ".zombis-pty.log",
                        "`<stamp> zombis=<n> [reinicio …]` "
                        "(una línea por medición)"))
    else:
        L.append(f"8 zombis: max={_por_dia(zombis['max_dia'])} "
                 f"reinicios={zombis['reinicios']}")
    if wakes is None:
        L.append(_ciego(9, "wake", "inbox/.wakes.log",
                        "despertar_nucleo ya escribe `<stamp> <buzon> woke …`"))
    else:
        por_buz = ", ".join(f"{b}={wakes['por_buzon'][b]}"
                            for b in sorted(wakes["por_buzon"])) or "-"
        otras = ", ".join(f"{t}={wakes['otras'][t]}"
                          for t in sorted(wakes["otras"])) or "-"
        lat = ", ".join(f"{b}={ack[b]['mediana_s']:.0f}s"
                        for b in sorted(ack)) or "s/d"
        L.append(f"9 wake: wakes={wakes['wakes']} lineas={wakes['lineas']} "
                 f"({_por_dia(wakes['por_dia'])}); por-buzon: {por_buz}; "
                 f"otras: {otras}; "
                 f"bloqueados={(wbloq['total'] if wbloq else 0)}; "
                 f"ack-mediana-s: {lat}")
    L.append(_ciego(10, "buzon-relay", "registro de despertares del mod",
                    "`<stamp> desperto <buzon>` en .buzon-relay.log "
                    "(una línea por despertar)"))
    if gates["cola_n"]:
        L.append(f"11 merge-cola: colas(pr nulo)={gates['cola_n']} "
                 f"mediana_s={gates['cola_mediana_s']}; "
                 f"suites-por-PR: CIEGO (falta etapa en gates.jsonl; "
                 f"espera MERGE-ETAPAS)")
    else:
        L.append(_ciego(11, "merge-cola",
                        "filas etapa de mergear en gates.jsonl",
                        "MERGE-ETAPAS: campo etapa (espera PR 128)"))
    L.append(f"12 politica-tests: gates-sin-reporte={gates['sin_reporte']} "
             f"de {gates['n']}")
    L.append(f"13 sin-question: "
             f"question={(bloq['por_regla'].get('question', 0) if bloq else 0)} "
             f"en {(len(bloq['por_dia']) if bloq else 0)} días")
    L.append(_ciego(14, "candados-neto", "log de rechazos de mergear",
                    "fila en gates.jsonl con etapa=mergear y "
                    "rechazo=candados (más motivo si --candados-ok)"))
    L.append(_ciego(15, "rojo-sin-fix", "log de rechazos de mergear",
                    "fila en gates.jsonl con etapa=mergear y "
                    "rechazo=sin-rojo (más motivo si --sin-rojo)"))
    L.append(f"16 cola-rojos: rojos-cola={gates['cola_rojos']} "
             f"de {gates['cola_n']} colas (pr nulo)")
    L.append(_ciego(17, "gate-rapido", "implementación (pendiente)",
                    "filas en gates.jsonl con etapa cuando exista"))
    if gates["mediana_s"] is None:
        L.append(_ciego(18, "suite", "gates.jsonl",
                        "el gate ya escribe duracion_s por fila"))
    elif not gates["arboles"]:
        L.append(f"18 suite: mediana_s={gates['mediana_s']} "
                 f"max_s={gates['max_s']}; flaky: CIEGO (las filas no traen "
                 f"el SHA del árbol; registro mínimo: campo tree=<sha> "
                 f"por fila en gates.jsonl)")
    else:
        L.append(f"18 suite: mediana_s={gates['mediana_s']} "
                 f"max_s={gates['max_s']}; "
                 f"flaky: {gates['arboles_mixtos']} árboles con rojo y verde "
                 f"de {gates['arboles']}")
    L.append(_ciego(19, "pre-push", "log del hook",
                    "una línea por push rechazado en .pre-push.log: "
                    "`<stamp> rechazo <repo> <motivo>`"))
    if escapes is None:
        L.append(_ciego(20, "escapes", "git legible del repo",
                        "git log del repo que contiene a dream.py"))
    else:
        sin_atr = sorted(f["sha"][:12] for f in escapes
                         if f["pr"] == "sin atribuir")
        con_pr = sum(1 for f in escapes if f["pr"] != "sin atribuir")
        L.append(f"20 escapes: fixes={len(escapes)} (7 días) "
                 f"atribuidos={con_pr} sin-atribuir={sin_atr}")
    L.append(_ciego(21, "pr-vida", "gh con red (sin red en este entorno)",
                    "`gh pr list --state merged` por semana"))
    L.append(_ciego(22, "merge-al-dia",
                    "filas etapa de mergear en gates.jsonl",
                    "MERGE-ETAPAS: campo etapa (espera PR 128)"))
    L.append(_ciego(23, "conflictos",
                    "filas etapa con resultado conflicto",
                    "MERGE-ETAPAS: campo etapa (espera PR 128)"))
    for num, nombre in ((24, "head-exacto"), (25, "cola-en-curso"),
                        (26, "tope-merge")):
        L.append(_ciego(num, nombre,
                        "fila por resultado de mergear en gates.jsonl",
                        "etapa=mergear con motivo (la define MERGE-ETAPAS); "
                        "si la fila trae el motivo no hace falta otro log"))
    L.append(f"27 cierre: recibos={entregas['total']} "
             f"status={entregas['por_status'] or '-'} "
             f"despliegue={entregas['por_despliegue'] or '-'} "
             f"con-pr={entregas['con_pr']}")
    return "\n".join(L) + "\n"


def indicadores(gestion: str) -> dict[str, dict]:
    """Snapshot estructurado; una fuente ausente se representa como ciega."""
    fuentes = _fuentes(gestion)
    bloq, gates, ticks = fuentes["bloq"], fuentes["gates"], fuentes["ticks"]
    wakes, wbloq = fuentes["wakes"], fuentes["wbloq"]
    vig, zombis = fuentes["vig"], fuentes["zombis"]
    entregas, escapes, ack = (fuentes["entregas"], fuentes["escapes"],
                              fuentes["ack"])
    resultado = {
        "gate_total": (gates["n"], gates["n"]), "gate_rojos": (gates["rojos"], gates["n"]),
        "gate_mediana_s": (gates["mediana_s"], gates["n"]), "gate_max_s": (gates["max_s"], gates["n"]),
        "tick_omitidos": ((ticks["omitidos"], ticks["omitidos"]) if ticks is not None else (None, 0)),
        "wake_total": ((wakes["wakes"], wakes["wakes"]) if wakes is not None else (None, 0)),
        "bloqueos_segundo_plano": ((bloq["segundo_plano"], bloq["segundo_plano"]) if bloq is not None else (None, 0)),
        "guard_otras_reglas": ((sum(v for k, v in bloq["por_regla"].items() if k != "segundo-plano"), bloq["no_parsean"]) if bloq is not None else (None, 0)),
        "candado": (None, 0),
        "vigilante_destrabes": ((vig["destrabes"], vig["destrabes"] + vig["interrupciones"]) if vig is not None else (None, 0)),
        "reap_sweep": (None, 0), "zombis": ((zombis["total"], zombis["reinicios"]) if zombis is not None else (None, 0)),
        "buzon_relay": (None, 0),
        "merge_cola": ((gates["cola_mediana_s"], gates["cola_n"]) if gates["cola_n"] else (None, 0)),
        "politica_tests": (gates["sin_reporte"], gates["n"]),
        "sin_question": ((bloq["por_regla"].get("question", 0), len(bloq["por_dia"])) if bloq is not None else (None, 0)),
        "candados_neto": (None, 0), "rojo_sin_fix": (None, 0), "cola_rojos": (gates["cola_rojos"], gates["cola_n"]),
        "gate_rapido": (None, 0), "suite_mediana_s": (gates["mediana_s"], gates["n"]), "pre_push": (None, 0),
        "escapes": ((len(escapes), len(escapes)) if escapes is not None else (None, 0)),
        "pr_vida": (None, 0), "merge_al_dia": (None, 0), "conflictos_merge": (None, 0),
        "head_exacto": (None, 0), "cola_en_curso": (None, 0), "tope_merge": (None, 0),
        "cierre": (entregas["total"], entregas["total"]),
        "ack_mediana_s": ((statistics.median([x["mediana_s"] for x in ack.values()]), len(ack)) if ack else (None, 0)),
        "wake_bloqueados": ((wbloq["total"], wbloq["total"]) if wbloq is not None else (None, 0)),
    }
    snap = {k: {"valor": valor, "n": n, "ciego": valor is None} for k, (valor, n) in resultado.items()}
    for nombre in ("lead_time_pending_merged", "tasa_devoluciones", "espera_decision_dueno", "horas_ociosas_pm",
                   "lanzamientos_bloqueados", "escaladas_repetidas_check", "intervenciones_manuales"):
        snap[nombre] = {"valor": None, "n": 0, "ciego": True}
    return snap


# DEV-TOKENS (dueño 2026-11-24): por pedido del dev, dónde gasta: turnos,
# contexto, tokens, herramientas y costo acumulado. El pedido sale del recibo
# en `inbox/.lanzar/` (log con `session`); la sesión se lee por el puerto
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
    """Resultado del pedido desde el estado del recibo `.delivery`."""
    if status in _DEV_ENTREGADO:
        return "entregado"
    if status in _DEV_DEVUELTO:
        return "devuelto"
    if status in _DEV_DESCARTADO:
        return "descartado"
    return "en curso"


def _dev_pedidos(root: str, desde=None) -> list[dict]:
    """Pedidos con sesión del log de `.lanzar` (uno por id, el último manda),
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
    """Estado del recibo `.delivery` del pedido, o None sin recibo."""
    try:
        with open(os.path.join(root, ".lanzar", pid + ".delivery"),
                  encoding="utf-8") as f:
            datos = json.load(f)
    except (OSError, ValueError):
        return None
    return datos.get("status") if isinstance(datos, dict) else None


def _dev_lector_puerto(nombre: str, root: str):
    """El adapter del harness por el puerto (el nombre viene de los datos)."""
    import harness as puerto
    base = os.path.normpath(os.path.join(os.path.dirname(
        os.path.abspath(__file__)), "..", "adapters"))
    return puerto.cargar(base, nombre).crear(root)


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


def observa_devs(gestion: str, desde: str | None = None,
                 crear_lector=None) -> str:
    """`observa devs <gestion> [--desde FECHA]`: gasto por pedido del dev.

    Una fila por pedido con sesión en `inbox/.lanzar/log` (ticket, PM,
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
    for pedido in _dev_pedidos(root, fecha_desde):
        nombre = pedido.get("harness")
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
