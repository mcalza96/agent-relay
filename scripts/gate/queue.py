"""Cola visible de gates: encolar sin bloquear y lanzar el drenador único.
`entregar`/`mergear` encolan en `<gestion>/.sesiones/gate-cola.jsonl`; cada pedido corre en su
hijo (`gate_concurrencia`): merge primero, sobre la fusión F; entrega sobre el commit del dev.
"""
from __future__ import annotations

import concurrent.futures, core.paths as _paths
from core.records import GATE_VIVOS as VIVOS, gate_leer as _leer, gate_orden as _orden  # CORTE-CAPAS-BOARD: capa 0
import contextlib
import fcntl
import fnmatch
import core.config as _g
from worktree import evidence as evidencia
from gate import gate_status as gate_estado
from worktree import state as nucleo
from messaging.store import proyectar_recibo
from core import installation
import json
import gate.drain as drenaje_fondo, messaging.routing as ruteo, sweep.skill_sync as skill_al_dia  # R3 (M-2281): acción directa; arista en capas.txt
from gate import boundary as frontera
from subprocess import Popen
from core import sweep_primitives as _fondo  # CORTE-CAPAS-FONDO R3: huerfano() es primitiva baja
from messaging import vigil_alarms  # VIGIA-MECANICO: la lógica de avisos vive en messaging
from worktree import approvals as _aprobaciones  # reintentos y avisos de infra (única política)
import os
import signal
import sys
import threading
import time
from datetime import datetime
from pathlib import Path
# CORTE-CAPAS-MAILBOX R3: sin service locator; `seccion_check` se llama directo desde el buzón.

try:
    import resource
except ImportError:  # pragma: no cover - sin resource no hay CPU/RSS
    resource = None  # type: ignore[assignment]

COLA = "gate-cola.jsonl"
BLOQUEO = "gate-cola.lock"
DRENADOR = "gate-drenador.lock"
MENSAJE_DRENADOR = "la cola la drena el worker {pid}; se encola y listo"

# Un solo tipo de cola por pedido: el merge pasa antes que la entrega.
TIPOS = ("merge", "entrega")
SIN_VEREDICTO = "sin veredicto"  # el hijo murió sin dejar veredicto: fallo de infraestructura

# Estados con trabajo pendiente o en curso; el resto es terminal.
# VIVOS se reexporta desde core.records (CORTE-CAPAS-BOARD).
REEMPLAZADO = "reemplazado"  # GATE-COLA-REEMPLAZO: una entrega más nueva tomó el lugar
def _sesiones(gestion: str) -> str:
    base = os.path.join(gestion, ".sesiones")
    os.makedirs(base, exist_ok=True)
    return base

def _ahora_iso() -> str:
    return datetime.now().astimezone().isoformat(timespec="seconds")


def _escribir(gestion: str, pedidos: list) -> None:
    """Reescritura atomica (tmp + replace); el llamador trae el bloqueo."""
    ruta = os.path.join(_sesiones(gestion), COLA)
    tmp = ruta + f".tmp-{os.getpid()}"
    with open(tmp, "w", encoding="utf-8") as f:
        for p in pedidos:
            f.write(json.dumps(p, ensure_ascii=False) + "\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, ruta)


def _bloqueo(gestion: str):
    """Candado de archivo de la cola (solo mutaciones; leer no bloquea)."""
    @contextlib.contextmanager
    def _dentro():
        _sesiones(gestion)
        with open(os.path.join(_sesiones(gestion), BLOQUEO), "a+") as candado:
            fcntl.flock(candado, fcntl.LOCK_EX)
            yield
    return _dentro()


def _ruta_drenador(gestion: str) -> str:
    return os.path.join(_sesiones(gestion), DRENADOR)


@contextlib.contextmanager
def _drenador(gestion: str):
    """Envoltorio fino del candado de la primitiva: mismo nombre y mensaje."""
    import core.consumer as consumidor
    with consumidor.candado(_sesiones(gestion), "gate-drenador",
                            ruta_candado=_ruta_drenador(gestion),
                            mensaje=MENSAJE_DRENADOR) as dueno:
        yield dueno


def encolar(project: str, *, sha: str, tipo: str, ticket: str | None = None,
            pr: int | None = None, clase: str = "mejora",
            quien: str | None = None, etapa: str | None = None,
            gate_base: str | None = None, **carga) -> dict:
    """Encola y vuelve; (sha, etapa) vivo devuelve el existente; el ticket manda."""
    if carga.get("root"): abs_root = _g.buzon(carga["root"]); carga["root"] = carga["root"] if os.path.isabs(carga["root"]) else abs_root
    if tipo not in TIPOS:
        raise ValueError(f"tipo de gate desconocido: {tipo!r}")
    gest = _g.raiz_gestion(project); nombre = os.path.basename(os.path.abspath(project))
    with _bloqueo(gest):
        pedidos = _leer(gest)
        from worktree import approvals as aprobaciones
        for p in pedidos:
            if p.get("estado") in VIVOS and aprobaciones.mismo_pedido(p, project, sha, tipo, pr, etapa, carga): return p
            if tipo == "merge" and pr is not None and p.get("pr") == pr and p.get("cierre-pendiente") and (ticket is None or p.get("ticket") == ticket): return p
        seq = max([p.get("seq", 0) for p in pedidos] + [0]) + 1
        nuevo_id = f"G-{seq}"
        if tipo == "entrega" and ticket:
            for p in pedidos:
                if (p.get("ticket") == ticket and p.get("tipo") == "entrega"
                        and p.get("estado") in VIVOS):
                    if p["estado"] == "corriendo": _matar(p.get("dueno"))
                    p.update(estado=REEMPLAZADO, reemplazado_por=nuevo_id, fin=_ahora_iso())
        pedido = {"id": nuevo_id, "seq": seq, "proyecto": nombre,
                  "project": project, "sha": sha, "ticket": ticket, "pr": pr,
                  "clase": clase, "quien": quien, "tipo": tipo,
                  "etapa": etapa, "gate_base": gate_base,
                  "estado": "encolado", "encolado_ts": time.time(),
                  "encolado": _ahora_iso(), "reintentos": 0}
        pedido.update(carga)
        pedidos.append(pedido)
        _escribir(gest, pedidos)
    despertar(gest)
    if (tipo == "entrega" and carga.get("root") and carga.get("request_id")
            and nucleo.receipt(carga["root"], carga["request_id"]).exists()):
        # RUST-25: `proyectar_recibo` re-verifies `_commit` for `sin_entrega → en_gate`.
        proyectar_recibo(carga["root"], carga["request_id"], "en_gate", _commit=sha)
    return pedido


def _matar(pid):
    """Mata proceso y grupo del hijo; su sesión propia preserva al drenador."""
    if not pid:
        return
    for fn in (os.killpg, os.kill):
        with contextlib.suppress(OSError):
            fn(pid, signal.SIGKILL)


def despertar(gestion: str) -> None:
    """DRENADOR-POR-EVENTO: encolar asegura ya el drenador (misma primitiva)."""
    drenaje_fondo.despertar(gestion)


def _reclamar(gestion: str) -> dict | None:
    """El primer encolado por prioridad pasa a corriendo (atomico)."""
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        # GATE-CARRIL-ENTREGA: la regla de cupos la sirve `relay gate`
        # (`carril.cupo`, `carril.reclamar`); aquí solo se ordena con la
        # clave del llamador y se traduce el pedido elegido.
        elegido = frontera.reclamo_carril(pedidos, _concurrencia(), frontera.cupo_carril(), _orden)
        if elegido is None: return None
        elegido.update(estado="corriendo", drenador=os.getpid())  # RELEVO-DRENADOR
        _escribir(gestion, pedidos)
        return dict(elegido)


def _terminar(gestion: str, pedido_id: str, estado: str,
              extra: dict | None = None) -> dict | None:
    """Marca el estado terminal: la fila manda si trae veredicto de esta corrida."""
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id:
                if p.get("estado") != REEMPLAZADO:
                    v = _veredicto_de(p, p.get("inicio_ts"))
                    if v is not None: estado, detalle = v; extra = {**(extra or {}), "detalle": detalle}
                    elif estado == "error" and SIN_VEREDICTO in ((extra or {}).get("detalle") or ""): estado = "interrumpido"
                    p["estado"], p["fin"] = estado, _ahora_iso()
                    if extra: p.update(extra)
                    _escribir(gestion, pedidos)
                return dict(p)
    return None


def retirar_pedido(gestion: str, root: str, request_id: str) -> list:
    """Saca de la cola las entradas vivas del pedido (enganche de `descartar`)."""
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        ids = [p["id"] for p in pedidos if p.get("estado") in VIVOS
               and p.get("root") in (None, root)
               and (p.get("request_id") == request_id
                    or (p.get("origen") or {}).get("request_id") == request_id)]
        for p in pedidos:
            if p["id"] in ids and p["estado"] == "corriendo": _matar(p.get("dueno"))
        _escribir(gestion, [p for p in pedidos if p["id"] not in ids])
    return ids


def _marcar_avisado(gestion: str, pedido_id: str) -> None:
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id: p["avisado_tope"] = True
        _escribir(gestion, pedidos)


def actualizar(gestion, fn):
    """Muta la cola: bloquea, lee, aplica fn(pedidos), escribe y despierta si cambió."""
    with _bloqueo(gestion):
        cambiadas = fn(pedidos := _leer(gestion))
        if cambiadas: _escribir(gestion, pedidos)
    if cambiadas: despertar(gestion)
    return cambiadas


def poner_en_espera(gestion, pedido_id, main_sha, tests):
    """ROJO-ATRIBUIDO: el merge rojo por main espera; no se devuelve ni se reclama."""
    def cambio(pedidos):
        return [p.update(estado="espera", fin=_ahora_iso(), espera_main_sha=main_sha,
                         espera_tests=list(tests or [])[:3])
                for p in pedidos if p.get("id") == pedido_id]
    actualizar(gestion, cambio)


linea_estado = gate_estado.linea_estado  # GATE-ESTADO-UNA-LINEA: el formateador vive en dw.gate_estado


def seccion_check(root: str, gestion: str, today: datetime) -> tuple[list[str], list[str]]:
    """Cola para `check`: quién espera y aviso único al PO tras `gate_tope_s`."""
    import messaging.mailbox as inbox
    import core.roles as roles
    import core.thresholds as umbrales
    lineas, flags = [], []
    with contextlib.suppress(Exception):  # ROJO-ATRIBUIDO: main avanza y las esperas vuelven
        from worktree import approvals as _aprobaciones
        _aprobaciones.reencolar_espera(gestion)
    with contextlib.suppress(Exception):  # huérfanos se reencolan; CHECK-DESPIERTA-ENCOLADOS: lo encolado por un dev (negado) también despierta
        if any(x[1] == "encolado" for x in reclamar_huerfanos(gestion)) or any(p.get("estado") == "encolado" for p in _leer(gestion)): despertar(gestion)
    try:
        pedidos = _leer(gestion)
    except Exception as exc:
        return [f"cola-gates: sin lectura ({exc})"], []
    lineas.extend(vigil_alarms.alarmas(root, gestion, today))
    vivos = sorted((p for p in pedidos if p.get("estado") in VIVOS),
                   key=_orden)
    if not vivos:
        return ["cola-gates: vacia"], []
    tope = umbrales.leer(gestion).get("gate_tope_s", 900)
    ahora = today.timestamp()
    espera_n = sum(1 for p in vivos if p.get("estado") == "encolado")
    lineas.append(f"cola-gates: {espera_n} en espera, {len(vivos) - espera_n} corriendo")
    for p in vivos:
        que = " ".join(x for x in (p.get("tipo") or "?",
                                   f"PR#{p['pr']}" if p.get("pr") is not None else "",
                                   p.get("ticket") or "", p.get("clase") or "") if x)
        espera = max(0.0, ahora - p.get("encolado_ts", ahora))
        lineas.append("  " + linea_estado(gestion, p))
        mas_lineas, mas_flags = vigil_alarms.cola_aviso(
            root, gestion, p, que, espera, tope, ahora, _marcar_avisado)
        lineas.extend(mas_lineas)
        flags.extend(mas_flags)
    return lineas, flags


def reclamar_huerfanos(gestion: str) -> list:
    """Corriendo con dueno muerto: cosecha el veredicto que el hijo dejó (GATE-COSECHA:
    un gate terminado no se repite) o interrumpido + re-encola una vez. [(id, estado)]."""
    from core.pid import pid_vivo
    muertos, cosechados = [], []
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("estado") != "corriendo" or any(x and pid_vivo(x) for x in (p.get("dueno"), p.get("drenador"))):
                continue
            if (v := _veredicto_hijo(gestion, p)): cosechados.append((dict(p), *v)); continue
            p.update(estado="interrumpido", fin=_ahora_iso(), motivo="worker muerto a mitad de corrida",
                     **_fondo.huerfano(p))  # P0: quién detectó y si el wt seguía
            muertos.append(p.get("id"))
        if muertos: _escribir(gestion, pedidos)
    hechos = [(pid, "interrumpido") for pid in muertos]
    for p, estado, detalle in cosechados:  # fuera del bloqueo: _terminar lo toma
        _terminar(gestion, p["id"], estado, {"detalle": detalle} if detalle else None)
        if p.get("root") and not p.get("cierre-pendiente") and not _aprobaciones.sin_resultados(p, detalle):
            _avisar(p["root"], p, estado, p.get("sha") or "")
        hechos.append((p["id"], estado))
    for pid in muertos:
        if not (original := next((p for p in _leer(gestion) if p.get("id") == pid), None)): continue
        if (nuevo := _reintentar(gestion, original)): hechos.append((nuevo["id"], "encolado"))
        else: _avisar(original.get("root") or "", original, "interrumpido", original.get("sha") or "", original.get("motivo") or "muerto")
    return hechos


_reintentar = _aprobaciones.reintentar  # un reintento por (pr, head, main), agotado sin bucle


def concurrencia() -> int:
    """Suites a la vez: lector único de umbrales, que relee el config cada vez."""
    import core.thresholds as umbrales
    try: return max(1, int(umbrales.gate_concurrencia_efectiva()))
    except (AttributeError, TypeError, ValueError): return max(1, int(umbrales.gate_concurrencia))


def _concurrencia() -> int: return concurrencia()  # nombre interno: la cola y sus tests


# Guard SUITE-UNA-VEZ: la suite completa solo corre dentro de la fila; el hijo pone la
# marca (la reenvía `_correr_en_temporal`) y el drenador único da un gate a la vez.
TURNO_HIJO_ENV = "GATE_COLA_TURNO_HIJO"

# Mensaje que enseña el guard al rechazar la suite manual.
MENSAJE_SUITE_MANUAL = (
    "[suite-completa] la suite completa no se corre a mano: la corre solo el gate "
    "al llamar a `entregar`/`registrar-pr`, una vez por arbol, en `.sesiones/gates.jsonl`.\n"
    "Usa `-k` o módulos afectados; `-p` con patrón ancho cuenta como suite completa; diagnóstico con `gate_cola.encolar`. Sin variable para saltarse el candado."
)


def es_suite_completa(argv, directorio=None) -> bool:
    """True si la invocación no demuestra una selección acotada (fail-closed)."""
    a = list(argv)[1:]
    if "-k" in a or not (any(r in a for r in ("discover", "unit" + "test", "afectados", "py" + "test")) or "py" + "test" in str(argv[0])): return False
    m = [f for _r, _d, fs in os.walk(directorio or os.path.join(str(_paths.SCRIPTS), "tests")) for f in fs if f.startswith("test_") and f.endswith("." + "py")]
    p = "discover" in a and "-p" in a and a.index("-p") + 1 < len(a)
    n = sum(fnmatch.fnmatch(x, a[a.index("-p") + 1]) for x in m) if p else sum(x.endswith("." + "py") or "::" in x or "." in x and "/" not in x for x in a)
    return n * 2 >= len(m) if p else (not n or n * 2 >= len(m))


def reclamar_turno(argv, entorno=None):
    if not es_suite_completa(argv): return None, 0.0
    if (os.environ if entorno is None else entorno).get(TURNO_HIJO_ENV): return "heredado", 0.0
    raise SystemExit(MENSAJE_SUITE_MANUAL)


def reclamar_turno_con_salida(argv):
    try: return reclamar_turno(argv)
    except SystemExit as salida:
        sys.stderr.write(str(salida.code) + "\n"); os._exit(1)  # discovery traga SystemExit


def _avisar(root: str, pedido: dict, estado: str, sha: str,
            causa: str = "") -> str | None:
    """Un aviso por hecho y la vuelta al dev si el gate de entrega salió rojo."""
    if estado == "interrumpido" and _aprobaciones.sin_resultados(pedido, causa):
        return _aprobaciones.alarma_infra_interrumpida(root, pedido, causa)
    if estado != "ok" and pedido.get("tipo") == "entrega" and pedido.get("request_id"):
        try: proyectar_recibo(root, pedido["request_id"], "lanzado")
        except ValueError: pass  # recibo ajeno o ya materializado: no es este gate
    if estado == "rojo-base": return None  # MAIN-ROJO-UNA-REGLA: espera el arreglo; el dueño ya recibió su aviso único
    if pedido.get("tipo") == "merge" and estado != "ok":
        from worktree import approvals as aprobaciones
        try: return aprobaciones.alarma_merge_rojo(
            root, pedido, estado, causa or pedido.get("detalle"))
        except Exception as exc: print(f"aviso: merge {pedido['id']}: {exc}", file=sys.stderr)
    import messaging.mailbox as inbox
    import core.roles as roles
    etiqueta = "[aviso]" if estado == "ok" and pedido.get("tipo") == "merge" else "[encargo]"
    avisado = dict(pedido)
    if estado not in VIVOS: avisado["estado"] = estado  # drenar avisa con la foto de `corriendo`
    avisado["sha"] = sha
    if causa and not (avisado.get("detalle") or avisado.get("motivo")): avisado["detalle"] = causa
    integra = gate_estado.motor_integra(avisado) if pedido.get("tipo") == "entrega" and estado == "ok" else False  # M-2441: una sola consulta, la misma del sufijo
    texto = f"{etiqueta} {linea_estado(root, avisado, integra=integra)}"
    destinos = [pedido.get("quien"), roles.po(root) if pedido.get("tipo") == "merge" else None]
    destinos = list(dict.fromkeys(d for d in destinos if d))
    resultado = None; clave = ruteo.hecho_merge(pedido["pr"], pedido["head"], "ok") if pedido.get("tipo") == "merge" and estado == "ok" and pedido.get("head") else None
    for buzon in destinos:
        try:
            clase = "estado" if pedido.get("tipo") == "merge" and buzon == roles.po(root) else "tecnico" if pedido.get("tipo") == "entrega" and estado == "ok" and not integra else "resultado" if pedido.get("tipo") == "entrega" or estado == "ok" else "tecnico"
            resultado = ruteo.enviar(root, clase, "gate-cola", texto, pm=pedido.get("quien") if clase != "estado" else None, ticket=pedido.get("id"), pr=pedido.get("pr"), **(clave if clase != "estado" and clave else dict(objeto=pedido.get("ticket") or pedido.get("id"), head=pedido.get("sha")))) or resultado
        except Exception as exc:
            print(f"aviso: no se pudo avisar a {buzon} del gate {pedido['id']}: {exc}", file=sys.stderr)
    return resultado


def _ejecutar_entrega(pedido: dict) -> tuple:
    """Previa de la entrega: la selección sobre el commit del dev; verde da recibo, rojo nombra los tests."""
    from gate import runner as dw_gate
    from worktree import base_red, delivery as dw_entrega
    project, sha = pedido["project"], pedido["sha"]
    destino = dw_gate._destino_entrega(pedido["root"], dw_entrega.pedido_vivo(pedido["root"], pedido["request_id"]))  # GATE-PEDIDO-VIVO
    try:
        dw_gate._gate_entrega(project, sha, destino, ticket=pedido.get("ticket"), pr=pedido.get("pr"),
                              gate_base=pedido.get("gate_base"), clase=pedido.get("clase") or "mejora",
                              espera=pedido.get("espera_s", 0.0), sha_dev=sha)
    except dw_gate.TopeExcedido as exc:
        return "tope", str(exc)
    except ValueError as exc:
        if _aprobaciones.sin_resultados(None, str(exc)):
            return "interrumpido", f"{_aprobaciones.SIN_RESULTADOS}: {str(exc).strip()}"
        return base_red.veredicto_rojo(pedido["root"], pedido["request_id"], project, sha, exc)  # ENTREGA-ROJO-DE-BASE
    dw_entrega.completar(pedido["root"], pedido["request_id"], sha)
    return "ok", ""


def continuar_merge(pedido: dict) -> dict:
    """Completa en el worker un merge cuyo regate se encolo (GATE-COLA punto 4).

    Re-resuelve el estado fresco (linea o pedido) y sigue el mismo camino con
    `_pedido`: el regate corre en linea con el turno de la cola, y el cierre +
    aviso ocurren aqui, en el mismo punto. El `.merge.lock` de mergear
    serializa con los merges en vivo (TECNICA-DIRECTA).
    """
    from worktree import close as dw_cierre
    from worktree import merged_pr as pr_mergeada
    from worktree.batch import linea_del_pedido
    from worktree.register import _pedidos_de_pr
    root = pedido["root"]
    origen = pedido.get("origen") or {}
    pedido["base"] = dw_cierre.turno_fila(pedido)  # fuera de .merge.lock: F de adelante
    comun = dict(db_path=pedido["db_path"], candados_ok=pedido.get("candados_ok"),
                 head=pedido.get("head"), merge_auto=pedido.get("merge_auto", False),
                 _pedido=pedido)
    if "linea" in origen:
        pedidos = [i for i in _pedidos_de_pr(root, pedido["pr"])
                   if linea_del_pedido(root, i) == origen["linea"]]
        if not pedidos:
            if ya := pr_mergeada.constancia_pedido(root, pedido): return {"constancia": ya}
            raise ValueError(f"la línea {origen['linea']} ya no tiene pedidos para el PR #{pedido['pr']}; no se mergeó")
        return dw_cierre._mergear_linea(root, origen["linea"], pedidos, pedido["pr"], **comun)
    if "request_id" in origen:
        return dw_cierre.mergear(root, origen["request_id"], origen.get("pr"), **comun)
    raise ValueError("el pedido de merge no trae origen; no se puede completar")


def ejecutar_merge(pedido: dict) -> tuple:
    """Merge encolado: cierra y avisa desde el worker; PR y firmas quedan."""
    from gate import runner as dw_gate
    try:
        res = continuar_merge(pedido)
    except (dw_gate.TopeExcedido, ValueError) as exc:
        detalle = str(exc).strip().splitlines()[0] or "error"
        if _aprobaciones.sin_resultados(None, str(exc)):
            return "interrumpido", f"{_aprobaciones.SIN_RESULTADOS}: {detalle}"  # reintenta antes de avisar
        estado = "tope" if isinstance(exc, dw_gate.TopeExcedido) else "rojo"
        pedido.update(estado=estado, detalle=detalle, _avisado=True)
        _avisar(pedido["root"], pedido, estado, pedido.get("head") or pedido.get("sha") or "", detalle)
    else:
        if isinstance(res, dict) and res.get("cierre-pendiente") and pedido.get("root"): nucleo.cerrar_pendiente_fila(os.path.dirname(pedido["root"]), pedido["id"], res["cierre-pendiente"])
        return "ok", (f"{nucleo.CIERRE_PENDIENTE} {res['cierre-pendiente']['motivo']}" if isinstance(res, dict) and res.get("cierre-pendiente") else res.get("constancia", "") if isinstance(res, dict) else "")
    return estado, detalle


_ejecutar_merge, _despertar = ejecutar_merge, despertar  # candado: tests vecinos usan los nombres viejos


def _ejecutar(pedido: dict) -> tuple:
    """Corre un pedido reclamado; devuelve (estado, detalle). Nunca lanza."""
    from gate import runner as dw_gate
    tipo = pedido.get("tipo")
    try:
        dw_gate.verificar_head(pedido)  # antes de cada fase; el cupo se libera al volver
        if tipo == "entrega":
            return _ejecutar_entrega(pedido)
        if tipo == "merge":
            return ejecutar_merge(pedido)
        return "error", f"tipo de gate desconocido: {tipo!r}"
    except dw_gate.HeadMovido as exc:
        return "reemplazado", str(exc)
    except Exception as exc:
        return "error", str(exc).strip().splitlines()[0] if str(exc).strip() else "error"


# COSTO-RECURSOS Parte 2: la mide el hijo, un pedido por proceso. Sin
# `threading.local` ni flag de instalación: el baseline es del proceso.
_MEDICION: tuple = (None, 0.0)


def _rss_mb(maxrss: float, plataforma: str) -> float:
    """`ru_maxrss` a MB: bytes en Darwin, KB en Linux."""
    return round(maxrss / (1024.0 ** 2 if plataforma == "darwin" else 1024.0), 3)


def _uso_children():
    try: return resource.getrusage(resource.RUSAGE_CHILDREN) if resource else None
    except Exception: return None


def _con_recursos(fila: dict, antes, inicio: float) -> dict:
    """CPU/RSS de los hijos y espera; RSS solo si sube, nunca lanza."""
    try:
        if isinstance(fila, dict) and antes is not None and resource is not None:
            uso = resource.getrusage(resource.RUSAGE_CHILDREN)
            cpu = round(max(uso.ru_utime + uso.ru_stime - antes.ru_utime - antes.ru_stime, 0.0) * 1000, 3)
            dur = fila.get("duracion_s")
            dur_ms = float(dur) * 1000 if isinstance(dur, (int, float)) else (time.monotonic() - inicio) * 1000
            fila.update(cpu_ms=cpu, espera_ms=round(max(dur_ms - cpu, 0.0), 3))
            if uso.ru_maxrss > antes.ru_maxrss: fila["rss_max_mb"] = _rss_mb(uso.ru_maxrss, sys.platform)
    except Exception: pass  # la fila se escribe igual, sin los campos
    return fila


def _instalar_registrador() -> None:
    """El hijo decora el escritor de `gates.jsonl` con su baseline y su gate_id."""
    global _MEDICION
    _MEDICION = _uso_children(), time.monotonic()
    argv = sys.argv
    id_gate = (argv[3] if len(argv) >= 4 and argv[1] == "ejecutar"
               and argv[3].startswith("G-") else None)
    from worktree import origin as origen
    actual = origen._registrar_gate  # CANDADO5-ORDEN: se decora el original, nunca otra capa
    original = getattr(actual, "_original", actual)

    def _escribir_fila(project: str, fila: dict) -> None:
        if id_gate: fila["gate_id"] = id_gate
        _con_recursos(fila, *_MEDICION)
        original(project, fila)
    _escribir_fila._medido, _escribir_fila._original = True, original
    for nombre, modulo in list(sys.modules.items()):
        if getattr(modulo, "_registrar_gate", None) in (actual, original):
            modulo._registrar_gate = _escribir_fila


# FONDO-RECARGA (R2): la foto del import sirve al relevo; el sha del hijo lo
# decide `drenaje_fondo.head_hijo`, sin execv ni recarga a mitad de un gate.
def _head_skill_instalada() -> str | None:
    """HEAD de la skill instalada desde `.git/HEAD`, sin lanzar git."""
    try:
        raiz = Path(str(installation.skill_dir()))
        gitdir = raiz / ".git"
        if gitdir.is_file():  # worktree: "gitdir: <ruta>"
            primero = gitdir.read_text(encoding="utf-8").strip()
            if not primero.startswith("gitdir:"): return None
            gitdir = Path(primero.split(":", 1)[1].strip()); gitdir = gitdir if gitdir.is_absolute() else raiz / gitdir
        head = (gitdir / "HEAD").read_text(encoding="utf-8").strip()
        if head.startswith("ref:"): head = (gitdir / head.split(":", 1)[1].strip()).read_text(encoding="utf-8").strip()
        return head or None
    except Exception: return None


_HEAD_SKILL_IMPORT = _head_skill_instalada()


def _correr_hijo(gestion: str, pedido: dict) -> tuple:
    """Lanza `ejecutar <gestion> <id>` y cosecha (estado, detalle); nunca corre la suite."""
    ruta, motivo, usar = skill_al_dia.instantanea(drenaje_fondo.head_hijo())
    # Por la entrada única: este módulo ejecutado como archivo deja `scripts/gate` en
    # sys.path y no encuentra `core` (incidente 2026-12-01 tras la #977).
    script = str(Path(ruta) / _paths.ruta_vieja("relay").relative_to(_paths.REPO)) if ruta else str(_paths.ruta_vieja("relay"))
    base = os.path.join(_sesiones(gestion), "gate-logs"); os.makedirs(base, exist_ok=True)
    # GATE-STDERR-HIJO: el reintento corre el mismo pedido lógico: el .log se nombra
    # por la raíz de la cadena (reencolado_de o id) y el 2.o stderr se anexa, sin duplicar.
    log = os.path.join(base, f"{(pedido.get('sha') or 'sin-sha')[:12]}-{pedido.get('reencolado_de') or pedido.get('id')}.log")
    with usar, open(log, "a", encoding="utf-8") as err:  # stderr directo al log; la instantánea no se poda mientras corre el hijo
        proc = Popen([sys.executable, script, "gate_cola", "ejecutar", gestion, pedido["id"]],
                                start_new_session=True, cwd=gestion, stderr=err)  # sesión matable sin tocar el drenador; cwd neutro, no el del dev
        rc = proc.wait()
    v = _veredicto_hijo(gestion, pedido) or ("error", f"hijo {proc.pid}: sin veredicto" + (f" [{motivo}]" if motivo else "") + f"; stderr en {os.path.basename(log)}")
    return v if rc >= 0 else (v[0], (v[1] + f" señal {-rc}").strip())  # P0: returncode negativo


def _veredicto_de(fila: dict, inicio_ts: float | None) -> tuple | None:
    """(estado, detalle) de la fila si el veredicto es de ESTA corrida (ts ≥ inicio)."""
    v = fila.get("veredicto")
    try: return (v["estado"], v.get("detalle", "")) if isinstance(v, dict) and float(v.get("ts", 0)) >= (inicio_ts or 0) else None
    except (ValueError, TypeError, KeyError): return None


def _veredicto_hijo(gestion: str, pedido: dict) -> tuple | None:
    """Veredicto que el hijo dejó en ESTA corrida (ts ≥ inicio), o None."""
    return _veredicto_de(next((p for p in _leer(gestion) if p.get("id") == pedido.get("id")), None) or {}, pedido.get("inicio_ts"))


def _ejecutar_hijo(gestion: str, pedido_id: str) -> None:
    """Hijo: pone la marca de la fila, fija `inicio` y corre la suite; deja el veredicto en el pedido."""
    os.environ[TURNO_HIJO_ENV] = "1"  # el hijo es su propio proceso: la marca no se restaura
    ahora = time.time()
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id:
                p.update(dueno=os.getpid(), inicio=_ahora_iso(), inicio_ts=ahora,
                         espera_s=round(ahora - p.get("encolado_ts", ahora), 2))
                pedido = dict(p); break
        else: pedido = None
        _escribir(gestion, pedidos)
    _instalar_registrador()
    estado, detalle = _ejecutar(pedido) if pedido else ("error", "pedido ausente")
    with _bloqueo(gestion):  # el veredicto vive en el pedido (REGISTRO-MINIMO): sin archivo aparte
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id:
                p["veredicto"] = {"estado": estado, "detalle": detalle, "ts": time.time()}
                break
        _escribir(gestion, pedidos)


def _vigia(gestion, intervalo, parar, muestrear=None):  # delega en core.recibos_indice
    import sweep.sweep as barrido  # R3 (M-2281): acción directa; arista en capas.txt
    from core.recibos_indice import vigia
    return vigia(gestion, intervalo, parar, muestrear or barrido.muestrear)


def drenar(gestiones: list[str], *, fondo: bool = True) -> list:
    """Drena en continuo: un hijo por pedido, sin barrera entre pedidos."""
    from gate.drain import esperar, firmas, rechazar, relevar
    if not rechazar(fondo):
        return []
    import core.consumer as consumidor
    import core.thresholds as umbrales
    hechos, vigias = [], []
    for g in gestiones:
        try:
            intervalo = max(0.05, float(umbrales.leer(g).get("vigia_intervalo_s", umbrales.POR_DEFECTO["vigia_intervalo_s"])))
        except (TypeError, ValueError):
            intervalo = umbrales.POR_DEFECTO["vigia_intervalo_s"]
        parar = threading.Event()
        hilo = threading.Thread(target=_vigia, args=(g, intervalo, parar), daemon=True)
        hilo.start()
        vigias.append((parar, hilo, intervalo))
    with contextlib.ExitStack() as pila:
        for parar, hilo, intervalo in vigias:
            pila.callback(hilo.join, intervalo); pila.callback(parar.set)
        candados = pila.enter_context(contextlib.ExitStack())  # RELEVO-DRENADOR: se suelta antes
        def trabajar():
            if any(candados.enter_context(_drenador(g)) is None for g in gestiones):
                return consumidor.NO_CORRI
            n, fallidas, vieja = _concurrencia() + frontera.cupo_carril(), set(), False
            for g in gestiones: reclamar_huerfanos(g)
            with concurrent.futures.ThreadPoolExecutor(max_workers=n) as pool:
                futuros, espera, relee = {}, {}, True  # DRENADOR-SIN-BUCLE-ACTIVO
                rutas = [os.path.join(_sesiones(g), COLA) for g in gestiones]
                while True:
                    if relee or espera["plazo"] >= espera["tope"]:
                        if relee: espera["firmas"], colas = firmas(rutas), {g: _leer(g) for g in gestiones}
                        vieja = vieja or relevar(candados, gestiones)
                    while not vieja and len(futuros) < n:
                        pend = [g for g in gestiones if g not in fallidas and any(p["estado"] == "encolado" for p in colas[g])]
                        if not pend: break
                        g = min(pend, key=lambda x: (any(p["estado"] == "corriendo" for p in colas[x]), gestiones.index(x)))
                        try: pedido = _reclamar(g)
                        except Exception as exc:
                            fallidas.add(g); print(f"aviso: no se pudo drenar la cola de {g}: {exc}", file=sys.stderr)
                            continue
                        if pedido is None: break
                        futuros[pool.submit(_correr_hijo, g, pedido)] = (g, pedido)
                    if not futuros: break
                    evento, listos = esperar(futuros, rutas, espera); relee = evento != "plazo"
                    for futuro in listos:
                        g, pedido = futuros.pop(futuro)
                        try: estado, detalle = futuro.result()
                        except Exception as exc: estado, detalle = "error", str(exc)
                        estado = evidencia.clasificar(estado, pedido)  # MAIN-ROJO-UNA-REGLA
                        final = _terminar(g, pedido["id"], estado,
                                          {"detalle": detalle} if detalle else None)
                        if pedido.get("root") and not (final or {}).get("cierre-pendiente") and not _reintentar(g, final or {}) and not pedido.get("_avisado"):
                            _avisar(pedido["root"], pedido, (final or {}).get("estado", estado), pedido.get("sha") or "", causa=(final or {}).get("detalle", detalle))
                        hechos.append((pedido["id"], (final or {}).get("estado", estado)))
            return hechos
        corrido = consumidor.correr(
            "gate-drenador", _sesiones(gestiones[0]), trabajar,
            relanzar=lambda: despertar(gestiones[0]),
            ruta_candado=_ruta_drenador(gestiones[0]),
            log=os.path.join(_sesiones(gestiones[0]), "gate-drenador.log"),
            soltar=candados.close)
        return hechos if corrido is None else corrido


def avanzar(gestion: str, *, fondo: bool = True) -> list:
    return drenar([gestion], fondo=fondo)


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) == 3 and argv[0] == "ejecutar": _ejecutar_hijo(argv[1], argv[2]); return 0
    if argv[:1] == ["estado"]:
        return gate_estado._cmd_estado(argv[1:])  # solo lectura: no pasa por el fondo
    from gate.drain import es_fondo, rechazar
    if argv[:1] == ["drenar"]:
        import core.projects as proyectos
        for pid, estado in drenar(proyectos.gestiones()):
            print(f"{pid} {estado}")
        return 0
    if len(argv) != 2 or argv[0] != "avanzar":
        print("uso: relay gate_cola estado <gestion> [clave…] | avanzar <gestion> | ejecutar <gestion> <id>", file=sys.stderr)
        return 2
    if not rechazar(es_fondo()):
        return 2
    for pid, estado in avanzar(argv[1]):
        print(f"{pid} {estado}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
