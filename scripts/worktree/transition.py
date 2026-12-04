#!/usr/bin/env python3
"""Puente a `relay pedido transicionar`: el registro es el único escritor.

Mantiene la firma pública de RUST-21B. Los recibos los proyecta `relay-log`
(escritura atómica y evento `recibo.escrito`); sin binario utilizable falla
con error explícito: Python NUNCA escribe un recibo. Un `transicionar` toma
`launch_lock` UNA vez, relee el recibo, valida `de → a` contra `TABLA`, aplica
los datos y suelta el candado. Todo lo largo (gate, push, `gh`, retiro de
worktrees) corre afuera, así que el candado nunca se anida y ningún otro
módulo escribe recibos ni asigna `status`.

`integrado` y `registrado` del ticket son fases del recibo `delivered`: las
marcan `linea_integrada` y `pr` (ESTADO-PEDIDO deriva la fila del tablero desde
ahí). Ponerlos en `status` cambiaría lo que leen los comandos actuales, así que
la tabla usa los valores que el recibo realmente lleva.

Candados en `scripts/tests/test_transicion_unica.py`.
"""
from __future__ import annotations

import contextlib
import fcntl
import json
import os
import threading

from worktree.state import LANZAR_DIR, receipt

_lock_hilo = threading.local()

_SUFIJOS = (".json.discarded", ".json.blocked", ".json.claim", ".json", ".delivery")


def _escribir(path, vigente: dict, *, root=None, id=None) -> dict:
    """Punto único de escritura: delega en Rust y devuelve la proyección.

    Los recibos de la cola NO tienen respaldo Python: sin binario utilizable
    `rust_puente.llamar` falla con error explícito (RUST-22 R3). El escritor
    JSON común sigue vigente solo para entradas que no son recibos (líneas,
    cursores): no hay segundo escritor del estado del pedido.
    """
    from core import rust_puente  # perezoso: no abre una arista nueva de capa (R7)

    texto = str(path)
    marca = os.sep + LANZAR_DIR + os.sep
    if marca not in texto:
        import messaging.mailbox as inbox  # perezoso: inbox importa este módulo
        inbox.write_request(texto, vigente)
        return vigente
    if root is None or id is None:
        root, nombre = texto.split(marca, 1)
        id = nombre.split(".json")[0].split(".delivery")[0]
    carga = {k: v for k, v in vigente.items() if not k.startswith("_")}
    carga["_sufijo"] = next((s for s in _SUFIJOS if texto.endswith(s)), "")
    carga["_ruta"] = texto  # el recibo que eligió Python: la firma no cambia
    cuerpo = {
        "id": id, "datos": carga, "inbox": root,
        "actor": vigente.get("por") or vigente.get("actor") or "relay-py",
        "origen": "worktree.transition",
    }
    try:
        rust_puente.llamar("pedido transicionar", cuerpo)
    except RuntimeError as exc:
        raise ValueError(f"la proyección de {id} falló: {exc}") from exc
    return vigente


@contextlib.contextmanager
def launch_lock_unico(root: str):
    """El candado de lanzamientos; falla al instante si el hilo ya lo tiene.

    `flock` no es reentrante: tomarlo dos veces en el mismo hilo colgaba al
    proceso (INTEGRAR-SIN-AUTOBLOQUEO). Otros procesos siguen esperando.
    """
    if getattr(_lock_hilo, "activo", False):
        raise ValueError("launch_lock ya tomado en este hilo: no es anidable")
    from worktree.state import lanzar_modulo
    _candado_path = lanzar_modulo()._candado_path  # único punto que arma la ruta de la cola
    os.makedirs(os.path.dirname(_candado_path(root)), exist_ok=True)
    with open(_candado_path(root), "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        _lock_hilo.activo = True
        try:
            yield
        finally:
            _lock_hilo.activo = False


# de -> {a: condición}. `None` es el pedido sin recibo (MOTOR-RECIBO-UNICO:
# ahora nace aquí `encolado`; `delivered` sigue por si llega una entrega sin
# pasar por la cola). `None` como `a` es "solo datos": no cambia el estado.
TABLA = {
    None: {"encolado": None, "delivered": None, "descartado": None,
           "closed": "sin_merge"},
    "encolado": {"bloqueado": None, "lanzado": None, "descartado": None,
                 "sin_entrega": None, "superseded": None},
    "bloqueado": {"encolado": None, "descartado": None, "sin_entrega": None,
                  "superseded": None},
    "lanzado": {"en_gate": None, "delivered": None, "sin_entrega": None,
                "descartado": None, "superseded": None},
    "en_gate": {"lanzado": None, "delivered": None, "descartado": None,
                "sin_entrega": None},
    "delivered": {"delivered": None, "verified": None, "superseded": None,
                  "descartado": None, "closed": "sin_merge"},
    "verified": {"verified": None, "closed": "retiro", "descartado": None},
    "superseded": {"descartado": None, "closed": "sin_merge"},
    "sin_entrega": {"superseded": None, "en_gate": "commit_worktree"},
    "closed": {},
    "descartado": {},
}

_TERMINALES = ("closed", "descartado")


def _validar(de: str | None, a: str | None, vigente: dict, datos: dict,
             *, commit: str | None = None) -> None:
    if "status" in datos:
        raise ValueError("transicionar: el estado se pasa en `a`, no en los datos")
    if a is None:
        if de is None:
            raise ValueError("falta una entrega con commit")
        if de not in TABLA or de in _TERMINALES:
            raise ValueError(f"el recibo está en «{de}»: solo se actualizan recibos abiertos")
        return
    condicion = TABLA.get(de, {}).get(a, False)
    if condicion is False:
        de_texto = de or "lanzado"
        raise ValueError(f"transición {de_texto} → {a} no permitida")
    if condicion == "retiro" and not vigente.get("verified"):
        raise ValueError("pasar a closed sin retiro verificado no está permitido")
    if condicion == "sin_merge" and datos.get("sin_merge") is not True:
        raise ValueError("pasar a closed sin retiro verificado no está permitido")
    if condicion == "commit_worktree":
        # ENTREGA-DESDE-SIN-ENTREGA: el recibo caído a `sin_entrega` vuelve al
        # gate solo si el commit es el HEAD del worktree del pedido (la misma
        # comprobación de `deliver`). `_commit` es privado: no se persiste.
        from worktree.state import git
        directorio = vigente.get("directory")
        try:
            head = git(directorio, "rev-parse", "HEAD") if directorio else None
        except ValueError:
            head = None
        if not commit or head != commit:
            raise ValueError("pasar a en_gate desde sin_entrega exige el commit del worktree del pedido")


def transicionar(root: str, id: str, a: str | None = None, **datos):
    """Escribe el recibo bajo `launch_lock`; devuelve el recibo ya vigente.

    `_esperado` (opcional) es la foto leída antes del trabajo largo: si el
    recibo cambió mientras tanto, se rechaza sin escribir. `_cambio` sustituye
    el mensaje de ese rechazo. `_quitar` enumera claves a retirar y `_path`
    permite pasar la ruta ya resuelta por el comando (dobles de tests).
    """
    import messaging.mailbox as inbox  # perezoso: inbox importa dw.lineas

    esperado = datos.pop("_esperado", None)
    commit = datos.pop("_commit", None)  # ENTREGA-DESDE-SIN-ENTREGA: valida, no escribe
    cambio = datos.pop("_cambio", "el recibo cambió durante la transición; reintenta")
    quitar = datos.pop("_quitar", ())
    path = datos.pop("_path", None) or receipt(root, id)
    with inbox.launch_lock(root):
        vigente = json.loads(path.read_text()) if path.exists() else {}
        if not vigente:
            # Semilla de un pedido en vuelo: el lector único de la cola ya
            # deriva su estado. No es una migración con fecha de caducidad;
            # se retira en RUST-94, con el último lector de sufijos.
            cola = os.path.join(root, LANZAR_DIR, id + ".json")
            if any(os.path.exists(cola + s) for s in ("", ".claim", ".blocked", ".discarded")):
                from worktree import state_store as _lector
                previo = _lector.estado(root, id)
                if previo in TABLA and previo not in _TERMINALES:
                    if a is None or TABLA[previo].get(a, False) is not False:
                        vigente["status"] = previo
        if esperado is not None and vigente != esperado:
            raise ValueError(cambio)
        vigente.setdefault("id", id)
        _validar(vigente.get("status"), a, vigente, datos, commit=commit)
        if a is not None:
            vigente["status"] = a
        for clave in quitar:
            vigente.pop(clave, None)
        vigente.update(datos)
        vigente = _escribir(path, vigente, root=root, id=id)
    try:  # MOTOR-AVANZAR: fuera del candado; un fallo del aviso no rompe la transición
        import worktree.engine as motor  # perezoso: motor importa este módulo
        motor.despertar(root, vigente.get("project"))
    except Exception:
        pass
    return vigente


def escribir_estado(path, datos: dict) -> dict:
    """Escritura no-recibo (registro de línea, cola, cursor de PR) del mismo punto.

    No toma `launch_lock`: quien la llama ya lo tiene, y los escritores de
    recibos pasan por `transicionar`. Las entradas de la cola se proyectan
    en Rust; el resto (líneas, cursor) sigue con el escritor JSON común.
    """
    return _escribir(path, datos)


# RUST-21B: las cuatro primitivas con las que se escribía la cola fuera
# de este módulo viven aquí. Son envoltorios de una línea: misma llamada y mismo
# efecto que tenían los módulos, para que el corte del escritor (RUST-22) cambie
# un solo punto. `escribir_estado` sigue siendo la entrada de los no-recibos.
def abrir_estado(path, modo="r", **kwargs):
    """Abre un archivo de la cola; devuelve el mismo manager que `open`."""
    return open(path, modo, **kwargs)


def crear_dir_estado(path):
    """Crea el directorio de la cola; idéntico a los `makedirs(..., exist_ok=True)`."""
    os.makedirs(path, exist_ok=True)


def mover_estado(origen, destino, *, atomico=True):
    """Mueve una entrada de la cola: `os.replace` o `os.rename`, según el llamador."""
    (os.replace if atomico else os.rename)(origen, destino)


def borrar_estado(path, *, falta_ok=False):
    """Borra una entrada de la cola; `falta_ok` reproduce el `except` del llamador."""
    try:
        os.remove(path)
    except FileNotFoundError:
        if not falta_ok:
            raise
