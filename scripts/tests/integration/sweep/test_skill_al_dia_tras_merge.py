#!/usr/bin/env python3
"""SKILL-AL-DIA-TRAS-MERGE: la skill sigue a main desde el reloj del check.

Criterios 1 a 6 del ticket, sin red ni sesiones reales (protocolo-tests M-49):
git real en temporales con un remoto bare, dobles del buzón, del registro de
proyectos y de `costo_fondo`. C1 tiene una fila verde `completa` en un
`gates.jsonl` de prueba; C2 es un merge directo sin fila. La construcción de
repos vive en `setUp`, nunca en un método `test` (T1); la espera del lock usa
un `Event` con tope, no `sleep` (T2).

Criterios cubiertos: reloj (1), P2 + retención + `--forzar` (2), lock no
bloqueante de `verificar` (3), lock bloqueante de `sincronizar` (4),
`.merge.lock` (5) y fetch caído / aviso único por sha (6).
"""
import contextlib
import fcntl
import json
import os
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import call, patch

import messaging.state_notices as estado_avisos  # noqa: E402
import core.projects as proyectos  # noqa: E402
import launcher.background_cost as costo_fondo  # noqa: E402
from dist import install  # noqa: E402
from core import installation  # noqa: E402 -- CORTE-CAPAS-ENTRADAS
import sweep.skill_sync as skill_al_dia  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _correr(*args, cwd=None):
    return subprocess.run(["git", *args], cwd=cwd, check=True,
                          capture_output=True, text=True).stdout.strip()


@integracion
@lento("git real: repos temporales con bare como origin")
class SkillAlDiaTrasMergeTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="skill-al-dia-tras-merge-")
        self.addCleanup(temp.cleanup)
        base = Path(temp.name)
        self.gestion = str(base / "gestion")
        self.root = str(base / "gestion" / "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        self.project = str(base / "proyecto-fuente")
        self.origin = str(base / "origin.git")
        self.work = str(base / "trabajo")
        self.skill = str(base / "skill-instalada")

        subprocess.run(["git", "init", "-q", "--bare", self.origin],
                       check=True, capture_output=True)
        _correr("symbolic-ref", "HEAD", "refs/heads/main", cwd=self.origin)
        for repo in (self.work, self.project):
            subprocess.run(["git", "init", "-q", "-b", "main", repo],
                           check=True, capture_output=True)
            _correr("config", "user.name", "t", cwd=repo)
            _correr("config", "user.email", "t@t", cwd=repo)
        config_local(self.project).write_text(
            'gestion = "%s"\n' % self.gestion, encoding="utf-8")
        _correr("remote", "add", "origin", self.origin, cwd=self.work)
        self.c0 = self._commit("C0")
        _correr("push", "-q", "-u", "origin", "main", cwd=self.work)
        subprocess.run(["git", "clone", "-q", self.origin, self.skill],
                       check=True, capture_output=True)
        self.c1 = self._commit("C1")
        self.tree_c1 = _correr("rev-parse", "HEAD^{tree}", cwd=self.work)
        self.c2 = self._commit("C2")
        self.tree_c2 = _correr("rev-parse", "HEAD^{tree}", cwd=self.work)
        _correr("push", "-q", "origin", "main", cwd=self.work)
        self.assertNotEqual(self.tree_c1, self.tree_c2)

        # gates.jsonl de prueba: C1 tiene completa verde, C2 no tiene fila.
        with open(os.path.join(self.gestion, ".sesiones", "gates.jsonl"),
                  "w", encoding="utf-8") as f:
            f.write(json.dumps({"proyecto": os.path.basename(self.project),
                                "sha": self.c1, "tree": self.tree_c1,
                                "resultado": "ok", "modo": "completa",
                                "etapa": "mergear", "gestion": self.gestion},
                               sort_keys=True) + "\n")

        self.avisos, self.filas = [], []
        parches = [
            patch.object(proyectos, "lista", return_value=[
                {"repo": self.project, "gestion": self.gestion}]),
            patch.object(proyectos, "gestiones", return_value=[self.gestion]),
            patch.object(installation, "modo_auto_hospedado",
                         side_effect=lambda repo: repo == self.project),
            patch.object(installation, "skill_dir", return_value=Path(self.skill)),
            patch.object(skill_al_dia, "_enviar", side_effect=self._enviar),
            patch.object(skill_al_dia, "_buzones", return_value=[]),
            patch.object(skill_al_dia, "_reconciliar", side_effect=lambda argv: None),
            patch.object(costo_fondo, "anotar", side_effect=self._anotar),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def _enviar(self, raiz, to, texto):
        self.avisos.append((to, texto))
        return "M-1"

    def _anotar(self, tarea, root, t0, resultado, **kw):
        self.filas.append((tarea, resultado))

    def _commit(self, nombre):
        Path(self.work, "app.txt").write_text(nombre + "\n", encoding="utf-8")
        _correr("add", "app.txt", cwd=self.work)
        _correr("commit", "-qm", nombre, cwd=self.work)
        return _correr("rev-parse", "HEAD", cwd=self.work)

    def _head(self):
        return _correr("rev-parse", "HEAD", cwd=self.skill)

    def _corre_real(self, skill, *args):
        return _correr(*args, cwd=skill)

    def avisos_po(self):
        return [texto for to, texto in self.avisos if to == "PO"]

    # -- 1: el reloj del check lanza el consumidor ----------------------------

    def test_reloj_lanza_suelto_solo_con_la_marca_vencida(self):
        ahora = time.time()
        marca = estado_avisos.marca_check(self.root)
        Path(marca).write_text("", encoding="utf-8")
        os.utime(marca, (ahora, ahora))
        checar = lambda repo, root: []
        with patch.object(proyectos, "suelto") as suelto:
            self.assertEqual(estado_avisos.reloj(self.root, self.work,
                                                checar=checar, ahora=ahora), [])
            suelto.assert_not_called()
            os.utime(marca, (ahora - 1000, ahora - 1000))
            estado_avisos.reloj(self.root, self.work, checar=checar, ahora=ahora)
            # VIGIA-MECANICO: con la marca vencida el check también escribe un
            # `[bloqueo] reloj del check parado` en el buzón del PO (criterio 1
            # del ticket). La clase `bloqueo` es `buzon-despierta`, así que
            # `ruteo.enviar` despierta al PO antes del lanzamiento de la skill.
            # Consecuencia directa del comportamiento pedido, no regresión.
            self.assertEqual(suelto.call_args_list, [
                call("despertar", self.root, "PO"),
                call("skill_al_dia", self.root),
            ])

    # -- 2: P2, retención única y --forzar ------------------------------------

    def test_p2_retiene_en_verde_y_forzar_llega_a_main(self):
        with patch.object(skill_al_dia, "_corre", side_effect=self._corre_real):
            for _ in range(3):
                self.assertEqual(skill_al_dia.main([self.root]), 0)
        self.assertEqual(self._head(), self.c1)
        retenidas = [t for t in self.avisos_po() if "retenida" in t]
        self.assertEqual(len(retenidas), 1)
        self.assertIn("retenida en %s" % self.c1[:12], retenidas[0])
        self.assertIn("main %s" % self.c2[:12], retenidas[0])
        self.assertTrue(any(resultado.startswith("retenida ")
                            for _tarea, resultado in self.filas))
        with patch.object(skill_al_dia, "_corre", side_effect=self._corre_real):
            self.assertEqual(skill_al_dia.main([self.root, "--forzar"]), 0)
        self.assertEqual(self._head(), self.c2)
        self.assertEqual(len([t for t in self.avisos_po() if "retenida" in t]), 1)

    # -- 3: verificar() no bloquea ni mira status con el lock tomado ----------

    def test_verificar_desde_relay_no_toca_status_con_lock_tomado(self):
        ruta = skill_al_dia._ruta_candado(skill_al_dia._corre, self.skill)
        self.assertIsNotNone(ruta)
        llamadas = []
        with open(ruta, "a+") as candado:
            fcntl.flock(candado, fcntl.LOCK_EX)
            corre = self._corre_real

            def observado(skill, *args):
                llamadas.append(tuple(args))
                return corre(skill, *args)

            self.assertIsNone(skill_al_dia.verificar(
                git=observado, skill=self.skill, enviar=self._enviar,
                raiz_buzon=self.root, en_binario=False))
            self.assertFalse(any(a[:2] == ("status", "--porcelain") for a in llamadas))
            self.assertFalse(any(a[:2] == ("merge", "--ff-only") for a in llamadas))
            self.assertEqual(self.avisos, [])

    # -- 4: sincronizar() espera el lock y avanza al soltarlo -----------------

    def test_segundo_sincronizar_espera_el_lock_y_avanza(self):
        ruta = skill_al_dia._ruta_candado(skill_al_dia._corre, self.skill)
        resultado, intento = {}, threading.Event()
        original = skill_al_dia._candado_clon

        @contextlib.contextmanager
        def observado(git, skill, *, bloqueante=False):
            if bloqueante:
                intento.set()
            with original(git, skill, bloqueante=bloqueante) as tomado:
                yield tomado

        def trabajar():
            resultado["valor"] = skill_al_dia.sincronizar(
                git=self._corre_real, skill=self.skill, raiz_buzon=self.root,
                en_binario=False)

        with patch.object(skill_al_dia, "_candado_clon", observado):
            with open(ruta, "a+") as candado:
                fcntl.flock(candado, fcntl.LOCK_EX)
                hilo = threading.Thread(target=trabajar)
                hilo.start()
                self.assertTrue(intento.wait(timeout=5))  # espera en el flock
                self.assertTrue(hilo.is_alive())
                fcntl.flock(candado, fcntl.LOCK_UN)
            hilo.join(timeout=15)
        self.assertFalse(hilo.is_alive())
        self.assertIsNone(resultado["valor"])
        self.assertEqual(self._head(), self.c1)

    # -- 5: merge en curso: sin fetch ----------------------------------------

    def test_merge_en_curso_sale_sin_fetch_y_anota_omitido(self):
        os.makedirs(os.path.join(self.gestion, ".lanzar"), exist_ok=True)
        ruta = os.path.join(self.gestion, ".lanzar", ".merge.lock")
        corre = self._corre_real
        fetch = []

        def observado(skill, *args):
            if args[:1] == ("fetch",):
                fetch.append(args)
            return corre(skill, *args)

        with open(ruta, "a+") as candado:
            fcntl.flock(candado, fcntl.LOCK_EX)
            with patch.object(skill_al_dia, "_corre", side_effect=observado):
                skill_al_dia.main([self.root])
        self.assertEqual(fetch, [])
        self.assertEqual(self._head(), self.c0)
        self.assertIn(("skill", "omitido: merge en curso"), self.filas)

    # -- 6: fetch caído y aviso único por sha ---------------------------------

    def test_fetch_caido_no_revienta_no_avisa_y_anota(self):
        corre = self._corre_real

        def caido(skill, *args):
            if args[:1] == ("fetch",):
                raise ValueError("git fetch: red caída")
            return corre(skill, *args)

        with patch.object(skill_al_dia, "_corre", side_effect=caido):
            self.assertEqual(skill_al_dia.main([self.root]), 0)
        self.assertEqual(self._head(), self.c0)
        self.assertEqual(self.avisos, [])
        self.assertTrue(any("fetch" in resultado for _tarea, resultado in self.filas))

    def test_cambios_locales_avisan_una_sola_vez_por_sha(self):
        Path(self.skill, "app.txt").write_text("local\n", encoding="utf-8")
        with patch.object(skill_al_dia, "_corre", side_effect=self._corre_real):
            for _ in range(3):
                skill_al_dia.main([self.root])
        self.assertEqual(self._head(), self.c0)
        avisos = [t for t in self.avisos_po() if "[bloqueo]" in t]
        self.assertEqual(len(avisos), 1)
        self.assertIn("cambios locales", avisos[0])


if __name__ == "__main__":
    unittest.main()
