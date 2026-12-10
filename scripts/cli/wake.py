#!/usr/bin/env python3
"""Subcomando `relay wake`: rutas públicas del despertar (P10, M-4727).

El adapter solo lee su base y entrega avisos por el puerto; su `wake.py` es un
stub que delega aquí.
"""
from __future__ import annotations

import os
import subprocess
import sys

import launcher.background_cost as costo_fondo  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import wakeup.wake_core as wake_core  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

_MOD = None


def _driver():
    # Direct load of the opencode driver: adapters/opencode/harness.py is deleted,
    # the live driver is adapters/opencode/wake.py (RUST-91B owns the port).
    global _MOD
    if _MOD is None:
        import importlib.util
        from pathlib import Path
        repo = Path(__file__).resolve().parents[2]
        path = repo / "adapters" / "opencode" / "wake.py"
        spec = importlib.util.spec_from_file_location("opencode_wake", path)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        _MOD = mod
    return _MOD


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
        mins = float(args[2]) if len(args) == 3 else wake_core.topes(repo)["activos_min"]
        print("\n".join(d._activos(repo, mins)) or f"nadie con actividad en los últimos {mins:g} min")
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


# `relay wake` despacha por nombre: el módulo se sustituye por un proxy
# permanente que delega en el driver solo al primer uso. Así `import wake` sin
# config no lee config (M-4991) y la variable `wake` que ya tiene un test es
# siempre el mismo objeto: lecturas y escrituras llegan al driver (R9). Un
# `__setattr__` en el dict del módulo no existe para Python (PEP 562), por eso
# la delegación vive en la clase del proxy. Tras ESTRUCTURA el puente
# `scripts/wake.py` recoge este módulo de `sys.modules["cli.wake"]` y lo publica
# como `wake`, así que basta ceder bajo `__name__` (M-91854, R12).
class _Proxy(type(sys)):
    _SALTAR = ("_sweep", "_vigilar", "_MOD")

    def __getattr__(self, nombre):
        driver = _driver()
        driver.main = main
        self._materializar(driver)
        return getattr(driver, nombre)

    def _materializar(self, driver):
        # Copiar el driver al dict propio una sola vez: `mock.patch.object`
        # ve el atributo como local y su teardown restaura por `setattr`, no
        # por `delattr` (que perdería el original del driver).
        if self.__dict__.get("_materializado", False):
            return
        for nombre in dir(driver):
            if (nombre.startswith("__") or nombre in self._SALTAR
                    or nombre in self.__dict__):
                continue
            self.__dict__[nombre] = getattr(driver, nombre)
        self.__dict__["_materializado"] = True

    def __setattr__(self, nombre, valor):
        if nombre in ("_sweep", "_vigilar"):
            # Sombra propia: el driver resuelve estos dos con su firma real.
            self.__dict__[nombre] = valor
            return
        driver = _driver()
        driver.main = main
        setattr(driver, nombre, valor)
        self.__dict__[nombre] = valor

    def __delattr__(self, nombre):
        # Propio primero; los delegados solo se quitan de la sombra, nunca
        # del driver (su original debe sobrevivir al teardown de un patch).
        if nombre in self.__dict__:
            del self.__dict__[nombre]


if __name__ in ("wake", "cli.wake"):
    # G-1335 (R10): importar el núcleo `wake` deja `lanzar` vinculado al núcleo,
    # igual que con la resolución vieja, pero sin leer config: solo se aplica
    # el primer paso de `despertar._propio()` (M-975/D-49), nunca `propio()`.
    # Así un test que antepone `adapters/opencode` al sys.path no cuelga en el
    # adapter el nombre `lanzar` para los módulos que importan después.
    # R12: import normal del núcleo; antes se cargaba por ruta desde el puente
    # `scripts/lanzar.py`, que el retiro borra.
    _proxy = _Proxy(__name__)
    for _nombre, _valor in list(globals().items()):
        if (_nombre.startswith("__") or _nombre in _Proxy._SALTAR):
            continue
        _proxy.__dict__[_nombre] = _valor
    sys.modules[__name__] = _proxy
