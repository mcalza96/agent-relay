#!/usr/bin/env python3
"""AVISOS-SOLO-CON-ACCION: cada aviso va a quien debe actuar, una vez por hecho.

Causas reproducidas aquí (una por test) sobre buzones reales en un
TemporaryDirectory: sin sleep, sin subprocess real, sin red. Los dobles son
solo de `gh`/`git`, del puerto de despertar y de la lectura que se quiere
forzar a fallar. En la base sin el ticket todos los tests fallan por aserción.
"""
from __future__ import annotations

import contextlib
import datetime
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import messaging.to_owner as al_dueno
import messaging.mailbox as inbox
import messaging.routing as ruteo
import core.thresholds as umbrales
from core import records
from messaging import resuelto, store, to_owner
import board.pending as pendientes

# RUST-31: `messaging.in_progress` se borró; su única consulta vive en
# `messaging.resuelto.hecho_en_curso` (clave y evidencia en `relay notice`).

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 12, 1, 12, 0, tzinfo=TZ)
ANTES = (HOY - datetime.timedelta(minutes=45)).strftime(inbox.FMT)
VIEJO = (HOY - datetime.timedelta(days=2)).strftime(inbox.FMT)
HEAD = "| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n"


def sello(minutos):
    return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="avisos-solo-")
        self.addCleanup(tmp.cleanup)
        self.gestion = Path(tmp.name) / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir()
        (self.gestion / "epic-Z" / "tickets").mkdir(parents=True)
        for buz in ("PO", "PM-ejecutable", "claude", "dev-X"):
            (self.root / f"{buz}.md").write_text(f"[Inbox {buz}]\n\n{HEAD}", encoding="utf-8")
        (self.root / inbox.ESTADO_CHECK).write_text(
            json.dumps({"corte_arranque": sello(60)}), encoding="utf-8")
        suelto = mock.patch("core.projects.suelto", return_value=None)
        suelto.start()
        self.addCleanup(suelto.stop)

    # --- ayuda de oportunidades ---
    def fila(self, ticket, estado="open 2026-12-01", dep="-"):
        return ("epic-Z", ticket, ["", "", dep, estado, "", "", ""])

    def lanzable(self, ticket, pm="PM-ejecutable", motivo=None, files=None):
        return {"ticket": ticket, "pm": pm, "motivo": motivo,
                "files": files or ["scripts/a.py"]}

    def corrida(self, lanz, filas, estado, cupo=("", ""), today=HOY, when=None):
        sello_actual = when or HOY.strftime(inbox.FMT)
        with mock.patch("worktree.pr_watch.oportunidades_lineas_quietas", return_value=([], [])), \
                mock.patch("messaging.store.now", return_value=sello_actual):
            return inbox.oportunidades(str(self.root), str(self.gestion), today,
                                       None, estado, filas, {}, lanz, cupo)

    def mensajes(self, buzon):
        return store.messages(str(self.root), buzon)

    def encargos(self, buzon):
        return [m for m in self.mensajes(buzon) if m.text.startswith("[encargo]")]

    def po_oportunidades(self):
        return [m for m in self.mensajes("PO") if "[oportunidades]" in m.text]

    def hechos(self):
        path = self.root / ".hechos.jsonl"
        if not path.is_file():
            return []
        return [json.loads(l) for l in path.read_text(encoding="utf-8").splitlines() if l.strip()]

    def hechos_write(self, filas):
        (self.root / ".hechos.jsonl").write_text(
            "".join(json.dumps(f, ensure_ascii=False) + "\n" for f in filas), encoding="utf-8")

    # --- ayuda de hechos en curso / devolución ---
    def entrega(self, pid="P-1", *, pr=42, head="abc1234", pm="PM-ejecutable",
                veredicto="devuelve", commit="abc1234", revision_commit="abc1234"):
        (self.root / ".lanzar" / "log").write_text(
            json.dumps({"id": pid, "ticket": "ZZ-1", "pm": pm}) + "\n", encoding="utf-8")
        datos = {"id": pid, "ticket": "ZZ-1", "status": "delivered", "pr": pr,
                 "pr_repo": "mcalza96/app", "pr_head": head, "commit": commit, "pm": pm,
                 "revision": {"commit": revision_commit, "veredicto": veredicto}}
        (self.root / ".lanzar" / f"{pid}.delivery").write_text(
            json.dumps(datos), encoding="utf-8")
        viejo = HOY.timestamp() - 40 * 60
        os.utime(self.root / ".lanzar" / f"{pid}.delivery", (viejo, viejo))
        return datos

    def despierta(self, pm="PM-ejecutable", minutos=2, when=None):
        s = when or (datetime.datetime.now().astimezone()
                     - datetime.timedelta(minutes=minutos)).strftime("%Y-%m-%d %H:%M %z")
        with open(self.root / ".wakes.log", "a", encoding="utf-8") as f:
            f.write(f"{s} {pm} woke sid-1 for M-1\n")

    def referencia(self, texto, when=ANTES, buzon="PO"):
        return inbox.send(str(self.root), buzon, "check", texto, when, clase="decision")


class OportunidadesDestino(Base):
    def test_lanzable_goes_to_pm_not_po(self):
        self.corrida([self.lanzable("ZZ-1")], [self.fila("ZZ-1")], {})
        encargos = self.encargos("PM-ejecutable")
        self.assertEqual(len(encargos), 1)
        self.assertIn("ZZ-1", encargos[0].text)
        self.assertEqual(self.po_oportunidades(), [])

    def test_lanzable_sent_once_per_fact(self):
        lanz, filas, estado = [self.lanzable("ZZ-1")], [self.fila("ZZ-1")], {}
        self.corrida(lanz, filas, estado)
        self.corrida(lanz, filas, estado)
        self.assertEqual(len([m for m in self.encargos("PM-ejecutable") if "ZZ-1" in m.text]), 1)
        # el paso a «ocioso» es otro hecho: no reemplaza al lanzable sin leer
        self.corrida(lanz, filas, estado, cupo=("ZZ-1 (PM-ejecutable)", "ZZ-1"))
        filas_finales = [f for f in self.hechos() if f.get("objeto") == "ZZ-1"]
        self.assertEqual(sorted(f["head"] for f in filas_finales), ["lanzable", "ocioso"])
        self.assertEqual(len([m for m in self.encargos("PM-ejecutable") if "ZZ-1" in m.text]), 2)
        self.assertTrue(all(m.unread for m in self.encargos("PM-ejecutable")))

    def test_unresolved_pm_goes_to_po(self):
        estado = {}
        for pm in ("", "dev-X"):
            self.corrida([self.lanzable("ZZ-1", pm=pm)], [self.fila("ZZ-1")], estado)
        avisos = self.po_oportunidades()
        self.assertEqual(len(avisos), 1)
        self.assertIn("ZZ-1", avisos[0].text)

    def test_unread_pm_encargo_escalates_to_po(self):
        umbral = umbrales.POR_DEFECTO["aviso_pm_sin_leer_min"]
        mas_tarde = HOY + datetime.timedelta(minutes=umbral + 5)
        lanz, filas, estado = [self.lanzable("ZZ-1")], [self.fila("ZZ-1")], {}
        self.corrida(lanz, filas, estado)  # encargo fresco: aún no escala
        self.assertEqual(self.po_oportunidades(), [])
        self.corrida(lanz, filas, estado, today=mas_tarde)
        escalados = [m for m in self.mensajes("PO") if "oportunidad escalada" in m.text]
        self.assertEqual(len(escalados), 1)
        self.assertIn("ZZ-1", escalados[0].text)
        self.corrida(lanz, filas, estado, today=mas_tarde)
        self.assertEqual(len([m for m in self.mensajes("PO") if "oportunidad escalada" in m.text]), 1)
        # leído a tiempo: no escala
        root, estado2 = str(self.root), {}
        self.corrida(lanz, filas, estado2)
        for m in self.encargos("PM-ejecutable"):
            store.ack(root, "PM-ejecutable", [m.id])
        self.corrida(lanz, filas, estado2, today=mas_tarde)
        self.assertEqual(len([m for m in self.mensajes("PO") if "oportunidad escalada" in m.text]), 1)

    def test_returned_goes_to_pm_of_receipt(self):
        self.entrega()
        with mock.patch("worktree.merged_pr._vista_pr", return_value={"state": "OPEN"}):
            self.corrida([], [self.fila("ZZ-1")], {})
        encargos = self.encargos("PM-ejecutable")
        self.assertEqual(len(encargos), 1)
        self.assertIn("ZZ-1", encargos[0].text)
        self.assertEqual(self.po_oportunidades(), [])
        fila = next(f for f in self.hechos() if f.get("clase") == "oportunidad")
        self.assertEqual((fila["objeto"], fila["head"]), ("mcalza96/app#42", "abc1234"))

    def test_pr_without_merge_skipped_when_signature_requested(self):
        self.entrega(veredicto="", commit="abc1234", revision_commit="abc1234")

        def items():
            with mock.patch("worktree.merged_pr._vista_pr", return_value={"state": "OPEN"}):
                return pendientes.oportunidades_items(
                    str(self.root), str(self.gestion), HOY, [], None, [], HOY, None, {},
                    ya_enviado=lambda clase, objeto, head: ruteo.hecho_enviado(
                        str(self.root), clase, objeto, head))[0]

        self.assertTrue(any("sin merge" in t for t, _ in items()))
        self.hechos_write([{"clase": "firma", "objeto": "mcalza96/app#42", "head": "abc1234",
                            "mid": "M-9", "buzon": "PO"}])
        self.assertFalse(any("sin merge" in t for t, _ in items()))
        self.hechos_write([{"clase": "firma", "objeto": "mcalza96/app#42", "head": "otro123",
                            "mid": "M-9", "buzon": "PO"}])
        self.assertTrue(any("sin merge" in t for t, _ in items()))
        # fail-open: si el índice no se lee, el ítem se emite
        with mock.patch.object(ruteo, "_leer_hechos", side_effect=OSError("roto")):
            self.assertTrue(any("sin merge" in t for t, _ in items()))

    def test_po_items_still_go_to_po(self):
        self.corrida([self.lanzable("ZZ-9", motivo="sin archivos declarados")],
                     [self.fila("ZZ-9")], {})
        avisos = self.po_oportunidades()
        self.assertEqual(len(avisos), 1)
        self.assertIn("sin archivos declarados", avisos[0].text)


class HechoEnCurso(Base):
    def modulo_en_curso(self):
        self.assertTrue(hasattr(resuelto, "hecho_en_curso"),
                        "falta resuelto.hecho_en_curso (RUST-31)")
        return resuelto

    def test_in_progress_encargo_blocks_reminder(self):
        modulo = self.modulo_en_curso()
        ref = "[pr:mcalza96/app#42@abc1234]"
        mid = self.referencia(f"[bloqueo] revisa {ref}")
        fila = {"hecho": "oportunidad", "objeto": "mcalza96/app#42",
                "head": "abc1234", "mid": None, "buzon": "claude"}
        fila["mid"] = inbox.send(str(self.root), "claude", "claude",
                                 f"[encargo] ya lo lanzo {ref}", sello(1), clase="tecnico")
        self.hechos_write([fila])
        pares = [("PO", self.mensajes("PO")[0])]
        vigentes, resueltos = resuelto.revisar(
            str(self.root), pares, consultar=lambda ref, *, root: None)
        self.assertEqual(vigentes, [])
        self.assertEqual(len(resueltos), 1)
        self.assertIn("encargo en curso", resueltos[0][2])

        # casos que NO bloquean (buzón limpio en cada vuelta)
        for texto, filas, sender, recibido, desde in (
                ("solo nombra ZZ-1", [], "claude", sello(1), ANTES),  # sin ligazón
                (f"ligado {ref}", [fila], "claude", sello(90), ANTES),  # sent anterior
                (f"ligado {ref}", [fila], "check", sello(1), ANTES),  # SISTEMA
                (f"ligado {ref}", [fila], "claude", sello(1), None),  # sin fecha
        ):
            (self.root / "claude.md").write_text(f"[Inbox]\n\n{HEAD}", encoding="utf-8")
            self.hechos_write(filas)
            inbox.send(str(self.root), "claude", sender, f"[encargo] {texto}",
                       recibido, clase="tecnico")
            self.assertIsNone(modulo.hecho_en_curso(ref, desde, root=str(self.root)))

    def test_return_verdict_blocks_reminder_only_if_pm_alive(self):
        modulo = self.modulo_en_curso()
        ref = "[pr:mcalza96/app#42@abc1234]"
        self.entrega()
        self.despierta("PM-ejecutable", minutos=2)
        self.assertIn("devolución vigente",
                      modulo.hecho_en_curso(ref, ANTES, root=str(self.root)) or "")
        self.despierta("PM-ejecutable", minutos=90)
        self.assertIsNone(modulo.hecho_en_curso(ref, ANTES, root=str(self.root)))
        self.entrega(revision_commit="otro123")
        self.assertIsNone(modulo.hecho_en_curso(ref, ANTES, root=str(self.root)))
        self.entrega(veredicto="")
        self.assertIsNone(modulo.hecho_en_curso(ref, ANTES, root=str(self.root)))

    def test_in_progress_fails_open(self):
        modulo = self.modulo_en_curso()
        ref = "[pr:mcalza96/app#42@abc1234]"
        with mock.patch.object(store, "messages", side_effect=OSError("buzón roto")):
            self.assertIsNone(modulo.hecho_en_curso(ref, ANTES, root=str(self.root)))
        with mock.patch.object(records, "recibos", side_effect=OSError("recibo roto")):
            self.assertIsNone(modulo.hecho_en_curso(ref, ANTES, root=str(self.root)))


class VigiaMetrica(Base):
    def test_vigia_slow_goes_to_metric_not_mailbox(self):
        import gate.queue as gate_cola
        from core import recibos_indice

        parar = threading_event()
        vistos = []

        def muestrear(gestion):
            vistos.append(gestion)
            if len(vistos) == 2:
                parar.set()

        enviados = []
        with mock.patch.object(recibos_indice.time, "monotonic", side_effect=[0, 3, 0, 3]), \
                mock.patch.object(ruteo, "enviar",
                                  side_effect=lambda *a, **kw: enviados.append((a, kw))):
            vigia = getattr(gate_cola, "_vigia", None)
            self.assertIsNotNone(vigia)
            vigia(str(self.gestion), 0.001, parar, muestrear)
        filas = [json.loads(l) for l in
                 (self.gestion / ".sesiones" / "vigia.jsonl").read_text(encoding="utf-8").splitlines()]
        self.assertEqual(len(vistos), 2)
        self.assertEqual([f["duracion_s"] for f in filas], [3.0, 3.0])
        self.assertTrue(all(f["lenta"] for f in filas))
        self.assertEqual(enviados, [])
        with mock.patch.object(recibos_indice.time, "monotonic", side_effect=[0, 1]):
            parar2 = threading_event()
            parar2.set()
            vigia(str(self.gestion), 0.001, parar2, lambda gestion: None)


def threading_event():
    import threading
    return threading.Event()


class BloqueoConPregunta(Base):
    def test_pm_blocker_without_question_is_reclassified(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            inbox.send(str(self.root), "PO", "PM-ejecutable", "[bloqueo] espero la base", ANTES)
        aviso = self.mensajes("PO")[0]
        self.assertTrue(aviso.text.startswith("[aviso] reclasificado: sin pregunta"))
        self.assertIn("bloqueo sin pregunta: enviado como [aviso]", err.getvalue())
        inbox.send(str(self.root), "PO", "PM-ejecutable", "[bloqueo] espero la base ¿cuál?", ANTES)
        self.assertTrue(any(m.text.startswith("[bloqueo]") for m in self.mensajes("PO")))
        inbox.send(str(self.root), "PM-ejecutable", "dev-X", "[bloqueo] espero la base", ANTES)
        self.assertTrue(any(m.text.startswith("[bloqueo]") for m in
                            self.mensajes("PM-ejecutable")))

    def test_informative_pm_blocker_not_owner_obligation(self):
        texto = "[bloqueo] Lo lanzo apenas esté en main, sin nuevo aviso"
        inbox.send(str(self.root), "PO", "PM-ejecutable", texto, sello(61))
        inbox.send(str(self.root), "PO", "PM-ejecutable",
                   "[bloqueo] dime cuál rama ¿?", sello(61))
        m = self.mensajes("PO")[0]
        self.assertFalse(to_owner.exigente(m, str(self.root), "PO", set(), frozenset()))
        corte = datetime.datetime.strptime(sello(120), inbox.FMT)
        pend = inbox.decisiones_pendientes(str(self.root), corte)
        self.assertEqual([x[1].id for x in pend], ["M-2"])
        with mock.patch("inbox.age_hours", return_value=2):
            lineas, flags = al_dueno.escala(
                str(self.root), pend, HOY, "claude")
        self.assertFalse(any("obligación vencida" in f for f in flags))
        self.assertFalse(any("M-1" in m.text for m in self.mensajes("claude")))


class UmbralesNuevos(Base):
    def test_new_thresholds_defaults(self):
        for clave, default in (("aviso_pm_sin_leer_min", 30),
                               ("pm_vivo_min", 10), ("vigia_lento_s", 2)):
            self.assertIn(clave, umbrales.POR_DEFECTO)
            self.assertEqual(umbrales.POR_DEFECTO[clave], default)
        (self.gestion / "umbrales.json").write_text(json.dumps({
            "aviso_pm_sin_leer_min": 7, "pm_vivo_min": 3, "vigia_lento_s": 5}),
            encoding="utf-8")
        u = umbrales.leer(str(self.root))
        self.assertEqual((u["aviso_pm_sin_leer_min"], u["pm_vivo_min"], u["vigia_lento_s"]),
                         (7, 3, 5))


if __name__ == "__main__":
    unittest.main()
