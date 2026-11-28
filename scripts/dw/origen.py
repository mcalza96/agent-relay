#!/usr/bin/env python3
"""Origen del registro oficial del gate (GATE-ORIGEN).

Dice si un `project` es el repo del proyecto registrado y es el único punto
que escribe `gates.jsonl` (`_registrar_gate`): deja de escribir solo ante
evidencia positiva de clon ajeno (el `--git-common-dir` de `project` no
coincide con el del proyecto de la gestión; un worktree comparte el del
repo, un clon ajeno trae el suyo). Sin evidencia (sin buzón, `project` no
resuelve a un repo git, o el buzón no conoce proyectos) se escribe como
siempre (best-effort). Desde un clon ajeno el gate igual corre como
diagnóstico pero no deja fila, y lo dice por stderr nombrando el motivo.
`gate.py` lo re-exporta para cierre y registro.

El `git` que se usa es el de los flujos del gate (`dw.gate.git`, resuelto
pereyoso para romper el ciclo): todos los dobles de la suite lo parchan ahí.

LIBRO-GATE-INDEXADO: aquí se separa el detalle pesado del libro, se lee a
pedido (`detalle_gate`) y se migra el libro actual (`migrar_libro`). El
escritor único es el chokepoint: `gate.py` sigue armando la fila completa.
"""
from __future__ import annotations

import json
import os
import re
from datetime import datetime
from pathlib import Path

from .fallos import fila_para_libro
from .nucleo import GATE_DETALLE, _proyectos_del_buzon, git


class DrenadorVivo(Exception):
    """El drenador tiene `.sesiones/gate-drenador.lock`: la migración no corre."""


_DETALLE = GATE_DETALLE


def _origen_registrado(project: str, gestion_dir: str, *, git=None) -> tuple:
    """(registrado, motivo): si `project` es el repo del proyecto registrado.

    Solo hay evidencia positiva de origen ajeno cuando `project` resuelve a
    un repo git Y la gestión conoce proyectos que resuelven a otro repo: ese
    caso no escribe (el gate igual corre como diagnóstico). Todo lo demás es
    best-effort y conserva el comportamiento de hoy: sin buzón
    (`<gestion>/inbox` no existe) no hay registro contra el que comparar; si
    `project` ni siquiera es un repo git, o el buzón no conoce ningún
    proyecto, no hay con qué contrastar y se escribe. El protocolo de tests
    (dobles con proyectos temporales no-git y gestiones temporales sin
    lanzamientos) exige esa compatibilidad: 15 candados preexistentes escriben
    en esas condiciones. `motivo` nombra por qué no (para el aviso).
    """
    git = git or globals()["git"]  # el llamador puede pasar su `git` (tests con dobles)
    try:
        propio = str(Path(git(project, "rev-parse", "--path-format=absolute",
                               "--git-common-dir")).resolve())
    except Exception:
        # Sin sonda no hay con qué contrastar: best-effort (el `git` real
        # puede estar bloqueado por el protocolo-tests en unitarios, o el
        # proyecto no es un repo). La sonda es total: nunca lanza.
        return True, ""
    raiz = os.path.join(gestion_dir, "inbox")
    if not os.path.isdir(raiz):
        return True, ""
    try:
        conocidos = _proyectos_del_buzon(raiz)
    except Exception:
        conocidos = []
    esperados: list = []
    for cand in conocidos:
        try:
            ref = str(Path(git(cand, "rev-parse", "--path-format=absolute",
                               "--git-common-dir")).resolve())
        except Exception:
            continue
        if ref not in esperados:
            esperados.append(ref)
        if ref == propio:
            return True, ""
    if not conocidos:
        return True, ""
    if not esperados:
        return False, (f"{project} es de origen desconocido: ningún proyecto conocido de la "
                       f"gestión {gestion_dir} resolvió a un repo git")
    return False, (f"{project} es un clon ajeno: su --git-common-dir ({propio}) no coincide "
                    f"con el del proyecto registrado ({', '.join(esperados)})")


def _nombre_detalle(fila: dict) -> str:
    sha = str(fila.get("sha") or fila.get("sha_dev") or "sin-sha")[:12]
    inicio = str(fila.get("inicio") or "sin-inicio")
    try:
        inicio = datetime.fromisoformat(inicio.replace("Z", "+00:00")).strftime("%Y%m%d%H%M%S")
    except ValueError:
        inicio = re.sub(r"[^0-9A-Za-z]", "", inicio) or "sin-inicio"
    return f"{sha}-{inicio}.json"


def _rutas_detalle(fila: dict, gestion_dir: str) -> tuple[str, str]:
    """(ruta absoluta, ruta relativa a la gestión): nunca pisa un detalle previo."""
    nombre = _nombre_detalle(fila)
    rel = os.path.join(_DETALLE, nombre)
    abs_ = os.path.join(gestion_dir, rel)
    n = 2
    while os.path.exists(abs_):
        rel = os.path.join(_DETALLE, f"{os.path.splitext(nombre)[0]}-{n}.json")
        abs_ = os.path.join(gestion_dir, rel)
        n += 1
    return abs_, rel


def _separar(fila: dict, gestion_dir: str) -> tuple[dict, dict | None]:
    """(fila para el libro, detalle) o (fila original, None) si el archivo falla.

    Los avisos T4 van al final de los K que quedan en la fila: así «sin
    reporte» y los demás avisos de reporte siguen visibles para `observa`.
    """
    import sys
    avisos = fila.get("avisos")
    junit = fila.get("junit")
    if not isinstance(avisos, list) and not isinstance(junit, dict):
        return fila, None
    detalle: dict = {}
    if isinstance(avisos, list):
        detalle["avisos"] = list(avisos)
    if isinstance(junit, dict):
        for clave, valor in junit.items():
            if isinstance(valor, list):  # nombres, errores_mensajes, lentos, conocidos…
                detalle[clave] = valor
    try:
        abs_, rel = _rutas_detalle(fila, gestion_dir)
        os.makedirs(os.path.dirname(abs_), exist_ok=True)
        with open(abs_, "w", encoding="utf-8") as f:
            json.dump(detalle, f, ensure_ascii=False)
            f.flush()
            os.fsync(f.fileno())
    except Exception as exc:
        print(f"aviso: no se pudo separar el detalle del gate: {exc}", file=sys.stderr)
        return fila, None
    liviana = fila_para_libro(fila)  # única primitiva de recorte (K, avisos_n, listas de junit)
    # Hay filas viejas que ya traen `detalle` con otro significado (un aviso de
    # estado derivado): no se lo pisamos, el puntero va en su propia clave.
    clave = "detalle_archivo" if isinstance(fila.get("detalle"), str) else "detalle"
    liviana[clave] = rel
    return liviana, detalle


def detalle_gate(fila: dict, gestion: str | None = None) -> dict:
    """Detalle completo de una fila nueva (lee el archivo) o antigua (de la fila)."""
    raiz = gestion or fila.get("gestion")
    for clave in ("detalle_archivo", "detalle"):
        rel = fila.get(clave)
        if not (rel and raiz):
            continue
        try:
            with open(os.path.join(raiz, rel), encoding="utf-8") as f:
                leido = json.load(f)
            if isinstance(leido, dict):
                return leido
        except (OSError, ValueError):
            pass  # no es nuestro puntero (o es ilegible): se prueba el otro
    avisos = fila.get("avisos")
    j = fila.get("junit") if isinstance(fila.get("junit"), dict) else {}
    return {"avisos": list(avisos) if isinstance(avisos, list) else [],
            **{cl: list(v) for cl, v in j.items() if isinstance(v, list)}}


def _reconstruir(fila: dict, detalle: dict | None) -> dict:
    """Fila original = fila liviana ∪ detalle (la verificación de la migración)."""
    propias = {"avisos_n"}
    if detalle is not None:  # solo quitamos el puntero que nosotros agregamos
        propias.add("detalle_archivo" if "detalle_archivo" in fila else "detalle")
    orig = {cl: v for cl, v in fila.items() if cl not in propias}
    if detalle is not None:
        if "avisos" in detalle:
            orig["avisos"] = detalle["avisos"]
        j = dict(orig["junit"]) if isinstance(orig.get("junit"), dict) else {}
        for clave, valor in detalle.items():
            if clave != "avisos":
                j[clave] = valor
        if j:
            orig["junit"] = j
    return orig


def migrar_libro(gestion: str) -> str:
    """Migra `<gestion>/.sesiones/gates.jsonl` sin perder filas ni el respaldo.

    Temporal + verificación + `os.replace`; deja `gates.jsonl.pre-migracion`.
    Se niega si el drenador tiene el candado. Idempotente: con respaldo y
    libro ya liviano no toca nada.
    """
    import consumidor  # core: `try_flock`, sin arista nueva de capas
    ses = os.path.join(gestion, ".sesiones")
    os.makedirs(ses, exist_ok=True)
    ruta = os.path.join(ses, "gates.jsonl")
    respaldo = ruta + ".pre-migracion"
    candado = consumidor.try_flock(os.path.join(ses, "gate-drenador.lock"))
    if candado is None:
        raise DrenadorVivo("gate-drenador.lock está tomado: pausa el fondo y vuelve a correr")
    with candado:
        try:
            with open(ruta, "rb") as f:
                crudo = f.read()
        except OSError as exc:
            return f"sin libro para migrar: {exc}"
        crudas = crudo.splitlines(keepends=True)
        if os.path.exists(respaldo):
            try:
                with open(ruta, "rb") as f:
                    actual = f.read()
                if all(b'"detalle"' in l or not l.strip().startswith(b"{")
                       for l in actual.splitlines()):
                    return "ya migrado: no se toca el libro ni el respaldo"
            except OSError:
                pass
        salida, esperado = [], []
        for cruda in crudas:
            try:
                fila = json.loads(cruda)
            except (ValueError, UnicodeDecodeError):
                salida.append(cruda)
                esperado.append((None, None, None, cruda))
                continue
            if not isinstance(fila, dict):
                salida.append(cruda)
                esperado.append((None, None, None, cruda))
                continue
            nueva, det = _separar(fila, gestion)
            salida.append((json.dumps(nueva, ensure_ascii=False) + "\n").encode("utf-8"))
            esperado.append((fila, nueva, det, None))
        tmp = ruta + f".tmp-{os.getpid()}"
        with open(tmp, "wb") as f:
            f.write(b"".join(salida))
            f.flush()
            os.fsync(f.fileno())
        try:
            with open(tmp, "rb") as f:
                verificadas = f.read().splitlines(keepends=True)
            if len(verificadas) != len(crudas):
                raise ValueError(f"cantidad de líneas: {len(crudas)} -> {len(verificadas)}")
            for (orig, nueva, det, cruda), linea in zip(esperado, verificadas):
                if orig is None:
                    if linea != cruda:
                        raise ValueError("línea inválida alterada")
                elif _reconstruir(nueva, det) != orig:
                    raise ValueError("fila alterada al separar el detalle")
            if not os.path.exists(respaldo):
                with open(respaldo, "wb") as f:
                    f.write(crudo)
                    f.flush()
                    os.fsync(f.fileno())
            os.replace(tmp, ruta)
        except Exception:
            try:
                os.unlink(tmp)
            except OSError:
                pass
            raise
        return f"migradas {sum(1 for o, _n, _d, _c in esperado if o is not None)} filas"


def _registrar_gate(project: str, fila: dict) -> None:
    """Agrega 1 fila a `<gestion>/.sesiones/gates.jsonl` (append atómico).

    Solo escribe si `project` es el repo del proyecto registrado (ver
    `_origen_registrado`); desde un clon ajeno el gate igual corre como
    diagnóstico pero no deja fila, y lo dice por stderr.

    Best-effort: si falla, avisa por stderr y el gate NO falla. El detalle
    pesado se escribe aparte antes del append; si eso falla, la fila va
    entera como siempre (nunca se pierde información).
    """
    import sys
    import gestion
    from . import gate as _puerta  # perezoso: este punto vive re-exportado ahí y los dobles también
    try:
        gestion_dir = gestion.raiz_gestion(project)
        registrado, motivo = _origen_registrado(project, gestion_dir, git=_puerta.git)
        if not registrado:
            print(f"aviso: gate de diagnóstico, no se registra en {_puerta.GATES}: {motivo}",
                  file=sys.stderr)
            return
        base = os.path.join(gestion_dir, ".sesiones", _puerta.GATES)
        os.makedirs(os.path.dirname(base), exist_ok=True)
        from .fallos import TOPE_FILA_BYTES
        liviana, _detalle = _separar(fila, gestion_dir)
        linea = json.dumps(liviana, ensure_ascii=False)
        if len(linea.encode("utf-8")) > TOPE_FILA_BYTES:
            print(f"aviso: fila de {_puerta.GATES} de {len(linea) // 1024} KB (tope "
                  f"{TOPE_FILA_BYTES // 1024} KB): revisa qué campo crece", file=sys.stderr)
        with open(base, "a", encoding="utf-8") as f:
            f.write(linea + "\n")
            f.flush()
            os.fsync(f.fileno())
    except Exception as exc:
        print(f"aviso: no se pudo registrar el gate en {_puerta.GATES}: {exc}",
              file=sys.stderr)


if __name__ == "__main__":  # python3 -m dw.origen <gestion>: migra el libro (sin drenador vivo)
    import sys
    try:
        print(migrar_libro(os.path.abspath(sys.argv[1])))
    except DrenadorVivo as exc:
        print(f"migración no corrida: {exc}", file=sys.stderr)
        sys.exit(1)
