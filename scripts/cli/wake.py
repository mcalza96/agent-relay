#!/usr/bin/env python3
"""Subcomando `relay wake`: rutas públicas del despertar (P10, M-4727).

El adapter solo lee su base y entrega avisos por el puerto; su `wake.py` es un
stub que delega aquí.
"""
from __future__ import annotations

import os
import subprocess
import sys

import costo_fondo  # noqa: E402
import despertar  # noqa: E402
import harness as puerto  # noqa: E402
import umbrales  # noqa: E402
import vigilar  # noqa: E402
import wake_nucleo  # noqa: E402

_MOD = None


def _driver():
    """El driver del harness configurado, por el puerto (sin nombre literal)."""
    global _MOD
    if _MOD is None:
        nombre = despertar._propio()
        modulo = puerto.cargar(puerto._dir_adapters(), nombre)
        _MOD = modulo._wake()
    return _MOD


def _puerto_mod():
    modulo = puerto.cargar(puerto._dir_adapters(), despertar._propio())
    return modulo


def _vigilar():
    """El barrido del driver, por el puerto (mismo accessor que en el adapter)."""
    return _driver()._vigilar()


def _sweep():
    """El sweep del driver, por el puerto (mismo accessor que en el adapter)."""
    return _driver()._sweep()


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    d = _driver()
    if args[:1] == ["--pm"]:
        try:
            return d._manage_pm(args[1:])
        except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 2
    if len(args) in (2, 3) and args[0] == "--activos":
        repo = os.path.abspath(args[1])
        mins = float(args[2]) if len(args) == 3 else umbrales.leer(repo)["activos_min"]
        print("\n".join(d._activos(repo, mins)) or f"nadie con actividad en los últimos {mins:g} min")
        return 0
    if len(args) == 2 and args[0] == "--instala-barrido":
        print(_puerto_mod()._instala_barrido(wake_nucleo.repo_arg(args[1])))
        return 0
    if len(args) in (2, 3) and args[0] == "--reap":
        en_seco = len(args) == 3 and args[2] == "--en-seco"
        if len(args) == 3 and not en_seco:
            print("uso: wake.py --reap <repo> [--en-seco]", file=sys.stderr)
            return 2
        t0 = costo_fondo.ahora_ms()
        root = wake_nucleo.mailbox_root(args[1])
        repo = d._repo_principal(args[1], root)
        root = wake_nucleo.mailbox_root(repo)
        candado = wake_nucleo._reap_try_lock(repo)
        if candado is None:
            msg = "otro reap en curso, se omite este reap"
            costo_fondo.anotar("reap", root, t0, "omitido: otro-reap")
            print(msg)
            return 0
        try:
            def correr():
                h = d._puerto(root, d.DB)
                vigilar.ciclo(
                    h, root, en_seco=en_seco,
                    entregar=lambda sid, buzon: d._run(root, buzon),
                    propios=[("pty", lambda: _puerto_mod()._vigilar_pty(repo, en_seco=en_seco))])

            resultado = d._ciclo_incremental(repo, root, correr, db_path=d.DB, en_seco=en_seco)
            costo_fondo.anotar("reap", root, t0, "hizo")
            if en_seco:
                print(f"reap en seco: {resultado['duracion_s']:.1f} s")
        except Exception:
            costo_fondo.anotar("reap", root, t0, "error")
            raise
        finally:
            candado.close()
        return 0
    if len(args) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    root, pm = wake_nucleo.mailbox_root(args[0]), args[1]
    d._buzon().path_of(root, pm)
    t0 = costo_fondo.ahora_ms()
    linea = d._run(root, pm)
    costo_fondo.anotar("despertar", root, t0, costo_fondo.clasificar(linea))
    print(linea)
    return 0

if __name__ == "__main__":
    sys.exit(main())


# `relay wake` despacha por nombre; cede su identidad al driver para que los
# tests que anteponen `scripts/` sigan viendo el adapter con su `main()`.
# Tras el movimiento el puente `scripts/wake.py` recoge este módulo de
# `sys.modules["cli.wake"]` y lo publica como `wake`: hay que ceder antes.
if __name__ in ("wake", "cli.wake"):
    _driver().main = main
    sys.modules[__name__] = _driver()
