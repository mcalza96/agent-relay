"""Cola visible de gates: encolar sin bloquear y lanzar el drenador único.
`entregar`/`mergear` encolan en `<gestion>/.sesiones/gate-cola.jsonl`; cada pedido corre en su
hijo (`gate_concurrencia`): merge primero, sobre la fusión F; entrega sobre el commit del dev.

PY-CUT-R1A: el hijo es nativo (`relay gate_cola ejecutar`): `_ejecutar_hijo` lo
lanza y este módulo conserva el carril R2 (encolar/despertar/actualizar/_leer)
más las funciones del worker que el hijo heredado aún usa.
"""
from __future__ import annotations

import subprocess
from core.records import GATE_VIVOS as VIVOS, gate_leer as _leer, gate_orden as _orden  # CORTE-CAPAS-BOARD: capa 0
import contextlib
import fcntl
import core.config as _g
from gate import gate_status as gate_estado
from worktree import state as nucleo
from core import rust_puente
import json
_despertar = None  # se fija tras definir `despertar` (candado: tests vecinos)
from subprocess import Popen
import os
import signal
import sys
import time
from datetime import datetime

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
        # RUST-25 + RUST-93B2-HUBS-OPS B2: the guarded door re-verifies
        # `_commit` for `sin_entrega → en_gate` (native, no hub import).
        from core.receipt_contract import transicionar as _transicionar
        _transicionar({"id": carga["request_id"], "inbox": carga["root"],
                       "a": "en_gate", "commit": sha, "datos": {}})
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


def actualizar(gestion, fn):
    """Muta la cola: bloquea, lee, aplica fn(pedidos), escribe y despierta si cambió."""
    with _bloqueo(gestion):
        cambiadas = fn(pedidos := _leer(gestion))
        if cambiadas: _escribir(gestion, pedidos)
    if cambiadas: despertar(gestion)
    return cambiadas


linea_estado = gate_estado.linea_estado  # GATE-ESTADO-UNA-LINEA: el formateador vive en dw.gate_estado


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
    """Hijo heredado: el worker nativo (`relay gate_cola ejecutar`) ocupa su
    lugar; esta envoltura lo lanza para que los llamadores antiguos del
    `ejecutar` Python sigan funcionando."""
    binario = rust_puente._binario()
    if binario is None:
        raise ValueError("sin binario relay: no se puede ejecutar el pedido")
    os.execv(str(binario), [str(binario), "gate_cola", "ejecutar", gestion, pedido_id])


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
