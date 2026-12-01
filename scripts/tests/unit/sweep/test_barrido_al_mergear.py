#!/usr/bin/env python3
"""BARRIDO-AL-MERGEAR: el barrido completo se dispara al cerrar cada merge.

Candados 1-8. Solo dobles: ni un proceso real, ni red, ni `sleep`. Para el
evento se dobla `proyectos.suelto`; la generación se ejerce venciendo
`gestion.en_suite` con `popen` doble, como en `test_eventos_sin_reloj.py`.
"""
import contextlib
import json
import os
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

import sweep.sweep as barrido  # noqa: E402
import sweep.machine_sweep as barrido_maquina  # noqa: E402
import core.consumer as consumidor  # noqa: E402
import messaging.state_notices as estado_avisos  # noqa: E402
import core.config as gestion  # noqa: E402
import dist.install as install  # noqa: E402
import core.projects as proyectos  # noqa: E402
import cli.relay as relay  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from core import paths  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        self.repo = os.path.join(self.tmp.name, "app")
        os.makedirs(self.repo)
        self.llamadas = []

    def _close(self, root, request_id, sha, db_path, synchronize=False):
        self.llamadas.append(("close",))
        return {"status": "closed", "despliegue": {"estado": "ok"}}

    def _enviar(self, root, clase, modulo, *, texto, pm=None, **kw):
        self.llamadas.append(("enviar", texto, pm))

    def _suelto(self, modulo, raiz):
        self.llamadas.append(("suelto", modulo, raiz))

    def sueltos(self):
        return [c for c in self.llamadas if c[0] == "suelto"]

    def parches_cierre(self):
        """Ningún test de merge crea `.consumidores/` ni imprime «raíz inválida»."""
        pila = contextlib.ExitStack()
        self.addCleanup(pila.close)
        pila.enter_context(mock.patch.object(dw_cierre, "close", side_effect=self._close))
        pila.enter_context(mock.patch.object(ruteo, "enviar", side_effect=self._enviar))
        pila.enter_context(mock.patch.object(proyectos, "suelto", side_effect=self._suelto))
        return pila

    def cierre_pedido(self, status="delivered"):
        pid = "T-1--PM-x--001"
        data = {"id": pid, "status": status, "pr_head": "abc"}
        entry = {"id": pid, "pm": "PM-x"}
        return dw_cierre.cerrar_merge_pedido(
            self.root, pid, entry, data, 7, "m" * 40, "db-falsa")

    def log_consumidor(self):
        return Path(consumidor.ruta(self.root, "barrido_maquina", "log")).read_text(
            encoding="utf-8")


class DisparoMergeTest(Base):
    def test_01_cierre_pedido_dispara_una_vez_inclusive_en_reintento(self):
        self.parches_cierre()
        for status in ("delivered", "closed"):
            with self.subTest(status=status):
                self.llamadas.clear()
                result = self.cierre_pedido(status)
                self.assertEqual(result["status"], "closed")
                self.assertEqual(self.sueltos(),
                                 [("suelto", "barrido_maquina", self.root)])
                if status == "delivered":
                    avisos = [c[1] for c in self.llamadas if c[0] == "enviar"]
                    self.assertEqual(len(avisos), 1)
                    self.assertIn("integrado", avisos[0])

    def test_02_cierre_linea_dispara_solo_con_entradas(self):
        self.parches_cierre()
        result = {"cerrados": ["T-1"], "sin_integrar": []}
        dw_cierre._cerrar_merge_linea(
            self.root, "LINEA", [], result, ["T-1"], 7, "m" * 40)
        self.assertEqual(self.sueltos(), [])
        entradas = [({"pm": "PM-x"}, {"pr_head": "abc"})]
        dw_cierre._cerrar_merge_linea(
            self.root, "LINEA", entradas, result, ["T-1"], 7, "m" * 40)
        self.assertEqual(self.sueltos(), [("suelto", "barrido_maquina", self.root)])

    def test_03_atajo_ya_mergeada_dispara_una_vez(self):
        self.parches_cierre()
        recibo = Path(self.tmp.name) / "recibo.json"
        recibo.write_text(json.dumps({"pr": 7, "pr_head": "abc",
                                      "status": "delivered"}), encoding="utf-8")
        entry = {"id": "T-1--PM-x--001", "pm": "PM-x", "project": self.repo}
        with (mock.patch.object(dw_cierre, "_entry", return_value=entry),
              mock.patch.object(dw_cierre, "receipt", return_value=recibo),
              mock.patch.object(dw_cierre.pr_mergeada, "_puerta_mergear",
                                return_value="m" * 40),
              mock.patch.object(dw_cierre, "_registrar_candados_ok")):
            dw_cierre.mergear(self.root, entry["id"], None, "db-falsa")
        self.assertEqual(self.sueltos(), [("suelto", "barrido_maquina", self.root)])

    def test_04_la_skill_se_instala_antes_del_disparo(self):
        self.parches_cierre()

        def skill(*args, **kwargs):
            self.llamadas.append(("skill",))
            return "abc"

        class Candado:
            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

        with (mock.patch.object(dw_cierre.fila_merge, "traer_main", return_value="main"),
              mock.patch.object(dw_cierre, "_candados_borrados"),
              mock.patch.object(dw_cierre, "_exigir_frontera"),
              mock.patch.object(dw_cierre.fila_merge, "fusion", return_value="fusion"),
              mock.patch.object(dw_cierre, "gate"),
              mock.patch.object(dw_cierre.pr_mergeada, "_vista_pr",
                                return_value={"headRefOid": "abc"}),
              mock.patch.object(dw_cierre.fila_merge, "candado", return_value=Candado()),
              mock.patch.object(dw_cierre.fila_merge, "empujar"),
              mock.patch.object(dw_cierre.fila_merge, "confirmar"),
              mock.patch.object(dw_cierre, "_actualizar_skill_instalada",
                                side_effect=skill)):
            dw_cierre._ejecutar_merge(
                self.repo, 7, "abc", post_merge={"root": self.root, "pm": "PM-x"})
        self.cierre_pedido()
        orden = [c[0] for c in self.llamadas]
        try:
            i_skill = orden.index("skill")
            i_suelto = orden.index("suelto")
        except ValueError as exc:
            self.fail(f"sin el consumidor barrido_maquina / _barrido_tras_merge que agrega el PR: {exc}")
        self.assertLess(i_skill, i_suelto)

    def test_05_el_barrido_nunca_tumba_el_merge(self):
        self.parches_cierre()
        with (mock.patch.object(dw_cierre, "close",
                                side_effect=ValueError("cierre pendiente")),
              self.assertRaises(ValueError) as ctx):
            self.cierre_pedido()
        self.assertIn("cierre pendiente", str(ctx.exception))
        self.assertEqual(self.sueltos(), [])

        self.llamadas.clear()
        with mock.patch.object(proyectos, "suelto", side_effect=RuntimeError("sin relay")):
            result = self.cierre_pedido()
        self.assertEqual(result["status"], "closed")
        self.assertTrue(any(c[0] == "enviar" for c in self.llamadas))


class ConsumidorTest(Base):
    def parches_main(self, barrer):
        pila = contextlib.ExitStack()
        self.addCleanup(pila.close)
        pila.enter_context(mock.patch.object(
            barrido_maquina.estado_avisos, "repo_de", return_value=self.repo))
        pila.enter_context(mock.patch.object(barrido, "barrer", side_effect=barrer))
        pila.enter_context(mock.patch.object(barrido, "marcar_barrido"))
        pila.enter_context(mock.patch.object(proyectos, "suelto", side_effect=self._suelto))
        return pila

    def test_06_no_pasa_por_la_cadencia_de_kick(self):
        marca = os.path.join(self.root, barrido.BARRIDO_MARCA)
        Path(marca).write_text("", encoding="utf-8")
        ahora = time.time()
        os.utime(marca, (ahora, ahora))
        barre = mock.Mock(return_value=[])
        self.parches_main(barre)
        self.assertEqual(barrido_maquina.main([self.root]), 0)
        barre.assert_called_once_with(self.repo)
        self.assertEqual(self.sueltos(), [])
        filas = list(Path(self.tmp.name).rglob("costo-fondo.jsonl"))
        self.assertEqual(len(filas), 1)
        fila = json.loads(filas[0].read_text(encoding="utf-8").splitlines()[-1])
        self.assertEqual(fila["tarea"], "sweep")
        self.assertEqual(fila["resultado"], "hizo: tras-merge")
        for campo in ("duracion_ms", "cpu_ms", "rss_max_mb"):
            self.assertIn(campo, fila)

    def test_06b_la_pasada_tras_merge_sincroniza_el_status(self):
        import board.status as status
        sincronizados = []
        self.parches_main(mock.Mock(return_value=[]))
        with mock.patch.object(status, "sincronizar",
                               side_effect=lambda gr: sincronizados.append(gr) or []):
            self.assertEqual(barrido_maquina.main([self.root]), 0)
        self.assertEqual([os.path.realpath(g) for g in sincronizados],
                         [os.path.dirname(os.path.realpath(self.root))])
        sincronizados.clear()
        self.parches_main(mock.Mock(return_value=["x: otro barrido en curso, se omite este"]))
        with mock.patch.object(status, "sincronizar",
                               side_effect=lambda gr: sincronizados.append(gr) or []):
            self.assertEqual(barrido_maquina.main([self.root]), 0)
        self.assertEqual(sincronizados, [])

    def test_07_dos_eventos_durante_la_pasada_relanzan_una_sola_vez(self):
        lanzados = []

        def barrer(repo):
            for _ in range(2):
                with mock.patch.object(gestion, "en_suite", return_value=False):
                    consumidor.asegurar(
                        "barrido_maquina", self.root, ["cmd"],
                        popen=lambda *a, **k: lanzados.append(1))
            return []

        self.parches_main(barrer)
        self.assertEqual(barrido_maquina.main([self.root]), 0)
        self.assertEqual(lanzados, [])  # el dueño vigente no lanza hijos
        self.assertEqual(self.sueltos(),
                         [("suelto", "barrido_maquina", os.path.realpath(self.root))])
        self.assertEqual(self.log_consumidor().count("relanza 0→2"), 1)
        self.assertNotIn("tope", self.log_consumidor())

    def test_07_sin_eventos_no_hay_relanzamiento(self):
        self.parches_main(lambda repo: [])
        self.assertEqual(barrido_maquina.main([self.root]), 0)
        self.assertEqual(self.sueltos(), [])
        self.assertNotIn("relanza", self.log_consumidor())

    def test_07_cinco_pasadas_sin_avance_igual_relanza(self):
        consumidor._numero(consumidor.ruta(self.root, "barrido_maquina", "sin"), 5)
        self.assertEqual(umbrales.barrido_presupuesto_s, 300)

        def barrer(repo):
            with mock.patch.object(gestion, "en_suite", return_value=False):
                consumidor.asegurar("barrido_maquina", self.root, ["cmd"],
                                    popen=lambda *a, **k: None)
            return []

        self.parches_main(barrer)
        self.assertEqual(barrido_maquina.main([self.root]), 0)
        self.assertEqual(self.sueltos(),
                         [("suelto", "barrido_maquina", os.path.realpath(self.root))])
        self.assertIn("relanza 0→1", self.log_consumidor())
        self.assertNotIn("tope", self.log_consumidor())

    def test_08_codigo_de_dev_se_niega_y_el_evento_cita_la_skill_instalada(self):
        barre = mock.Mock()
        self.parches_main(barre)
        with (mock.patch.object(consumidor, "worktree_de_dev", return_value="/dev/wt"),
              mock.patch.object(gestion, "en_suite", return_value=False)):
            self.assertEqual(barrido_maquina.main([self.root]), 0)
        barre.assert_not_called()
        self.assertIn("negado: código de worktree de dev", self.log_consumidor())

        base = Path(self.tmp.name) / "casa"
        instantanea = base / "skill" / "abc123456789" / "scripts/cli/relay.py"
        instalada = Path(self.tmp.name) / "skills" / "scrum-kanban-agents" / "scripts/cli/relay.py"
        for archivo in (instantanea, instalada):
            archivo.parent.mkdir(parents=True, exist_ok=True)
            archivo.write_text("", encoding="utf-8")
        with (mock.patch.object(paths, "ruta_vieja", return_value=instantanea),
              mock.patch.object(proyectos, "base", return_value=str(base)),
              # CORTE-CAPAS-CORE: `skill_dir` ya vive en `core.paths`.
              mock.patch.object(paths, "skill_dir", return_value=instalada.parent.parent),
              mock.patch.object(consumidor, "worktree_de_dev",
                                side_effect=lambda p: "/dev/wt" if str(p) == str(instantanea) else None)):
            argv = relay.invoca_consumidor("barrido_maquina", self.root)
        self.assertEqual(argv[1], str(instalada))


if __name__ == "__main__":
    unittest.main()
