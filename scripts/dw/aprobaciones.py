"""Registro único de firmas que autorizan integrar un head exacto."""
from __future__ import annotations

from datetime import datetime, timezone
import contextlib
import io
import json
import os
from pathlib import Path
import re
import tomllib

_SHA = re.compile(r"^[0-9a-f]{40}$")
_FIRMAS = {"po": "PO", "tecnica": "claude"}


def politica(project: str, ui: bool = True) -> list[str]:
    """La única regla de firmas: con UI las de `merge_autoriza`, sin UI `tecnica`.

    `ui` es un dato del PR (su preview real registrado), no un nombre de
    archivo. Sin dato se asume UI (fail closed: se exigen todas).
    """
    path = Path(project) / ".scrum.toml"
    config = tomllib.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
    clave = "merge_autoriza" if ui else "merge_autoriza_sin_ui"
    firmas = config.get(clave, ["po"] if ui else ["tecnica"])
    if (not isinstance(firmas, list) or not firmas or
            any(not isinstance(f, str) or f not in _FIRMAS for f in firmas) or
            len(set(firmas)) != len(firmas)):
        raise ValueError(f'.scrum.toml: {clave} debe ser una lista no vacía de "po" y/o "tecnica"')
    return firmas


def _ui_de_pr(root: str, pr: int) -> bool | None:
    """¿Tiene UI este PR? None si no hay entrega registrada que lo diga.

    Solo `--sin-preview` (clave `preview` presente y vacía) declara un cambio
    sin UI. Un preview real (PID/puerto) y la clave `preview` AUSENTE son UI:
    el estado previo al registro del preview exige po y tecnica (fail closed).
    """
    from .nucleo import receipt
    from .registro import _pedidos_de_pr
    encontrado = False
    for pedido in _pedidos_de_pr(root, pr):
        ruta = receipt(root, pedido)
        if not ruta.is_file():
            continue
        try:
            datos = json.loads(ruta.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if datos.get("pr") != pr:
            continue
        encontrado = True
        if "preview" not in datos or datos["preview"]:
            return True
    return False if encontrado else None


def _identidad() -> str:
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    for firma, identidad in _FIRMAS.items():
        if buzon == identidad:
            return firma
    raise ValueError("sin identidad válida en AGENT_RELAY_BUZON (PO o claude)")


def _cumple(project: str, root: str, pr: int, sha: str, ui: bool) -> bool:
    """¿Están todas las firmas exigidas? Sin efectos ni salida."""
    with contextlib.redirect_stdout(io.StringIO()):
        try:
            exigir(project, root, pr, sha, ui=ui)
        except ValueError:
            return False
    return True


def _aviso_merge_fallido(root: str, pr: int, sha: str, error: BaseException) -> str:
    """El merge automático falló: avisa a PO y claude sin borrar la firma."""
    import inbox
    detalle = str(error).strip().splitlines()
    detalle = detalle[0] if detalle else "falló sin detalle"
    texto = (f"[bloqueo] falló el merge automático del PR #{pr} sobre {sha[:12]} "
             f"tras la última firma: {detalle}. La firma quedó registrada; "
             "el merge no se completó y requiere intervención.")
    for buzon in ("PO", "claude"):
        try:
            inbox.send(root, buzon, "mergear", texto)
        except Exception:
            pass
    return texto


def aprobar(root: str, pr: int, sha: str, nota: str | None = None) -> dict:
    if not isinstance(pr, int) or pr < 1:
        raise ValueError("--pr debe ser entero positivo")
    if not _SHA.fullmatch(sha):
        raise ValueError("--sha debe ser un SHA completo de 40 caracteres hexadecimales")
    por = _identidad()
    import harness as puerto
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    firma = puerto.sesion_registrada(root, buzon)
    import inbox
    from gestion import raiz_gestion
    proyectos = {e["project"] for e in inbox.launch_records(root) if e.get("project")}
    if len(proyectos) != 1:
        raise ValueError(f"aprobar: el buzón no apunta a un único proyecto ({len(proyectos)})")
    project = proyectos.pop()
    ui = _ui_de_pr(root, pr) is not False
    if por not in politica(project, ui=ui):
        raise ValueError(f"firma {por} no exigida por la política de este PR")
    path = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    fila = {"pr": pr, "sha": sha, "por": por,
            "fecha": datetime.now(timezone.utc).isoformat(timespec="seconds")}
    if firma is not None:
        fila["harness"] = firma[0]
        fila["sesion"] = firma[1]
    if nota:
        fila["nota"] = nota
    with path.open("a", encoding="utf-8") as archivo:
        archivo.write(json.dumps(fila, ensure_ascii=False) + "\n")
    # Una firma mergea si la PR ya cumple la política, aunque la complete
    # una herencia por patch-id anterior a esta firma. La guarda de entrega
    # `delivered` impide re-mergear una PR cerrada.
    if _cumple(project, root, pr, sha, ui):
        from .registro import _pedidos_de_pr
        if _pedidos_de_pr(root, pr):
            from . import cierre
            # `db_path` no se lee en `_idle` (el runtime lo resuelve el adapter);
            # el CLI ya lo pasa en el camino manual, aquí basta con el entorno.
            db = os.environ.get("OPENCODE_DB", "")
            try:
                cierre.mergear(root, None, pr, db, head=sha, merge_auto=True)
                fila["merge_auto"] = {"estado": "mergeado"}
            except Exception as exc:
                fila["merge_auto"] = {"estado": "bloqueo",
                                      "aviso": _aviso_merge_fallido(root, pr, sha, exc)}
    return fila


def _sesion_firma(root: str) -> tuple | None:
    """(buzon, harness, sesion) que firma este proceso, verificados.

    Pregunta la sesión al puerto y la coteja con el registro único; falla
    cerrado donde el registro conoce al buzón. Sin registro para el buzón
    no hay nada que verificar: devuelve None (legado).
    """
    import harness as puerto
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    verificada = puerto.sesion_registrada(root, buzon)
    if verificada is None:
        return None
    return (buzon, verificada[0], verificada[1])


def _registrar_candados_ok(root: str, request_id: str, motivo: str | None) -> tuple | None:
    """Deja el motivo de --candados-ok en el recibo antes del merge (CANDADOS-GATE).

    Exige la misma sesión verificada que la firma y la guarda junto al
    motivo; sin motivo no hace nada.
    """
    import inbox
    from .nucleo import receipt
    motivo = (motivo or "").strip()
    if not motivo:
        return None
    firma = _sesion_firma(root)
    with inbox.launch_lock(root):
        path = receipt(root, request_id)
        data = json.loads(path.read_text())
        data["candados_ok"] = motivo
        if firma is not None:
            data["candados_ok_firma"] = {"buzon": firma[0], "harness": firma[1],
                                         "sesion": firma[2]}
        inbox.write_request(str(path), data)
    return firma


def _patch_id(project: str, sha: str) -> str | None:
    """`git diff <merge-base(origin/main, sha)> sha | git patch-id --stable`.

    None si no hay repo, no existe `origin/main` o el SHA no es consultable: en
    ese caso no hay equivalencia que reclamar y `exigir` sigue como siempre.
    """
    if not (Path(project) / ".git").exists() or not _SHA.fullmatch(sha):
        return None
    import subprocess
    from .nucleo import git
    try:
        base = git(project, "merge-base", "origin/main", sha)
        diff = git(project, "diff", base, sha)
    except (ValueError, OSError):
        return None
    if not diff:
        return None
    try:
        resultado = subprocess.run(["git", "patch-id", "--stable"], input=diff,
                                   capture_output=True, text=True)
    except OSError:
        return None
    if resultado.returncode or not resultado.stdout.strip():
        return None
    return resultado.stdout.split()[0]


def exigir(project: str, root: str, pr: int, sha: str, ui: bool | None = None) -> list[dict]:
    if ui is None:
        ui = _ui_de_pr(root, pr) is not False
    requeridas = set(politica(project, ui=ui))
    from gestion import raiz_gestion
    ruta = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    filas = []
    if ruta.is_file():
        for linea in ruta.read_text(encoding="utf-8").splitlines():
            try:
                fila = json.loads(linea)
            except json.JSONDecodeError:
                continue
            if fila.get("pr") == pr and fila.get("por") in requeridas:
                filas.append(fila)

    exactas = {f["por"]: dict(f) for f in filas if f.get("sha") == sha}
    usadas = list(exactas.values())
    heredadas = []
    pendientes_por_rol = sorted(requeridas - set(exactas))

    # Un delta idéntico contra el merge-base es la MISMA aprobación, aunque la
    # sincronización haya cambiado el head. Solo cubre el rol firmado (po no
    # cubre técnica ni al revés) y no escribe filas nuevas: se recalcula de git.
    if pendientes_por_rol:
        propio = _patch_id(project, sha)
        if propio is not None:
            for rol in pendientes_por_rol:
                for fila in filas:
                    origen = fila.get("sha")
                    if fila.get("por") != rol or origen == sha or not _SHA.fullmatch(origen or ""):
                        continue
                    if _patch_id(project, origen) == propio:
                        usada = dict(fila)
                        usada["heredada"] = f"heredada de {origen[:12]} (patch-id igual)"
                        usadas.append(usada)
                        heredadas.append(usada)
                        break

    pendientes = sorted(requeridas - {f["por"] for f in usadas})
    if pendientes:
        detalle = ""
        if heredadas:
            detalle = "; " + "; ".join(sorted({h["heredada"] for h in heredadas}))
        raise ValueError(f"faltan aprobaciones {', '.join(pendientes)} para PR #{pr} sobre HEAD {sha}; "
                         f"registra con: dev_worktree.py aprobar {root} --pr {pr} --sha {sha}{detalle}")
    if heredadas:
        print("; ".join(sorted({h["heredada"] for h in heredadas})))
    return usadas
