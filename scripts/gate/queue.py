"""Cola visible de gates: encolar sin bloquear y lanzar el drenador único.
`entregar`/`mergear` encolan en `<gestion>/.sesiones/gate-cola.jsonl`; cada pedido corre en su
hijo (`gate_concurrencia`): merge primero, sobre la fusión F; entrega sobre el commit del dev.
"""
from __future__ import annotations

import subprocess, core.paths as _paths
from core.records import GATE_VIVOS as VIVOS, gate_leer as _leer, gate_orden as _orden  # CORTE-CAPAS-BOARD: capa 0
import contextlib
import fcntl
import core.config as _g
from worktree import evidence as evidencia
from gate import gate_status as gate_estado
from worktree import state as nucleo
from messaging.store import proyectar_recibo
from core import rust_puente
import json
import messaging.routing as ruteo  # R3 (M-2281): acción directa; arista en capas.txt
from gate.queue_exec import (  # M-6513: ejecución y avisos viven en queue_exec
    _avisar,
    _ejecutar,
    _ejecutar_entrega,
    _ejecutar_merge,
    continuar_merge,
    ejecutar_merge,
)
_despertar = None  # se fija tras definir `despertar` (candado: tests vecinos)
from subprocess import Popen
from core import sweep_primitives as _fondo  # CORTE-CAPAS-FONDO R3: huerfano() es primitiva baja
from worktree import approvals as _aprobaciones  # reintentos y avisos de infra (única política)
import os
import signal
import sys
import time
from datetime import datetime
# CORTE-CAPAS-MAILBOX R3: sin service locator; `seccion_check` se llama directo desde el buzón.

try:
    import resource
except ImportError:  # pragma: no cover - sin resource no hay CPU/RSS
    resource = None  # type: ignore[assignment]

COLA = "gate-cola.jsonl"
BLOQUEO = "gate-cola.lock"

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


def encolar(project: str, *, sha: str, tipo: str, ticket: str | None = None,
            pr: int | None = None, clase: str = "mejora",
            quien: str | None = None, etapa: str | None = None,
            gate_base: str | None = None, **carga) -> dict:
    """Encola y vuelve; la decisión (dedup, reemplazo, seq) vive en el binario (`cola.enqueue`)."""
    if carga.get("root"): abs_root = _g.buzon(carga["root"]); carga["root"] = carga["root"] if os.path.isabs(carga["root"]) else abs_root
    if tipo not in TIPOS:
        raise ValueError(f"tipo de gate desconocido: {tipo!r}")
    gest = _g.raiz_gestion(project); nombre = os.path.basename(os.path.abspath(project))
    ahora_ts, ahora_iso = time.time(), _ahora_iso()
    nuevo = {"proyecto": project, "nombre": nombre, "sha": sha, "tipo": tipo,
             "head": carga.get("head"), "pr": pr, "ticket": ticket,
             "clase": clase, "quien": quien, "etapa": etapa,
             "ahora_ts": ahora_ts, "ahora_iso": ahora_iso,
             "extra": {"encolado": ahora_iso, "gate_base": gate_base, **carga}}
    salida = rust_puente.llamar("gate_cola", {"op": "cola.enqueue", "gestion": gest,
                                              "nuevo": nuevo, "ahora_iso": ahora_iso})
    if "error" in salida:
        raise ValueError(salida.get("mensaje") or salida)
    _matar(salida.get("dueno_reemplazado"))
    pedido = salida["fila"]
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


def despertar(gestion: str, popen=None) -> None:
    """GATE-PASO: one native step (`relay gate_cola paso`), detached; no drainer waits."""
    binario = rust_puente._binario()
    if binario is None:
        return
    ses = _sesiones(gestion)
    with open(os.path.join(ses, "gate-paso.log"), "a", encoding="utf-8") as log:
        (popen or Popen)([str(binario), "gate_cola", "paso", gestion], cwd=ses,
                         stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)


if _despertar is None:
    def _despertar(gestion: str, *a, **k) -> None:  # candado: tests vecinos; delega dinámico para que el mock de `despertar` aplique
        despertar(gestion, *a, **k)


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


def actualizar(gestion, fn):
    """Muta la cola: bloquea, lee, aplica fn(pedidos), escribe y despierta si cambió."""
    with _bloqueo(gestion):
        cambiadas = fn(pedidos := _leer(gestion))
        if cambiadas: _escribir(gestion, pedidos)
    if cambiadas: despertar(gestion)
    return cambiadas


linea_estado = gate_estado.linea_estado  # GATE-ESTADO-UNA-LINEA: el formateador vive en dw.gate_estado


def seccion_check(root: str, gestion: str, today: datetime) -> tuple[list[str], list[str]]:
    """Queue status for `check`: who waits. RUST-32: polling alarms are gone;
    timeout escalation is an obligation drained by `relay avisos pasar`."""
    import messaging.mailbox as inbox
    import core.roles as roles
    import core.thresholds as umbrales
    lineas, flags = [], []
    with contextlib.suppress(Exception):  # ROJO-ATRIBUIDO: main avanza y las esperas vuelven
        from core import rust_puente  # EVENTOS-T1c: la regla vive en relay-gate::cola_reintento
        rust_puente.llamar("motor", {"op": "cola.reencolar_espera", "gestion": gestion})
    with contextlib.suppress(Exception):  # huérfanos se reencolan; CHECK-DESPIERTA-ENCOLADOS: lo encolado por un dev (negado) también despierta
        if any(x[1] == "encolado" for x in reclamar_huerfanos(gestion)) or any(p.get("estado") == "encolado" for p in _leer(gestion)): despertar(gestion)
    try:
        pedidos = _leer(gestion)
    except Exception as exc:
        return [f"cola-gates: sin lectura ({exc})"], []
    vivos = sorted((p for p in pedidos if p.get("estado") in VIVOS),
                   key=_orden)
    if not vivos:
        return ["cola-gates: vacia"], []
    espera_n = sum(1 for p in vivos if p.get("estado") == "encolado")
    lineas.append(f"cola-gates: {espera_n} en espera, {len(vivos) - espera_n} corriendo")
    for p in vivos:
        lineas.append("  " + linea_estado(gestion, p))
    return lineas, flags


def reclamar_huerfanos(gestion: str) -> list:
    """El veredicto registrado manda: el libro levanta al interrumpido (GATE-COSECHA);
    corriendo con dueno muerto: veredicto del hijo o interrumpido + re-encola una vez."""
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
    hechos = [(pid, estado) for pid, estado in (rust_puente.llamar("gate_cola", {"op": "cola.cosechar", "gestion": gestion}).get("cosechados") or [])]
    for p, estado, detalle in cosechados:  # fuera del bloqueo: _terminar lo toma
        _terminar(gestion, p["id"], estado, {"detalle": detalle} if detalle else None)
        if p.get("root") and not p.get("cierre-pendiente") and not _aprobaciones.sin_resultados(p, detalle):
            _avisar(p["root"], p, estado, p.get("sha") or "")
        hechos.append((p["id"], estado))
    for pid in muertos:
        if not (original := next((p for p in _leer(gestion) if p.get("id") == pid and p.get("estado") == "interrumpido"), None)): continue
        if (nuevo := _reintentar(gestion, original)): hechos.append((nuevo["id"], "encolado"))
        else: _avisar(original.get("root") or "", original, "interrumpido", original.get("sha") or "", original.get("motivo") or "muerto")
    return hechos


_reintentar = _aprobaciones.reintentar  # un reintento por (pr, head, main), agotado sin bucle


# Guard SUITE-UNA-VEZ: la suite completa solo corre dentro de la fila; el hijo pone la
# marca (la reenvía `_correr_en_temporal`) y el drenador único da un gate a la vez.
TURNO_HIJO_ENV = "GATE_COLA_TURNO_HIJO"

MENSAJE_SUITE_MANUAL = (
    "[suite-completa] la suite completa no se corre a mano: la corre solo el gate "
    "al llamar a `entregar`/`registrar-pr`, una vez por arbol, en `.sesiones/gates.jsonl`.\n"
    "Usa `-k` o módulos afectados; `-p` con patrón ancho cuenta como suite completa; diagnóstico con `gate_cola.encolar`. Sin variable para saltarse el candado."
)


def es_suite_completa(argv, directorio=None) -> bool:
    """True si la invocación no demuestra una selección acotada (fail-closed)."""
    m = [f for _r, _d, fs in os.walk(directorio or os.path.join(str(_paths.SCRIPTS), "tests")) for f in fs if f.startswith("test_") and f.endswith("." + "py")]
    return bool(rust_puente.llamar("gate_cola", {"op": "suite.is_complete", "argv": list(argv),
                                                  "comando": str(list(argv)[0] if argv else ""),
                                                  "inventario": m})["completa"])


def reclamar_turno(argv, entorno=None):
    if not es_suite_completa(argv): return None, 0.0
    marca = TURNO_HIJO_ENV in (os.environ if entorno is None else entorno)
    m = [f for _r, _d, fs in os.walk(os.path.join(str(_paths.SCRIPTS), "tests")) for f in fs if f.startswith("test_") and f.endswith("." + "py")]
    turno = rust_puente.llamar("gate_cola", {"op": "suite.claim_turn", "argv": list(argv),
                                              "comando": str(list(argv)[0] if argv else ""),
                                              "inventario": m, "marca": bool(marca)})["turno"]
    if turno is None: return None, 0.0
    if turno == "heredado": return "heredado", 0.0
    raise SystemExit(MENSAJE_SUITE_MANUAL)


def reclamar_turno_con_salida(argv):
    try: return reclamar_turno(argv)
    except SystemExit as salida:
        sys.stderr.write(str(salida.code) + "\n"); os._exit(1)  # discovery traga SystemExit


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


def _veredicto_de(fila: dict, inicio_ts: float | None) -> tuple | None:
    """(estado, detalle) de la fila si el veredicto es de ESTA corrida (ts ≥ inicio)."""
    salida = rust_puente.llamar("gate_cola", {"op": "cola.verdict_of", "fila": fila,
                                               "inicio_ts": inicio_ts or 0.0})
    if salida.get("none"): return None
    return salida["estado"], salida.get("detalle", "")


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
    rust_puente.llamar("gate_cola", {"op": "cola.record_verdict", "gestion": gestion, "id": pedido_id,  # REGISTRO-MINIMO
                                     "estado": estado, "detalle": detalle or "", "ts": time.time()})
    if pedido:  # GATE-PASO: the child closes its own row (was the drainer's) and moves the queue
        final = _terminar(gestion, pedido_id, evidencia.clasificar(estado, pedido), {"detalle": detalle} if detalle else None) or {}
        if pedido.get("root") and not final.get("cierre-pendiente") and not _reintentar(gestion, final) and not pedido.get("_avisado"):
            _avisar(pedido["root"], pedido, final.get("estado", estado), pedido.get("sha") or "", causa=final.get("detalle", detalle))
    despertar(gestion)


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) == 3 and argv[0] == "ejecutar": _ejecutar_hijo(argv[1], argv[2]); return 0
    if argv[:1] == ["estado"]:
        return gate_estado._cmd_estado(argv[1:])  # solo lectura: no pasa por el fondo
    if argv[:1] == ["drenar"]:  # GATE-PASO: kept as a name; one native step per gestion
        import core.projects as proyectos
        for g in proyectos.gestiones(): despertar(g)
        return 0
    print("uso: relay gate_cola estado <gestion> [clave…] | drenar | ejecutar <gestion> <id>", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
