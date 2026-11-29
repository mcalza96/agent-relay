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


# R10: R9 borro estos dos accessors y los tests que cargan `wake.py` por ruta
# bajo otro nombre (sin el proxy) volvieron a quedar sin `_vigilar`/`_sweep`.
# Se restauran con la forma de R7 (`*a, **k`), identica a main. El proxy los
# salta en `_SALTAR`, asi que su delegacion no cambia (G-1335).
def _vigilar(*a, **k): return _driver()._vigilar(*a, **k)


def _sweep(*a, **k): return _driver()._sweep(*a, **k)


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


# `relay wake` despacha por nombre: el módulo se sustituye por un proxy
# permanente que delega en el driver solo al primer uso. Así `import wake` sin
# config no lee config (M-4991) y la variable `wake` que ya tiene un test es
# siempre el mismo objeto: lecturas y escrituras llegan al driver (R9). Un
# `__setattr__` en el dict del módulo no existe para Python (PEP 562), por eso
# la delegación vive en la clase del proxy.
class _Proxy(type(sys)):
    # `_puerto_mod` se suma a la lista prescrita: copiarlo del módulo tapaba
    # al del driver y el parche de `Opencode.trabajo_pendiente` caía en otro
    # módulo (medido en R9 con `test_reap_filtra_ventana…`).
    _SALTAR = ("_sweep", "_vigilar", "_MOD", "_puerto_mod")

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


if __name__ == "wake":
    # G-1335 (R10): importar el nucleo `wake` deja `lanzar` vinculado al nucleo,
    # igual que con la resolucion vieja, pero sin leer config: solo se aplica
    # el primer paso de `despertar._propio()` (M-975/D-49), nunca `propio()`.
    # Asi un test que antepone `adapters/opencode` al sys.path no cuelga en el
    # adapter el nombre `lanzar` para los modulos que importan despues.
    import importlib.util
    _lanzar = sys.modules.get("lanzar")
    if _lanzar is None or not hasattr(_lanzar, "propio"):
        _ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "lanzar.py")
        _spec = importlib.util.spec_from_file_location("lanzar", _ruta)
        _lanzar = importlib.util.module_from_spec(_spec)
        sys.modules["lanzar"] = _lanzar
        _spec.loader.exec_module(_lanzar)
    _proxy = _Proxy("wake")
    for _nombre, _valor in list(globals().items()):
        if (_nombre.startswith("__") or _nombre in _Proxy._SALTAR):
            continue
        _proxy.__dict__[_nombre] = _valor
    sys.modules["wake"] = _proxy
