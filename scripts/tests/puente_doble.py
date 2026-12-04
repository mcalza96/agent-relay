"""Common double of the Rust bridge for unit tests.

In unit tests the bridge never spawns the real binary: `llamar` is
replaced by this pure-Python projection, which writes the receipt at `_ruta`
without `subprocess` (the `[protocolo-tests]` guard rejects real processes in
unit tests). Only code marked `@integracion` uses the real binary; production
never goes through here.

Parity with `relay request transition --payload-json`: the receipt is
`datos` without the `_` keys, plus `id` and `status`, written atomically to
`_ruta`. Without a usable binary it fails like the real bridge
(same message as `rust_puente`). This double carries NO business logic:
`request transition` only persists the receipt, and the `inbox` ops only
append mailbox rows. Anything that decides (gate verdicts, locks, JUnit
parsing) runs in the real binary, never here.
"""
from __future__ import annotations

import json
import os


SUBCOMANDOS = frozenset({"request transition", "inbox send", "inbox ack"})


def proyectar(subcomando: str, carga: dict, binario) -> dict:
    """Emula el subcomando del puente sin lanzar procesos.

    `binario` es lo que resolvió `rust_puente._binario()`: si es `None`, se
    falla con el mismo mensaje del puente real. No se ejecuta nada: un
    `release` presente (M-2918) o ausente da el mismo resultado.
    """
    if subcomando not in SUBCOMANDOS:
        raise RuntimeError(f"{subcomando} has no unit double: mark the test @integracion")
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    if subcomando == "inbox send":
        return _inbox_send(carga)
    if subcomando == "inbox ack":
        return _inbox_ack(carga)
    datos = dict(carga.get("datos") or {})
    ruta = datos.get("_ruta")
    if not ruta:
        raise RuntimeError("request transition sin _ruta (puente-doble)")
    recibo = {k: v for k, v in datos.items() if not k.startswith("_")}
    recibo["id"] = carga["id"]
    if "status" not in recibo:
        recibo["status"] = datos.get("status", "encolado")
    texto = json.dumps(recibo, ensure_ascii=False)
    tmp = str(ruta) + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(texto)
    os.replace(tmp, str(ruta))
    return recibo


# RUST-30 (TESTS-CARGA): `relay inbox send|ack` escriben `inbox/<pm>.md`. En
# un unitario el doble hace la misma escritura con las primitivas de
# `messaging.store` (fila, cabecera, candado y secuencia), sin binario. Así
# un unitario que envía o lee un mensaje no lanza un proceso por mensaje.
def _inbox_send(carga: dict) -> dict:
    from messaging import store
    root, pm = carga["root"], carga["pm"]
    store.ensure_mailbox(root)

    def cambio(viejo: str):
        viejo = viejo or store.HEADER.format(pm=pm)
        seq = store.path_of(root, pm) + ".seq"
        try:
            with open(seq, encoding="utf-8") as f:
                n = int(f.read())
        except (OSError, ValueError):
            n = 0
        n = max([n] + [int(m.id[2:]) for m in store.parse(viejo)] + [store._archived_max(root, pm)])
        mid = f"M-{n + 1}"
        with open(seq, "w", encoding="utf-8") as f:
            f.write(str(n + 1))
        fila = store.Message(mid, carga["sender"], carga["when"], carga["texto"], "unread").row()
        return viejo.rstrip("\n") + "\n" + fila + "\n", mid

    return {"id": store._locked_update(store.path_of(root, pm), cambio)}


def _inbox_ack(carga: dict) -> dict:
    from messaging import store
    root, pm, ids = carga["root"], carga["pm"], list(carga["ids"])
    ruta = store.path_of(root, pm)
    if not os.path.exists(ruta):
        return {"faltan": sorted(ids)}
    archivado = store._archived_max(root, pm)

    def cambio(viejo: str):
        vistos, salida = set(), []
        for linea in viejo.splitlines():
            m = store.ROW.match(linea)
            if m and m.group(1) in ids:
                msgs = store.parse(linea)
                if msgs:
                    msg = msgs[0]
                    vistos.add(msg.id)
                    if msg.unread:
                        msg.read, msg.ack_by = carga["when"], carga.get("actor", "")
                        linea = msg.row()
            salida.append(linea)
        faltan = sorted(i for i in ids if i not in vistos
                        and not (i[2:].isdigit() and int(i[2:]) <= archivado))
        return "\n".join(salida) + "\n", faltan

    return {"faltan": store._locked_update(ruta, cambio)}
