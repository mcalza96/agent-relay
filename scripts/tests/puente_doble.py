"""Doble común del puente Rust para tests unitarios (M-2918).

En los tests unitarios el puente no lanza el binario real: `llamar` se
sustituye por esta proyección Python, que escribe el recibo en `_ruta` sin
`subprocess` (el guardia `[protocolo-tests]` rechaza procesos reales en
unitarios). Solo lo marcado `@integracion` usa el binario real; producción
no pasa por aquí.

Paridad con `relay pedido transicionar --payload-json` (RUST-22): el recibo
es `datos` sin las claves `_`, con `id` y `status`, escrito atómico en
`_ruta`. Sin binario utilizable falla igual que el puente real (RUST-22 R3):
`transition` lo convierte en `ValueError`.
"""
from __future__ import annotations

import json
import os


def proyectar(subcomando: str, carga: dict, binario) -> dict:
    """Emula `relay pedido transicionar` sin lanzar procesos.

    `binario` es lo que resolvió `rust_puente._binario()`: si es `None`, se
    falla con el mismo mensaje del puente real. No se ejecuta nada: un
    `release` presente (M-2918) o ausente da el mismo resultado.
    """
    if subcomando != "pedido transicionar":
        raise RuntimeError(f"{subcomando} no va por el doble unitario")
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    datos = dict(carga.get("datos") or {})
    ruta = datos.get("_ruta")
    if not ruta:
        raise RuntimeError("pedido transicionar sin _ruta (puente-doble)")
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
