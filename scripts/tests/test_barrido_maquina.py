#!/usr/bin/env python3
"""Candados BARRIDO-MAQUINA: un barrido, cuota conservadora e hijos con tope.

Todos son unitarios: el hijo se sustituye por un doble que recibe el `timeout`,
la decisión barata y el reloj también se inyectan. Ningún test lanza un proceso
real (protocolo de tests, `scripts/tests/__init__.py`).
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import time
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)

import barrido  # noqa: E402
import barrido_maquina  # noqa: E402
import umbrales  # noqa: E402


class Reloj:
    """Reloj simulado, sin dormir: el doble del hijo lo hace avanzar."""

    def __init__(self, ahora=None):
        self.ahora = ahora if ahora is not None else time.time()

    def __call__(self):
        return self.ahora

    def avanza(self, segundos):
        self.ahora += segundos


class MaquinaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def raiz_de(self, repo):
        root = os.path.join(self.tmp.name, os.path.basename(repo), "inbox")
        os.makedirs(root, exist_ok=True)
        return root

    def test_un_proyecto_recibe_el_presupuesto_completo(self):
        self.assertEqual(
            barrido_maquina.repartir(["/r/a"], presupuesto=300, minimo=60),
            {"/r/a": 300.0})
        self.assertEqual(barrido_maquina.cuota_para(300, 1, 60), 300.0)

    def test_reparto_conservador_entre_tres(self):
        self.assertEqual(
            barrido_maquina.repartir(["/r/a", "/r/b", "/r/c"], presupuesto=300,
                                     minimo=60),
            {"/r/a": 100.0, "/r/b": 100.0, "/r/c": 100.0})

    def test_lo_que_uno_no_usa_pasa_a_los_siguientes(self):
        self.assertEqual(
            barrido_maquina.repartir(["/r/a", "/r/b", "/r/c"], presupuesto=300,
                                     minimo=60, usado={"/r/a": 10}),
            {"/r/a": 100.0, "/r/b": 145.0, "/r/c": 145.0})

    def test_piso_por_proyecto(self):
        self.assertEqual(barrido_maquina.cuota_para(30, 2, 60), 60.0)

    def test_umbrales_viven_en_el_archivo_unico(self):
        self.assertEqual(umbrales.barrido_intervalo_s, 120)
        self.assertGreater(umbrales.barrido_presupuesto_s, 0)
        self.assertGreater(umbrales.barrido_cuota_minima_s, 0)
        self.assertLess(umbrales.barrido_cuota_minima_s,
                        umbrales.barrido_presupuesto_s)
        self.assertNotIn("barrido_presupuesto_s", umbrales.POR_DEFECTO)
        # Valores aprobados por el dueño 2026-11-26 05:3x.
        self.assertEqual(umbrales.barrido_presupuesto_s, 300)
        self.assertEqual(umbrales.barrido_cuota_minima_s, 60)

    def test_tres_proyectos_el_primero_falla_y_los_otros_igual_se_barren(self):
        repos = ["/r/a", "/r/b", "/r/c"]
        corridos = []

        def correr(argv, timeout):
            corridos.append((argv[-1], timeout))
            if argv[-1] == repos[0]:
                raise RuntimeError("pasada colgada")

        salidas = barrido_maquina.barrer_maquina(
            repos, tiene=lambda r: True, raiz=self.raiz_de, correr=correr,
            reloj=Reloj())
        self.assertEqual([r for r, _ in corridos], repos)
        self.assertTrue(any("error" in s for s in salidas), salidas)
        root = self.raiz_de(repos[0])
        self.assertTrue(os.path.isfile(os.path.join(root, ".wakes.log")))
        with open(os.path.join(os.path.dirname(root), ".sesiones",
                               "costo-fondo.jsonl"), encoding="utf-8") as f:
            filas = [json.loads(linea) for linea in f if linea.strip()]
        self.assertTrue(any(f["tarea"] == "sweep" and "error" in f["resultado"]
                            for f in filas), filas)

    def test_solo_un_proyecto_con_trabajo_recibe_p_completo(self):
        timeouts = []

        def correr(argv, timeout):
            timeouts.append(timeout)

        barrido_maquina.barrer_maquina(
            ["/r/a", "/r/b"], tiene=lambda r: r == "/r/a", raiz=self.raiz_de,
            correr=correr, reloj=Reloj(), presupuesto=300, minimo=60)
        self.assertEqual(timeouts, [300])

    def test_proyecto_sin_trabajo_no_lanza_hijo(self):
        def correr(argv, timeout):
            self.fail("un proyecto sin trabajo no debe lanzar hijo")

        salidas = barrido_maquina.barrer_maquina(
            ["/r/a", "/r/b"], tiene=lambda r: r == "/r/a", raiz=self.raiz_de,
            correr=correr, reloj=Reloj())
        self.assertEqual(len(salidas), 1)

    def test_hijo_que_excede_su_cuota_se_corta_y_el_siguiente_entra_en_p(self):
        repos = ["/r/a", "/r/b"]
        reloj = Reloj()
        timeouts = []

        def correr(argv, timeout):
            timeouts.append(timeout)
            reloj.avanza(timeout)
            if argv[-1] == repos[0]:
                raise TimeoutError("venció la cuota")

        barrido_maquina.barrer_maquina(
            repos, tiene=lambda r: True, raiz=self.raiz_de, correr=correr,
            reloj=reloj, presupuesto=300, minimo=60)
        self.assertEqual(timeouts, [150, 150])
        self.assertTrue(all(t <= 300 for t in timeouts))

    def test_dos_pasadas_seguidas_empiezan_por_proyectos_distintos(self):
        repos = ["/r/a", "/r/b"]
        for i, repo in enumerate(repos):
            marca = os.path.join(self.raiz_de(repo), barrido.BARRIDO_MARCA)
            open(marca, "w").close()
            momento = 1000.0 + i * 1000.0
            os.utime(marca, (momento, momento))

        vistos = []

        def correr(argv, timeout):
            vistos.append(argv[-1])

        barrido_maquina.barrer_maquina(
            repos, tiene=lambda r: True, raiz=self.raiz_de, correr=correr,
            reloj=Reloj(3000.0))
        barrido_maquina.barrer_maquina(
            repos, tiene=lambda r: True, raiz=self.raiz_de, correr=correr,
            reloj=Reloj(4000.0))
        self.assertEqual(vistos, repos + list(reversed(repos)))

    def test_tiene_trabajo_es_barato_y_usa_la_regla_de_fondo_sub10(self):
        root = self.raiz_de("/r/a")
        with open(os.path.join(root, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-a", "harness": "opencode"}}, f)
        self.assertFalse(barrido_maquina.tiene_trabajo(
            "/r/a", root=root, debe=lambda _root, pm: False))
        self.assertTrue(barrido_maquina.tiene_trabajo(
            "/r/a", root=root, debe=lambda _root, pm: pm == "PM-a"))
        with open(os.path.join(root, ".correo-PM-a"), "w", encoding="utf-8") as f:
            f.write("")
        self.assertTrue(barrido_maquina.tiene_trabajo(
            "/r/a", root=root, debe=lambda _root, pm: False))
        os.remove(os.path.join(root, ".correo-PM-a"))

    def test_hijo_recibe_la_cuota_como_timeout(self):
        vistos = []

        def correr(argv, timeout):
            vistos.append((argv, timeout))

        barrido_maquina.barrer_en_hijo(
            "/r/a", 42, root=self.raiz_de("/r/a"), correr=correr, reloj=Reloj())
        self.assertEqual(vistos[0][1], 42)
        self.assertEqual(vistos[0][0][-1], "/r/a")

    def test_main_dobla_subprocess_run_y_pasa_el_timeout(self):
        """El doble de `subprocess.run` ve la cuota, sin lanzar procesos."""
        with (mock.patch.object(barrido_maquina, "tiene_trabajo",
                                return_value=True),
              mock.patch.object(barrido_maquina.wake_nucleo, "mailbox_root",
                                side_effect=self.raiz_de),
              mock.patch.object(barrido_maquina.subprocess, "run") as corrio,
              contextlib.redirect_stdout(io.StringIO())):
            rc = barrido.main(["/r/a", "/r/b"])
        self.assertEqual(rc, 0)
        timeouts = [llamada.kwargs["timeout"] for llamada in corrio.call_args_list]
        self.assertEqual(len(timeouts), 2)
        self.assertTrue(all(0 < t <= 300 for t in timeouts), timeouts)

    def test_main_con_un_solo_repo_no_filtra_y_barra(self):
        """Un solo repo se barre aunque no tenga trabajo (check y archivo)."""
        with (mock.patch.object(barrido_maquina, "tiene_trabajo",
                                return_value=False) as decide,
              mock.patch.object(barrido_maquina.wake_nucleo, "mailbox_root",
                                side_effect=self.raiz_de),
              mock.patch.object(barrido, "barrer", return_value=["ok"]) as barre,
              contextlib.redirect_stdout(io.StringIO())):
            rc = barrido.main(["/r/a"])
        self.assertEqual(rc, 0)
        decide.assert_not_called()
        barre.assert_called_once_with("/r/a")

    def test_la_logica_vive_en_el_modulo_nuevo_y_barrido_no_crece(self):
        """Candado de la decisión del dueño: deuda R5 no sube (barrido ≤ 983)."""
        self.assertFalse(hasattr(barrido, "barrer_maquina"))
        self.assertTrue(hasattr(barrido_maquina, "barrer_maquina"))
        with open(barrido.__file__, encoding="utf-8") as f:
            self.assertLessEqual(len(f.read().splitlines()), 983)


if __name__ == "__main__":
    unittest.main()
