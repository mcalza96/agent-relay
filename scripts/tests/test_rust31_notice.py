"""RUST-31-RUTEO-IDENTIDAD: ruteo, autorización e identidad como capacidad tipada.

Los puentes (`routing`, `to_owner`, `resuelto`, `mailbox.pedir`) delegan las
decisiones puras en `relay notice`; `authorization.py`, `identity.py` e
`in_progress.py` ya no existen. En la base sin el ticket este archivo falla
por aserción (puente ausente, módulos presentes), nunca por import.
"""
from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

RAIZ = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(RAIZ))

import tests  # noqa: E402,F401 — aísla reloj, turno y procesos
from tests.integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.resuelto as resuelto  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import messaging.to_owner as al_dueno  # noqa: E402


@integracion
@lento("20 subprocesos reales del binario notice; no caben en el presupuesto por test")
class PuenteNoticeTest(unittest.TestCase):
    def test_puentes_delegan_en_notice(self):
        for modulo in (ruteo, al_dueno, resuelto):
            fuente = Path(modulo.__file__).read_text(encoding="utf-8")
            self.assertIn('llamar("notice"', fuente,
                          f"{modulo.__name__} debe delegar en `relay notice`")

    def test_modulos_borrados_no_existen(self):
        for nombre in ("messaging.authorization", "messaging.identity",
                       "messaging.in_progress"):
            self.assertIsNone(importlib.util.find_spec(nombre),
                              f"{nombre} debió borrarse (RUST-31, D-228)")

    def test_tabla_tiene_ocho_clases(self):
        filas = inbox._notice({"op": "ruteo.tabla"})["filas"]
        self.assertEqual(
            [(f["clase"], f["rol"], f["modo"]) for f in filas],
            [("firma", "firma", "buzon-despierta"),
             ("autorizacion", "tecnica", "buzon-despierta"),
             ("decision", "po", "buzon-despierta"),
             ("al-dueno", "al-dueno", "buzon-despierta"),
             ("tecnico", "pm", "buzon-despierta"),
             ("resultado", "pm", "buzon-silencioso"),
             ("estado", "po", "consultable"),
             ("bloqueo", "po", "buzon-despierta")])

    def test_validar_clase_falla_antes_de_escribir(self):
        with self.assertRaises(ValueError):
            ruteo.validar_clase("aviso")
        with self.assertRaises(ValueError):
            ruteo.modo_de("aviso")
        self.assertFalse(ruteo.despierta_por_modo("aviso"))
        self.assertFalse(ruteo.despierta_por_modo(None))
        self.assertTrue(ruteo.despierta_por_modo("bloqueo"))
        self.assertFalse(ruteo.despierta_por_modo("resultado"))

    def test_rechazo_ensena_como_corregir(self):
        pedir = getattr(inbox, "pedir", None)
        self.assertTrue(callable(pedir), "mailbox.pedir must exist (RUST-31 bridge)")
        with self.assertRaisesRegex(ValueError, "frontera.txt"):
            pedir("/no/existe", "tope", "AX-1", "subir el tope", "PM-x")
        with self.assertRaisesRegex(ValueError, "rutas completas"):
            pedir("/no/existe", "files", "AX-1", "sin rutas", "PM-x")
        with self.assertRaisesRegex(ValueError, "desconocido"):
            pedir("/no/existe", "otro", "AX-1", "x", "PM-x")

    def test_pregunta_fuera_de_codigo(self):
        self.assertTrue(al_dueno.es_pregunta("¿puedes firmarlo?"))
        self.assertFalse(al_dueno.es_pregunta("`git status ??` sin cambios"))
        self.assertFalse(al_dueno.es_pregunta('"¿seguro?" citado'))
        self.assertEqual(al_dueno.etiqueta(
            type("M", (), {"text": "[bloqueo] x"})()), "bloqueo")
        self.assertIsNone(al_dueno.etiqueta(
            type("M", (), {"text": "cita [bloqueo] x"})()))

    def test_referencia_primera_consultable(self):
        ref = inbox._notice({"op": "resuelto.referencia",
                             "texto": "[pr:owner/repo#12@abc1234] listo"})["referencia"]
        self.assertEqual(ref, {"pr": {"repo": "owner/repo", "num": 12, "sha": "abc1234"}})
        self.assertIsNone(inbox._notice(
            {"op": "resuelto.referencia", "texto": "sin referencia"})["referencia"])

    def test_hecho_en_curso_sin_ligazon_no_bloquea(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertIsNone(resuelto.hecho_en_curso("solo nombra ZZ-1",
                                                     "2026-12-01 12:00 +0000",
                                                     root=str(tmp)))

    def test_identidad_por_registro_fail_closed(self):
        salida = inbox._notice({"op": "identidad.desde_sesion", "sesion": "ses_1",
                                "reclamos": ["PM-x"], "registro": {}})["estado"]
        self.assertEqual(salida, "ajena")
        self.assertEqual(inbox.plain("PM-auditoría"), "PM-auditoria")


if __name__ == "__main__":
    unittest.main()
