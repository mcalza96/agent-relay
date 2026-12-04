#!/usr/bin/env python3
"""PREGUNTA-EN-CODIGO (M-6318): `?` en código/comillas o `??` de git status no es pregunta.

Un `?? bin/` citado entre backticks en un [encargo] del asistente contó como
pregunta y el check escaló. El arreglo es un único predicado en `to_owner`
(`es_pregunta`), usado por `exigente` y por `routing.reclasificar_entrada`: el
`?` real fuera de código sigue contando. Buzones reales en un TemporaryDirectory,
despertar doblado, sin red ni login. En la base sin el fix los tres casos fallan
por aserción, nunca por error de import.

Cada caso es semilla del ticket Rust equivalente `RUST-PREGUNTA-EN-CODIGO`
(regla de migración M-2792).
"""
from __future__ import annotations

import datetime
import os
import tempfile
import unittest
from unittest import mock

import core.roles as roles
import messaging.mailbox as inbox
import messaging.routing as ruteo
import messaging.to_owner as al_dueno

FECHA = "2026-12-03 10:00 -0300"
CORTE = "2026-12-03 00:00 -0300"
HEAD = "| Id | From | Sent | Message | Read |\n"


class PreguntaEnCodigoTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="pregunta-en-codigo-")
        self.addCleanup(temporal.cleanup)
        self.root = os.path.join(temporal.name, "inbox")
        os.makedirs(self.root)
        for buzon in ("claude", "PM-urgencias"):
            with open(os.path.join(self.root, f"{buzon}.md"), "w", encoding="utf-8") as f:
                f.write(f"[Inbox {buzon}]\n\n{HEAD}")
        suelto = mock.patch.object(inbox.proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)

    def encargo(self, texto: str):
        """[encargo] del asistente al PM, tal como lo escribe el check."""
        inbox.send(self.root, "PM-urgencias", "claude", texto, FECHA)
        return inbox.messages(self.root, "PM-urgencias")[-1]

    def exige(self, m) -> bool:
        return al_dueno.exigente(m, self.root, "PM-urgencias", set(), frozenset())

    def test_doble_interrogacion_de_git_status_entre_backticks_no_es_pregunta(self):
        """M-6318: `?? bin/` en un [encargo] no abre obligación ni escala."""
        m = self.encargo("[encargo] R1 lista: `git status` da `?? bin/`; sin cambios")
        self.assertFalse(self.exige(m), m.text)
        corte = datetime.datetime.strptime(CORTE, inbox.FMT)
        pendientes = inbox.decisiones_pendientes(self.root, corte)
        self.assertNotIn(m.id, [x.id for _pm, x in pendientes], pendientes)

    def test_interrogacion_en_codigo_o_comillas_no_cuenta_la_real_si(self):
        """Un `?` en backticks, bloque o comillas no cuenta; «¿puedes…?» sí."""
        en_codigo = self.encargo("[encargo] Mira `¿cuál?` y ```¿otra?``` en el snippet")
        entre_comillas = self.encargo('[encargo] El texto dice "¿cuál?" pero no pido nada')
        real = self.encargo("[encargo] ¿puedes firmarlo?")
        self.assertFalse(self.exige(en_codigo), en_codigo.text)
        self.assertFalse(self.exige(entre_comillas), entre_comillas.text)
        self.assertTrue(self.exige(real), real.text)

    def test_un_predicado_tambien_rige_la_reclasificacion_del_bloqueo(self):
        """El [bloqueo] de PM al PO con `?` solo en código se reclasifica igual."""
        texto = "[bloqueo] espero la base: `git status` da `?? bin/`"
        reclasificado = ruteo.reclasificar_entrada(
            self.root, roles.po(self.root), "PM-urgencias", texto)
        self.assertTrue(reclasificado.startswith("[aviso] reclasificado: sin pregunta"),
                        reclasificado)


if __name__ == "__main__":
    unittest.main()
