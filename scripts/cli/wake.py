#!/usr/bin/env python3
"""Subcomando `relay wake`: rutas públicas del despertar (P10, M-4727).

El adapter solo lee su base y entrega avisos por el puerto; su `wake.py` es un
stub que delega aquí.
"""
from __future__ import annotations

import os
import subprocess
import sys
import time

import wakeup.wake as despertar  # noqa: E402
import harness as puerto  # noqa: E402
import wakeup.wake_core as wake_core  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402


def _recursos() -> dict:
    """CPU y RSS propios+hijos para la fila de costo (background_cost._recursos).

    Sin `resource` (o si falla) la fila se escribe sin esos campos, como antes.
    """
    try:
        import resource
    except ImportError:
        return {}
    try:
        cpu_s, rss, ok = 0.0, 0, False
        for quien in (resource.RUSAGE_SELF, resource.RUSAGE_CHILDREN):
            try:
                uso = resource.getrusage(quien)
            except Exception:
                continue
            ok = True
            cpu_s += uso.ru_utime + uso.ru_stime
            rss = max(rss, uso.ru_maxrss)
        if not ok:
            return {}
        divisor = 1024.0 * 1024.0 if sys.platform == "darwin" else 1024.0
        return {"cpu_ms": round(cpu_s * 1000.0, 3),
                "rss_max_mb": round(rss / divisor, 3)}
    except Exception:
        return {}


def _anotar_costo(tarea: str, root: str, t0_ms: float, resultado: str | None = None,
                  linea: str | None = None) -> None:
    """La fila la escribe `relay costo_fondo` (nativo, PY-CUT-LAUNCHER-BOARD).

    Sin `resultado`, el nativo clasifica `linea` igual que `clasificar`.
    Best-effort: nunca tumba la pasada.
    """
    try:
        from core import rust_puente
        carga = {"op": "costo.anotar", "tarea": tarea, "root": str(root),
                 "t0_ms": t0_ms, "ppid": os.getppid()}
        if resultado is not None:
            carga["resultado"] = resultado
        elif linea is not None:
            carga["linea"] = linea
        else:
            carga["resultado"] = "omitido: sin linea"
        carga.update(_recursos())
        rust_puente.llamar("costo_fondo", carga)
    except Exception:
        pass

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
        mins = float(args[2]) if len(args) == 3 else wake_core.topes(repo)["activos_min"]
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
        t0 = time.time() * 1000.0
        root = wake_nucleo.mailbox_root(args[1])
        repo = d._repo_principal(args[1], root)
        root = wake_nucleo.mailbox_root(repo)
        candado = wake_nucleo._reap_try_lock(repo)
        if candado is None:
            msg = "otro reap en curso, se omite este reap"
            _anotar_costo("reap", root, t0, "omitido: otro-reap")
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
            _anotar_costo("reap", root, t0, "hizo")
            if en_seco:
                print(f"reap en seco: {resultado['duracion_s']:.1f} s")
        except Exception:
            _anotar_costo("reap", root, t0, "error")
            raise
        finally:
            candado.close()
        return 0
    if len(args) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    root, pm = wake_nucleo.mailbox_root(args[0]), args[1]
    d._buzon().path_of(root, pm)
    t0 = time.time() * 1000.0
    linea = d._run(root, pm)
    _anotar_costo("despertar", root, t0, linea=linea)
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
