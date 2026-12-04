#!/usr/bin/env python3
"""LOTE-CHICOS: las entregas chicas se juntan en una línea por PM.

Toda la política del lote vive aquí; los demás módulos solo llaman a estas
funciones. El lote **es** una línea de `lines.py` (`lote-<PM>`), con nombre y
reglas de apertura propios: no hay segunda implementación de línea.

El diff se mide al entregar. Con `[lote]` ausente el lote está apagado y todo
sigue como hoy; con la tabla presente, un valor que falta cae al default y
`max_lineas = 0` apaga el lote igual.
"""
from __future__ import annotations

import os
import re
import time
from pathlib import Path

from core.records import TOPE_LINEA  # CORTE-CAPAS-BOARD: capa 0
from core import receipt_contract as _contrato

SECCION = "lote"
PREFIJO = "lote-"
POR_DEFECTO = {"max_lineas": 60, "max_lineas_lote": 300, "espera_max_min": 45}
_URGENCIA = re.compile(r"(?im)^\s*urgencia\s*:\s*s[ií]\b", re.IGNORECASE)
_DEPENDE = re.compile(r"(?im)^\*\*Depende de:\*\*\s*(.+)$")
_ID_TICKET = re.compile(r"\b([A-Z][A-Z0-9]*-\d+)\b")
_SIN_DEPENDENCIA = {"", "—", "-", "n/a", "none", "ninguna"}
_RENOMBRE = " => "
_TESTS = "scripts/tests/"


def umbrales(project: str | None) -> dict:
    """Umbrales efectivos: los del `[lote]` del proyecto, o los defaults.

    Nunca lanza: un valor ausente, no entero o negativo cae al default.
    """
    salida = dict(POR_DEFECTO)
    try:
        tabla = _contrato.leer(project).get(SECCION)
    except (OSError, ValueError):
        return salida
    if not isinstance(tabla, dict):
        return salida
    for clave, defecto in POR_DEFECTO.items():
        valor = tabla.get(clave)
        if valor is None:
            continue
        if isinstance(valor, bool) or not isinstance(valor, int) or valor < 0:
            continue
        salida[clave] = valor
    return salida


def habilitado(project: str | None) -> bool:
    """¿El proyecto declaró `[lote]`? Sin tabla, el flujo es el de hoy."""
    try:
        return isinstance(_contrato.leer(project).get(SECCION), dict)
    except (OSError, ValueError):
        return False


def nombre_linea(pm: str | None) -> str:
    """La línea del PM: `lote-<PM>`, sin el prefijo `pm-`."""
    limpio = re.sub(r"^pm-", "", str(pm or "").strip().lower())
    return PREFIJO + limpio.replace(" ", "-")


def es_linea_lote(nombre: str | None) -> bool:
    return isinstance(nombre, str) and nombre.startswith(PREFIJO)


def lineas_produccion(project: str, base: str, sha: str, *, git=None) -> int:
    """Líneas del diff de producción: sin tests, sin renombradas ni movidos.

    `--find-renames` junta el viejo y el nuevo nombre en una sola entrada con
    `=>`: se descarta entera. Un `0 0` sin `=>` es un cambio de modo, no aporta.
    """
    from worktree.state import git as _git
    consultar = git or _git
    total = 0
    salida = consultar(project, "diff", "--find-renames", "--numstat", base, sha)
    for fila in salida.splitlines():
        campos = fila.split("\t")
        if len(campos) != 3:
            continue
        anadidas, borradas, ruta = campos
        if _RENOMBRE in ruta or ruta.startswith(_TESTS) or f"/{_TESTS}" in ruta:
            continue
        if anadidas == "-" or borradas == "-":
            continue
        try:
            if int(anadidas) == 0 and int(borradas) == 0:
                continue
            total += int(anadidas) + int(borradas)
        except ValueError:
            continue
    return total


def archivos_tocados(project: str, base: str, sha: str, *, git=None) -> list[str]:
    """Rutas del diff, sin seguir renombrados: para juzgar las exclusiones."""
    from worktree.state import git as _git
    consultar = git or _git
    return [r for r in consultar(project, "diff", "--name-only", "--no-renames",
                                 base, sha).splitlines() if r.strip()]


def borra_asserts(project: str, base: str, sha: str) -> bool:
    """El diff neto quita una aserción de un test (candados los juzga el PO)."""
    import subprocess
    try:
        diff = subprocess.run(["git", "-C", project, "diff", "--unified=3", base, sha, "--"],
                              capture_output=True, text=True, timeout=30).stdout
    except (OSError, subprocess.SubprocessError):
        return False
    import gate.lock_scan as candados
    return bool(candados.hallados_en_diff(diff, sha, project))


def toca_compartido(project: str, archivos) -> bool:
    """Toca `frontera.txt`, `capas.txt` o un COMPARTIDOS declarado."""
    try:
        compartidos = {_contrato.ruta_normal(r) for r in _contrato.compartidos(project)}
    except (OSError, ValueError):
        compartidos = set()
    for relativo in archivos:
        normal = _contrato.ruta_normal(relativo)
        if normal in compartidos or Path(relativo).name in ("frontera.txt", "capas.txt"):
            return True
    return False


def texto_ticket(entry: dict, gestion: str | None) -> str:
    """Cabecera del ticket del pedido, si el ticket está en la gestión."""
    ticket = entry.get("ticket")
    if not ticket or not gestion:
        return ""
    for ruta in sorted(Path(gestion).glob(f"epic-*/tickets/{ticket}.md")):
        try:
            return ruta.read_text(encoding="utf-8", errors="replace")
        except OSError:
            return ""
    return ""


def es_urgente(entry: dict, gestion: str | None = None, texto: str | None = None) -> bool:
    """Urgente = ticket del PM de urgencias o cabecera `urgencia: sí`."""
    pm = re.sub(r"^pm-", "", str(entry.get("pm") or "").strip().lower())
    if pm == "urgencias":
        return True
    if texto is None:
        texto = texto_ticket(entry, gestion or entry.get("gestion"))
    return bool(_URGENCIA.search(texto or ""))


def dependencia(entry: dict, gestion: str | None = None, texto: str | None = None) -> str | None:
    """El ticket que declara `**Depende de:**`, o None."""
    if texto is None:
        texto = texto_ticket(entry, gestion or entry.get("gestion"))
    encontrada = _DEPENDE.search(texto or "")
    if encontrada is None:
        return None
    valor = encontrada.group(1).strip().lower()
    if valor in _SIN_DEPENDENCIA:
        return None
    hallada = _ID_TICKET.search(encontrada.group(1).upper())
    return hallada.group(1) if hallada else None


def depende_fuera_de_main(dep: str | None, root: str) -> bool:
    """La dependencia no tiene ningún recibo en main (fail-closed)."""
    if not dep:
        return False
    import board.status as status
    return not any(status.en_main(datos) for _pid, datos, _ruta in status.recibos(dep, root))


def choca_con_lote(root: str, entry: dict, sha: str) -> bool:
    """¿El diff de la entrega choca con lo que el lote ya tiene? (merge-tree)."""
    from worktree import lines as _lineas; from worktree import state as nucleo
    nombre = nombre_linea(entry.get("pm"))
    if _lineas.destino(root, nombre) is None:
        return False
    cabeza = nucleo.git(_lineas.line(root, nombre)["directory"], "rev-parse", "HEAD")
    try:
        nucleo.git(entry["project"], "merge-tree", "--write-tree", "--no-messages",
                   cabeza, sha)
    except ValueError:
        return True
    return False


def exclusiones(archivos=(), *, project: str | None = None, asserts: bool = False,
                dependencia_fuera: bool = False, conflicto: bool = False) -> list[str]:
    """Las exclusiones del punto 3 del ticket; cada una manda la entrega sola."""
    encontradas = []
    if asserts:
        encontradas.append("borra asserts")
    if toca_compartido(project, archivos):
        encontradas.append("toca frontera.txt/capas.txt/COMPARTIDOS")
    if dependencia_fuera:
        encontradas.append("depende de ticket fuera de main")
    if conflicto:
        encontradas.append("choca con el lote")
    return encontradas


def _decision(destino: str, motivo: str, lineas: int) -> dict:
    return {"destino": destino, "motivo": motivo, "lineas": lineas}


def pr_propia(entry: dict) -> str | None:
    """Rama de la PR abierta en que trabaja el pedido, o None (LOTE-RETRY-PROPIO).

    Un retry con PR abierta nace en la rama de esa PR (`reusar_rama`): su diff
    medido es solo el arreglo y casi siempre es chico, pero su commit no vive en
    la línea del lote, así que el lote nunca lo vería integrado y la PR quedaría
    esperando para siempre. La rama ajena a `dev/<id>` delata el retry aunque el
    recibo no conserve `rama_pr`. Un pedido del lote al que se le abrió su PR
    propia después de entregar (`pr`/`pr_abierta`) también se delata: ya no debe
    volver al lote, sigue en su PR.
    """
    if entry.get("pr_retry") or entry.get("rama_pr"):
        return entry.get("rama_pr") or f"PR #{entry['pr_retry']}"
    pr = entry.get("pr") or entry.get("pr_abierta")
    if pr and es_linea_lote(entry.get("linea")):
        return f"PR #{pr}"
    rama = entry.get("branch") or ""
    if rama.startswith("dev/") and entry.get("id") and rama != f"dev/{entry['id']}":
        return rama
    return None


def decidir(entry: dict, *, lineas: int, urgente: bool = False, excluidas=(),
            topes: dict | None = None, project: str | None = None) -> dict:
    """La decisión única: al lote o a su propia PR (esta última es el hoy)."""
    vigentes = dict(topes) if topes is not None else umbrales(project)
    tope = vigentes["max_lineas"]
    if tope == 0:
        return _decision("propio", "lote apagado (max_lineas = 0)", lineas)
    rama_pr = pr_propia(entry)
    if rama_pr:
        return _decision("propio", f"retry de una PR abierta ({rama_pr}): sigue en su PR", lineas)
    if urgente:
        return _decision("propio", "urgente: pasa directo", lineas)
    if excluidas:
        return _decision("propio", "exclusión: " + ", ".join(excluidas), lineas)
    if lineas > tope:
        return _decision("propio", f"{lineas} líneas > {tope}", lineas)
    return _decision("lote", f"{lineas} líneas ≤ {tope}", lineas)


def decidir_entrega(root: str, entry: dict, sha: str, *, project: str | None = None) -> dict:
    """Mide el diff de producción y aplica urgencias y exclusiones.

    Si no se puede medir, manda la entrega sola: es la conducta de hoy, nunca
    un lote por falta de datos.
    """
    project = project or entry.get("project") or ""
    topes = umbrales(project)
    try:
        base = entry["base"]
        lineas = lineas_produccion(project, base, sha)
        archivos = archivos_tocados(project, base, sha)
        gestion = entry.get("gestion")
        dep = dependencia(entry, gestion)
        excluidas = exclusiones(
            archivos, project=project,
            asserts=borra_asserts(project, base, sha),
            dependencia_fuera=depende_fuera_de_main(dep, root),
            conflicto=choca_con_lote(root, entry, sha))
        return decidir(entry, lineas=lineas, urgente=es_urgente(entry, gestion),
                       excluidas=excluidas, topes=topes, project=project)
    except (KeyError, OSError, ValueError):
        return decidir(entry, lineas=topes["max_lineas"] + 1, topes=topes, project=project)


def campos(entry: dict, decision: dict) -> dict:
    """Los campos que la entrega escribe en el recibo, según la decisión.

    Vivir aquí (y no en `delivery.py`) mantiene el diff de ese archivo en cero:
    tiene un tope R5 congelado en `frontera.txt`.
    """
    if decision["destino"] == "lote":
        return {"linea": decision.get("linea"), "lote": decision, "lote_ts": time.time()}
    return {"linea": entry["linea"]} if entry.get("linea") else {}


def linea_del_pedido(root: str, request_id: str) -> str | None:
    """Fuente única de la línea del pedido: recibo con fallback al lanzamiento.

    El recibo manda (el lote lo escribe al entregar vía `campos`); el
    lanzamiento solo cubre el hueco cuando el recibo aún no trae línea
    (MERGE-LOTE-LINEA #994: el recibo trae `lote-X` y el lanzamiento no).
    Sin línea en ninguno, None. Nunca lanza: recibo ilegible o pedido sin
    lanzamiento verificable es «sin línea», no un error.
    """
    import json
    from worktree import state as _estado
    try:
        datos = json.loads(_estado.receipt(root, request_id).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        datos = {}
    if isinstance(datos, dict) and datos.get("linea"):
        return datos["linea"]
    try:  # lectura pura del lanzamiento: `_entry` valida el worktree con git (proceso real)
        hallados = [e for e in _estado.launch_records(root) if e.get("id") == request_id]
    except (OSError, ValueError):
        return None
    return hallados[0].get("linea") if len(hallados) == 1 else None


def preparar(root: str, entry: dict, decision: dict) -> str | None:
    """Abre la línea-lote si falta y devuelve su nombre (la abre quien decide)."""
    if decision["destino"] != "lote":
        return None
    from worktree import lines as _lineas
    nombre = nombre_linea(entry.get("pm"))
    if _lineas.destino(root, nombre) is None:
        _lineas.open_line(root, nombre, entry.get("pm") or "", entry["project"])
    return nombre


def al_entregar(root: str, entry: dict, sha: str) -> dict:
    """Punto único de decisión al entregar: nunca abre PR propia para el lote."""
    if not habilitado(entry.get("project") or ""):
        return _decision("propio", "sin [lote]: lote apagado", 0)
    decision = decidir_entrega(root, entry, sha)
    if decision["destino"] == "lote":
        try:
            decision["linea"] = preparar(root, entry, decision)
        except (OSError, ValueError) as exc:
            # Una línea que no se puede abrir no frena la entrega: sale sola.
            decision = _decision("propio", f"no se pudo abrir la línea del lote: {exc}",
                                 decision["lineas"])
    if entry.get("id"):  # M-2286: el hook de entrega dispara al revisor, no `delivery.py`
        from worktree import reviewer as _rev
        _rev.disparar_pm(root, entry, {"commit": sha})
    return decision


def _creado(pedido: dict, ahora: float) -> float:
    valor = pedido.get("lote_ts", pedido.get("creado"))
    if isinstance(valor, (int, float)) and not isinstance(valor, bool):
        return float(valor)
    if isinstance(valor, str):
        from datetime import datetime
        try:
            return datetime.fromisoformat(valor.replace("Z", "+00:00")).timestamp()
        except ValueError:
            pass
    return ahora


def listo_para_pr(pedidos, *, lineas_totales: int = 0, ahora: float | None = None,
                  forzar: bool = False, topes: dict | None = None) -> bool:
    """El lote abre su PR con lo primero que ocurra, sin reloj nuevo.

    `pedidos` son los vivos de la línea, integrados o no; cada uno trae
    `lote_ts` o `creado`. El reloj lo mira el barrido en su pasada: no hay
    temporizador.
    """
    vigentes = dict(topes) if topes is not None else POR_DEFECTO
    if forzar:
        return True
    if len(pedidos) >= TOPE_LINEA:
        return True
    if lineas_totales >= vigentes["max_lineas_lote"]:
        return True
    if not pedidos:
        return False
    instante = time.time() if ahora is None else ahora
    antiguo = min(_creado(pedido, instante) for pedido in pedidos)
    return (instante - antiguo) >= vigentes["espera_max_min"] * 60


def exigir_listo(root: str, entry: dict, linea: str, *, ahora: float | None = None) -> None:
    """La PR de un lote no se registra hasta que el barrido vea una condición.

    `Espera` la reintenta el motor en su próxima pasada: sin aviso al PM ni
    reloj nuevo.
    """
    if not es_linea_lote(linea):
        return
    from worktree import lines as _lineas; from worktree import state as nucleo
    pedidos = _lineas.line_requests(root, linea)
    totales = sum((d.get("lote") or {}).get("lineas", 0) for d in pedidos)
    forzar = any(d.get("lote_forzar") for d in pedidos)
    try:
        forzar = forzar or bool(_lineas.line(root, linea).get("lote_forzar"))
    except ValueError:
        pass
    if listo_para_pr(pedidos, lineas_totales=totales, ahora=ahora,
                     forzar=forzar, topes=umbrales(entry.get("project"))):
        return
    raise nucleo.Espera(
        f"lote {linea} no listo: espera a {TOPE_LINEA} pedidos, "
        f"{umbrales(entry.get('project'))['max_lineas_lote']} líneas o "
        f"{umbrales(entry.get('project'))['espera_max_min']} min del más antiguo",
        tipo="lote", de=linea)


def revisar(root: str, repo: str, *, ahora: float | None = None) -> list[str]:
    """Pasada del barrido: dice qué lotes ya pueden abrir su PR (solo lectura).

    Nunca tira la pasada: un registro ilegible no es motivo para frenar el barrido.
    """
    from worktree import lines as _lineas
    salidas = []
    try:
        rutas = sorted((Path(root) / ".lineas").glob(f"{PREFIJO}*.json"))
    except OSError:
        return salidas
    for ruta in rutas:
        nombre = ruta.stem
        if _lineas.destino(root, nombre) is None:
            continue
        pedidos = _lineas.line_requests(root, nombre)
        totales = sum((d.get("lote") or {}).get("lineas", 0) for d in pedidos)
        if listo_para_pr(pedidos, lineas_totales=totales, ahora=ahora,
                         topes=umbrales(repo)):
            salidas.append(f"lote: {nombre} listo para PR "
                           f"({len(pedidos)} pedidos, {totales} líneas)")
    return salidas


def sacar(root: str, entry: dict, motivo: str) -> str | None:
    """Devolver un ticket del lote lo saca; el resto sigue en la línea."""
    from worktree import lines as _lineas
    return _lineas.revertir_integra(root, entry, motivo)


def nota_salida(root: str, pid: str, motivo: str) -> str:
    """Nota que el recibo del ticket sacado deja para el PM."""
    return f"sacado del lote: {motivo}" if pid else ""


def registrar_cierre(root: str, nombre: str, sha: str, cerrados) -> dict:
    """El merge de la PR del lote cierra cada ticket como cierra una línea."""
    return {"linea": nombre, "sha": sha, "cerrados": list(cerrados)}


def metricas(root: str, project: str, *, desde: float | None = None,
             ahora: float | None = None) -> dict:
    """Números de METRICAS-SINCERAS sobre lo que ya hay en los recibos.

    Sin 24 h de ventana los porcentiles se entregan como lista y su p90 como
    None: no se inventa un número con menos datos.
    """
    from worktree import state as nucleo
    from core import thresholds as umbrales
    instante = time.time() if ahora is None else ahora
    inicio = desde if desde is not None else instante - umbrales.VENTANA_METRICAS_S
    tickets, prs, entregas, del_lote = set(), set(), [], 0
    for _pid, datos, _ruta in nucleo.recibos(root):
        if datos.get("status") not in nucleo.FINAL and not datos.get("pr"):
            continue
        cuando = datos.get("lote_ts") or _creado(datos, instante)
        if cuando < inicio:
            continue
        tickets.add(datos.get("ticket") or _pid)
        if datos.get("pr"):
            prs.add(datos["pr"])
        entregas.append(cuando)
        lote_datos = datos.get("lote")
        if isinstance(lote_datos, dict) and lote_datos.get("destino") == "lote":
            del_lote += 1
    dias = max((instante - inicio) / 86400, 1e-9)
    return {"proyecto": project, "ventana_inicio": inicio, "ventana_fin": instante,
            "horas": round((instante - inicio) / 3600, 2),
            "prs_por_dia": round(len(prs) / dias, 2),
            "tickets_por_dia": round(len(tickets) / dias, 2),
            "coordinacion_por_ticket_s": None,  # requiere METRICAS-SINCERAS en main
            "lead_time_chicos_p90_s": None,
            "urgencias_p90_s": None,
            "entregas": len(entregas), "entregas_en_lote": del_lote}
