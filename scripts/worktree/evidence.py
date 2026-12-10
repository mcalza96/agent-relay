"""MAIN-EVIDENCIA · ¿todo commit de origin/main entró con una completa verde sobre su árbol? (RUST-42, puente).

Misma API que antes; cada decisión pura llama al binario
(`relay gate_cola --payload-json`, op `evidencia.*`). El libro, el git y los
avisos se quedan aquí: son lectura y mecánica del llamador, no decisión.
"""
from __future__ import annotations

from core import main as refmain
import os

from core import rust_puente
from gate import runner as gate; from worktree import state as nucleo

# Motivos de infraestructura: nunca son un rojo real. `sin-conteo` ya no se escribe,
# pero las filas históricas se leen.
INFRA = ("sin-conteo", "sin-resultados", "error", "tope", "conteo-ambiguo")
AVISADO = "main-rojo-avisado"  # una línea: el SHA de main ya avisado al dueño


def _verdes(filas: list) -> list:
    """Veredicto vigente por fila con el juez único (ya nativo): el pliegue no re-juzga."""
    return [bool(gate.verde(f)) for f in filas]


def rojo_real(fila: dict) -> bool:
    """Rojo real sobre el resultado único: conteo del JUnit y fallos nombrados."""
    return bool(rust_puente.llamar("gate_cola", {"op": "evidencia.real_red", "fila": fila})["roja"])


def verde_vigente(filas: list, arbol: str, nivel: str = "seleccion") -> dict | None:
    """La fila verde vigente del árbol (el último veredicto real es verde) o None;
    un verde de selección no vale para `completa`."""
    return rust_puente.llamar("gate_cola", {"op": "evidencia.current_green", "filas": filas,
                                            "verdes": _verdes(filas), "arbol": arbol,
                                            "nivel": nivel})["fila"]


def evidencia_verde(project: str, arbol: str, nivel: str = "seleccion") -> dict | None:
    """Fila verde vigente del árbol en el libro, o None. Reemplaza al antiguo `veredicto.vigente`."""
    return verde_vigente(gate._filas_gate(project), arbol, nivel)


def fallos_en(project: str, arbol: str) -> list:
    """Tests que fallan en `arbol` según el libro; [] si tiene verde vigente o no hay rojo real."""
    filas = gate._filas_gate(project)
    return list(rust_puente.llamar("gate_cola", {"op": "evidencia.failures_in", "filas": filas,
                                                 "verdes": _verdes(filas), "arbol": arbol})["fallos"])


def fallos_de_main(project: str) -> list:
    """MAIN-ROJO-UNA-REGLA: los tests rojos de main; [] si su árbol tiene evidencia (o no hay dato)."""
    try:
        return fallos_en(project, nucleo.git(project, "rev-parse", f"{gate.MAIN}^{{tree}}"))
    except (ValueError, OSError):
        return []


def clasificar(estado: str, pedido: dict) -> str:
    """`rojo` pasa a `rojo-base` si todos los fallos de la fila de la PR ya fallan en main:
    la PR espera el arreglo, sin rebote, y se avisa al dueño una vez por SHA de main."""
    try:
        if estado != "rojo" or not pedido.get("project"):
            return estado
        project = pedido["project"]
        shas = {pedido.get("sha"), pedido.get("head")} - {None}
        fila = next((f for f in reversed(gate._filas_gate(project))
                     if rojo_real(f) and (f.get("sha") in shas or f.get("sha_dev") in shas)), None)
        en_main = sorted(set(fallos_de_main(project)))
        salida = rust_puente.llamar("gate_cola", {"op": "evidencia.classify", "estado": estado,
                                                  "fila": fila, "fallos_main": en_main})
        if salida.get("base_roja"):
            if salida.get("avisar_dueno"):
                _avisar_dueno(project, en_main)
            return "rojo-base"
        return estado
    except Exception:
        return estado


def _avisar_dueno(project: str, fallos: list) -> None:
    """Un solo aviso a urgencias por SHA de main sin evidencia en rojo (best-effort)."""
    import core.config as gestion
    sha = nucleo.git(project, "rev-parse", gate.MAIN)
    marca = os.path.join(gestion.raiz_gestion(project), ".sesiones", AVISADO)
    try:
        if os.path.exists(marca):
            with open(marca, encoding="utf-8") as f:
                if f.read().strip() == sha:
                    return
        raiz = gestion.inbox_root(project)
        respuesta = rust_puente.llamar("motor", {"op": "worktree.buzones", "base": raiz})
        buzones = respuesta.get("buzones") or {}
        if respuesta.get("error"):
            raise ValueError(respuesta["error"])
        destino = buzones.get("urgencias") or buzones.get("po")
        raise ValueError(
            "BLOQUEADOR RUST-93B2-HUBS: `ruteo.enviar` no tiene op de puente "
            "(`relay-avisos::envio::enviar` existe en Rust pero `relay notice` no lo expone; "
            "haría falta una op nueva que replique `routing.enviar` —destinos, dedup, "
            "`inbox send`—; NO reimplementarlo en Python): no se puede avisar "
            f"[encargo] main-rojo a {destino} (clase=resultado, remitente=main-rojo, "
            f"head={sha[:12]}, fallos={'; '.join(fallos[:8])})")
        with open(marca, "w", encoding="utf-8") as f:
            f.write(sha + "\n")
    except Exception:
        return


def sin_evidencia(project: str, filas: list, ref: str = refmain.REMOTO, desde: str | None = None) -> list:
    """[(sha, árbol, asunto)] de los commits de `ref` sin completa verde sobre su árbol."""
    orden = ["log", "--first-parent", "--format=%H\t%T\t%s", ref]
    if desde:
        # una fecha sola toma la hora actual: «2026-11-28» pasaría a ser «desde ahora»
        orden.insert(2, "--since=" + (desde + " 00:00" if len(desde) == 10 else desde))
    salida = nucleo.git(project, *orden)
    commits = [l.split("\t", 2) for l in salida.splitlines() if l]
    verdes = _verdes(filas)
    faltan = []
    for sha, arbol, asunto in commits:
        tiene = rust_puente.llamar("gate_cola", {"op": "evidencia.has_evidence", "filas": filas,
                                                 "verdes": verdes, "arbol": arbol})["tiene"]
        if not tiene:
            faltan.append((sha, arbol, asunto))
    return faltan


def main(argv: list[str], project: str = ".", ref: str = refmain.REMOTO) -> int:
    desde = argv[argv.index("--desde") + 1] if "--desde" in argv else None
    faltan = sin_evidencia(project, gate._filas_gate(project), ref=ref, desde=desde)
    for sha, arbol, asunto in faltan:
        print(f"{sha[:8]} {arbol[:8]} {asunto}")
    print(f"{len(faltan)} commits sin evidencia")
    return 1 if faltan else 0
