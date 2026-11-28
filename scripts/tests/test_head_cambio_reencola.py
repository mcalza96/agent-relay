"""Candados HEAD-CAMBIO-REENCOLA: un registro con foto vieja se reemplaza solo.

Cola en un tmp; `pull_identity`, `register_pr`, `_arbol` y `removed_net` son
dobles. Sin procesos ni `sleep`.
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import candados  # noqa: E402
import gate_cola  # noqa: E402
import gate_transitorio  # noqa: E402
import pr_watch  # noqa: E402
import umbrales  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
import test_gate_cola  # noqa: E402

VIEJO, NUEVO = "a" * 40, "b" * 40
PEDIDO = "T--PM--1"
DETALLE_PEDIDO = "el pedido cambió durante el gate; revisa y repite registrar-pr; no se registra"
DETALLE_HEAD = "el head del PR #7 cambió durante el gate (aaaaaaaaaaaa → bbbbbbbbbbbb); repite registrar-pr"


class Base(test_gate_cola.ColaBase):
    def setUp(self):
        super().setUp()
        self.head = VIEJO
        self.llamadas = []
        self.arbol = lambda p, s: "t1"
        self.neto = lambda r, b, h: []
        self.rechazo = None
        for p in (
            mock.patch.object(pr_watch, "pull_identity", lambda *a, **k: {"pr_head": self.head}),
            mock.patch.object(dw_registro, "register_pr", self._register_pr),
            mock.patch.object(gate_transitorio, "_arbol", lambda p, s: self.arbol(p, s)),
            mock.patch.object(candados, "removed_net", lambda r, b, h: self.neto(r, b, h)),
            mock.patch("subprocess.run"),
            mock.patch.object(gate_cola.ruteo, "enviar", return_value="M-1"),
        ):
            p.start()
            self.addCleanup(p.stop)
        self.enviar = gate_cola.ruteo.enviar

    def _register_pr(self, root, rid, pr, sha, **firmas):
        self.llamadas.append((sha, firmas))
        if self.rechazo:
            raise ValueError(self.rechazo)
        nuevo = gate_cola.encolar(self.project, sha=sha, tipo="registro", etapa=None,
                                  pr=pr, root=root, request_id=rid, quien="PM-x")
        return {"id": rid, "status": "gate-encolado", "gate_pedido": nuevo["id"]}

    def fila(self, estado, detalle="", sha=VIEJO, **extra):
        p = gate_cola.encolar(self.project, sha=sha, tipo="registro", etapa=None, pr=7,
                              root="/r", request_id=PEDIDO, gate_base="origin/main", **extra)
        gate_cola._terminar(self.gest, p["id"], estado, {"detalle": detalle} if detalle else None)
        return next(x for x in gate_cola._leer(self.gest) if x["id"] == p["id"])

    def filas(self):
        return gate_cola._leer(self.gest)


class ReemplazoTest(Base):
    def test_pedido_cambio_se_reemplaza_en_el_mismo_head(self):
        f = self.fila("error", DETALLE_PEDIDO)
        nuevo = gate_transitorio.reintentar(self.gest, f)
        self.assertEqual(nuevo["sha"], VIEJO)
        self.assertEqual(nuevo["reencolado_de"], f["id"])
        self.assertEqual(nuevo["reintentos"], 1)
        self.assertEqual(self.filas()[0]["estado"], "error")

    def test_head_cambio_se_reemplaza_en_el_head_vigente(self):
        f = self.fila("error", DETALLE_HEAD)
        self.head = NUEVO
        nuevo = gate_transitorio.reintentar(self.gest, f)
        self.assertEqual(nuevo["sha"], NUEVO)
        self.assertEqual(self.llamadas[0][0], NUEVO)

    def test_mismo_arbol_reusa_el_gate_y_no_corre_suite(self):
        f = self.fila("error", DETALLE_HEAD)
        self.head = NUEVO
        listo = {"id": PEDIDO, "status": "registrado"}
        with mock.patch.object(dw_registro, "register_pr", return_value=listo):
            res = gate_transitorio.reintentar(self.gest, f)
        self.assertEqual(res, listo)
        self.assertNotIn("encolado", [x["estado"] for x in self.filas()])

    def test_mismo_head_conserva_las_tres_firmas(self):
        f = self.fila("error", DETALLE_PEDIDO, data={"candados_ok": "motivo"},
                      excepcion="sin-rojo", estado_ok="ack")
        gate_transitorio.reintentar(self.gest, f)
        self.assertEqual(self.llamadas[0][1],
                         {"candados_ok": "motivo", "sin_rojo": "sin-rojo", "estado_ok": "ack"})

    def _head_nuevo(self, arbol_distinto=True):
        f = self.fila("error", DETALLE_HEAD, data={"candados_ok": "motivo"},
                      excepcion="sin-rojo", estado_ok="ack")
        self.head = NUEVO
        if arbol_distinto:
            self.arbol = lambda p, s: "t1" if s == VIEJO else "t2"
        return f

    def test_head_nuevo_con_candados_iguales_conserva_candados_ok(self):
        f = self._head_nuevo()
        self.neto = lambda r, b, h: [(h, "tests/x.py", "assert 1")]
        gate_transitorio.reintentar(self.gest, f)
        self.assertEqual(self.llamadas[0][1],
                         {"candados_ok": "motivo", "sin_rojo": None, "estado_ok": None})

    def test_head_nuevo_con_candados_distintos_no_conserva(self):
        f = self._head_nuevo()
        self.neto = lambda r, b, h: [(h, "tests/x.py", "assert 1")] if h == VIEJO else []
        gate_transitorio.reintentar(self.gest, f)
        self.assertIsNone(self.llamadas[0][1]["candados_ok"])

    def test_removed_net_falla_y_no_conserva(self):
        f = self._head_nuevo()

        def falla(*a):
            raise OSError("sin git")
        self.neto = falla
        gate_transitorio.reintentar(self.gest, f)
        self.assertEqual(self.llamadas[0][1],
                         {"candados_ok": None, "sin_rojo": None, "estado_ok": None})

    def test_arbol_incalculable_se_trata_como_distinto(self):
        f = self._head_nuevo(arbol_distinto=False)

        def falla(p, s):
            raise ValueError("objeto ausente")
        self.arbol = falla
        self.neto = lambda r, b, h: [] if h == VIEJO else [(h, "x", "y")]
        gate_transitorio.reintentar(self.gest, f)
        self.assertIsNone(self.llamadas[0][1]["sin_rojo"])
        self.assertIsNone(self.llamadas[0][1]["candados_ok"])


class TopeYRechazoTest(Base):
    def test_tope_agotado_devuelve_none(self):
        f = self.fila("error", DETALLE_PEDIDO, reintentos=umbrales.registro_foto_vieja_max)
        antes = len(self.filas())
        self.assertIsNone(gate_transitorio.reintentar(self.gest, f))
        self.assertEqual(len(self.filas()), antes)
        self.assertEqual(self.llamadas, [])

    def test_tope_sale_de_umbrales(self):
        self.assertEqual(umbrales.registro_foto_vieja_max, 2)
        fuente = Path(gate_transitorio.__file__).read_text(encoding="utf-8")
        self.assertIn("umbrales.registro_foto_vieja_max", fuente)
        self.assertNotIn("max = 2", fuente)
        self.assertNotIn(">= 2", fuente)

    def test_rechazo_de_register_pr_devuelve_none_con_motivo(self):
        f = self.fila("error", DETALLE_PEDIDO)
        self.rechazo = "solapa archivos con el PR #9"
        self.assertIsNone(gate_transitorio.reintentar(self.gest, f))
        self.assertIn("solapa", self.filas()[0]["detalle"])
        self.assertIn(DETALLE_PEDIDO, self.filas()[0]["detalle"])


class InterrumpidoTest(Base):
    def test_interrumpido_con_otro_registro_vivo_no_copia(self):
        viejo = self.fila("interrumpido")
        vivo = gate_cola.encolar(self.project, sha=NUEVO, tipo="registro", etapa=None, pr=7,
                                 root="/r", request_id=PEDIDO)
        self.head = NUEVO
        n = len(self.filas())
        res = gate_transitorio.reintentar(self.gest, viejo)
        self.assertEqual(res["id"], vivo["id"])
        self.assertEqual(len(self.filas()), n)

    def test_interrumpido_con_head_movido_va_al_head_vigente(self):
        viejo = self.fila("interrumpido")
        self.head = NUEVO
        nuevo = gate_transitorio.reintentar(self.gest, viejo)
        self.assertEqual(nuevo["sha"], NUEVO)
        self.assertEqual(nuevo["reencolado_de"], viejo["id"])

    def test_entrega_interrumpida_se_copia_como_antes(self):
        p = gate_cola.encolar(self.project, sha="c" * 40, tipo="entrega", etapa="entrega", root="/r")
        gate_cola._terminar(self.gest, p["id"], "interrumpido")
        nuevo = gate_transitorio.reintentar(self.gest, gate_cola._leer(self.gest)[0])
        self.assertEqual(nuevo["sha"], "c" * 40)
        self.assertEqual(nuevo["reintentos"], 1)
        self.assertEqual(self.llamadas, [])

    def test_interrumpido_sin_mover_head_se_copia(self):
        viejo = self.fila("interrumpido")
        nuevo = gate_transitorio.reintentar(self.gest, viejo)
        self.assertEqual(nuevo["sha"], VIEJO)
        self.assertEqual(self.llamadas, [])


class GuardasTest(Base):
    def test_error_comun_no_se_reintenta(self):
        self.assertIsNone(gate_transitorio.reintentar(self.gest, self.fila("error", "fallo cualquiera")))

    def test_rojo_no_se_reintenta(self):
        self.assertIsNone(gate_transitorio.reintentar(self.gest, self.fila("rojo", DETALLE_PEDIDO)))


class DrenarTest(Base):
    def test_drenar_no_avisa_en_el_reemplazo_y_avisa_una_vez_al_agotar(self):
        self._hijo.stop()
        self.addCleanup(self._hijo.start)
        avisos = []  # mensajes enviados al arrancar cada corrida del hijo

        def hijo(g, p):
            avisos.append(self.enviar.call_count)
            return "error", DETALLE_PEDIDO

        with mock.patch.object(gate_cola, "_correr_hijo", side_effect=hijo):
            gate_cola.encolar(self.project, sha=VIEJO, tipo="registro", etapa=None, pr=7,
                              root="/r", request_id=PEDIDO, quien="PM-x")
            gate_cola.avanzar(self.gest)  # drena la cadena entera: original + reemplazos
        self.assertEqual(avisos, [0, 0, 0])  # el reemplazo no avisa a nadie
        self.assertEqual(self.enviar.call_count, 1)  # un solo aviso al agotar el tope
        self.assertEqual(len(self.filas()), umbrales.registro_foto_vieja_max + 1)


class CompletarTest(unittest.TestCase):
    """`completar` compara solo lo gateado; el resto del recibo puede cambiar."""

    def _completar(self, cambio):
        nulos = {k: None for k in ("project", "branch", "base", "gestion", "directory", "session")}
        base = {"id": "T", "status": "delivered", "pr": 7, "pr_head": VIEJO, "commit": VIEJO, **nulos}
        entry = {"id": "T", **nulos}
        with tempfile.TemporaryDirectory() as d:
            ruta = Path(d) / "T.json"
            ruta.write_text(json.dumps({**base, **cambio}))
            with mock.patch.object(dw_registro, "_entry", return_value=entry), \
                 mock.patch.object(dw_registro, "receipt", return_value=ruta), \
                 mock.patch.object(dw_registro, "_pedidos_de_pr", return_value=[]), \
                 mock.patch.object(dw_registro, "transicionar",
                                   return_value={"cupo_despliegues": 0}) as tr, \
                 mock.patch.object(dw_registro, "_avisar_pr_al_po", return_value=None), \
                 mock.patch("despliegue.aviso", return_value=""), \
                 mock.patch("dw.aprobaciones.merge_si_cumple", return_value=None):
                dw_registro.completar("/r", "T", pr=7, observado={"pr_head": VIEJO}, data=base,
                                      reciente={"pr_head": VIEJO}, base="m", cupo=0,
                                      cambia_matriz=False)
            return tr

    def test_escritura_ajena_no_invalida_foto(self):
        self._completar({"candados_ok": "motivo", "marca": 1}).assert_called_once()

    def test_cambio_de_head_si_invalida_foto(self):
        with self.assertRaisesRegex(ValueError, "el pedido cambió durante el gate"):
            self._completar({"pr_head": NUEVO})


if __name__ == "__main__":
    unittest.main()
