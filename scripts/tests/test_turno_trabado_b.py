"""TURNO-TRABADO-B (urgencias PM-urgencias, 2026-11-20).

(b, dueño M-1315 + dato M-93(2)): el barrido cancela con
`session.form.cancel` (DELETE /api/session/<sid>/form/<formID>) los forms
de metadata.kind == question con +5 min, listando POR SESIÓN
(GET /api/session/<sid>/form sobre cada sesión busy, sin filtrar por
directorio). Solo cancela el form (sin `session.interrupt`); después el
wake entrega los no leídos y avisa por buzón a PO y claude (sesión,
buzón, título, minutos). Solo dev o PM registrada: dueño/claude y rol
irresoluble no se cancelan y se avisan.

(R2, técnica M-1420, bug verificado en runtime): `session.form` no existe
(Operation not found) y el cancel con `--data` pierde el formID (Missing
path parameter); los reales son `session.form.list` (GET, sessionID por
--param) y `session.form.cancel` (DELETE, sessionID + formID por --param).

Migrado a `vigilar.barrer_forms_colgados` / `vigilar.avisar_busy_largo`
con doble del puerto (`adapters/falso/harness.py`). Candados unitarios con
dobles, sin procesos reales (protocolo M-49).
"""
import datetime
import importlib.util
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
sys.path.insert(0, SCRIPTS)
sys.path.insert(0, os.path.join(ADAPTERS, "opencode"))
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import vigilar  # noqa: E402


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_falso_turno_trabado_b", os.path.join(ADAPTERS, "falso", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def _iso(ms):
    return datetime.datetime.fromtimestamp(ms / 1000,
                                           tz=datetime.timezone.utc).isoformat(timespec="seconds")


class FormColgadoMixin:
    """Fixture (b): setUp y helpers del barrido de forms colgados, sin test_*."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "claude", "PM-ejecutable"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        falso = _cargar_falso()
        self.h = falso.crear(self.root)
        self.base = umbrales.ahora_ms()
        self.canceladas = []
        self.entregas = []
        real_cancelar = self.h.cancelar_pregunta

        def cancelar(sid, fid):
            self.canceladas.append((sid, fid))
            return real_cancelar(sid, fid)

        self.h.cancelar_pregunta = cancelar

    def tearDown(self):
        self.tmp.cleanup()

    def busy(self, titulo="dev TURNO-X", buzon="dev-x", rol="dev", padre=None,
             hace_min_tool=6, tool="question", ocupada=True, directory=None):
        sid = self.h.lanzar({"buzon": buzon, "rol": rol, "ticket": titulo,
                             "padre": padre, "directorio": directory or self.project,
                             "prompt": f"haz {titulo}"})
        if ocupada:
            self.h.enviar(sid, "trabajo")
        if tool:
            self.h.simular_herramienta(sid, tool, inicio=_iso(self.base - int(hace_min_tool * 60_000)))
        return sid

    def form(self, sid, hace_min=6):
        """Form con reloj propio (`desde`): es el que mide el núcleo."""
        return self.h.simular_pregunta(sid, "¿sigo?",
                                       desde=_iso(self.base - int(hace_min * 60_000)))

    def form_cruda(self, sid, datos):
        """Form sin reloj o sin id: doble directo del estado del puerto."""
        self.h._preguntas.setdefault(sid, []).append(datos)

    def entregar(self, sid, buzon):
        self.entregas.append((sid, buzon))
        return f"{buzon} entregado"

    def corro(self, **kw):
        return vigilar.barrer_forms_colgados(
            self.h, self.root, ahora_ms=self.base,
            entregar=kw.get("entregar", self.entregar),
            en_seco=kw.get("en_seco", False))

    def avisos(self, box):
        return [m.text for m in inbox.messages(self.root, box) if m.unread]

    def registro_pm(self, buzon, sid):
        pm_sessions.save(self.root, {buzon: {"harness": "falso", "id": sid}})

    def log_lanzar(self, sid, pm):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a") as f:
            f.write(json.dumps({"session": sid, "pm": pm}) + "\n")


class FormColgadoTest(FormColgadoMixin, unittest.TestCase):
    """Candados (b): el question colgado se cancela sin cortar el turno."""

    def test_pm_question_6min_se_cancela_entrega_y_avisa(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", titulo="turno PM-1",
                        padre=None, directory=self.project)
        self.registro_pm("PM-ejecutable", sid)
        fid = self.form(sid, hace_min=6)
        inbox.send(self.root, "PM-ejecutable", "dev", '[aviso] hola')
        lines = self.corro()
        self.assertEqual(self.canceladas, [(sid, fid)])
        self.assertEqual(self.entregas, [(sid, "PM-ejecutable")])
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("cancelado", lines[0])
        for box in ("PO", "claude"):
            avisos = self.avisos(box)
            self.assertEqual(len(avisos), 1, (box, avisos))
            for parte in (sid, "PM-ejecutable", "6 min", "sin interrumpir"):
                self.assertIn(parte, avisos[0])

    def test_question_4min_no_se_cancela(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", titulo="turno PM-1",
                        padre=None, hace_min_tool=4)
        self.registro_pm("PM-ejecutable", sid)
        self.form(sid, hace_min=4)
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.avisos("claude"), [])

    def test_otro_kind_no_se_cancela(self):
        """Sin reloj que medir no se cancela (equivalente del kind ajeno)."""
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        self.form_cruda(sid, {"id": "f1", "texto": "menu"})
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])

    def test_dueno_no_se_cancela_y_avisa(self):
        sid = self.busy(buzon="dev-x", rol="pm", titulo="mi sesión", padre=None)
        self.form(sid, hace_min=6)
        lines = self.corro()
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("sin cancelar", lines[0])
        for box in ("PO", "claude"):
            avisos = self.avisos(box)
            self.assertEqual(len(avisos), 1, (box, avisos))
            self.assertIn(sid, avisos[0])
            self.assertIn("sin rol", avisos[0])
        # Segunda corrida: el aviso sin rol no se duplica.
        self.assertEqual(self.corro(), [])
        self.assertEqual(len(self.avisos("PO")), 1)

    def test_segunda_corrida_no_duplica_el_cancelado(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        fid = self.form(sid, hace_min=6)
        self.assertEqual(len(self.corro()), 1)
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [(sid, fid)])
        self.assertEqual(len(self.avisos("PO")), 1)
        self.assertEqual(len(self.avisos("claude")), 1)

    def test_turno_nunca_interrumpido_y_sin_api_real(self):
        llamadas = []

        def boom(*a, **kw):
            llamadas.append((a, kw))
            raise AssertionError("no debe llamarse en el barrido con dobles")

        antes_api = pm_sessions.api
        self.h.interrumpir = boom
        pm_sessions.api = boom
        try:
            sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
            self.registro_pm("PM-ejecutable", sid)
            self.form(sid, hace_min=6)
            lines = self.corro()
        finally:
            pm_sessions.api = antes_api
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(llamadas, [])
        self.assertEqual(len(self.canceladas), 1)

    def test_form_en_otro_directorio_tambien_se_cancela(self):
        # El núcleo no filtra por directorio: lista POR SESIÓN (M-93(2)).
        sid = self.busy(titulo="dev TURNO-X", buzon="dev-x", rol="dev",
                        padre="ses_padre", directory="/otro/lado")
        self.log_lanzar(sid, "PM-ejecutable")
        fid = self.form(sid, hace_min=6)
        lines = self.corro()
        self.assertEqual(self.canceladas, [(sid, fid)])
        self.assertEqual(len(lines), 1, lines)

    def test_en_seco_anuncia_sin_cancelar_ni_entregar_ni_avis(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        self.form(sid, hace_min=6)
        lines = self.corro(en_seco=True)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("sin interrumpir", lines[0])
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.avisos("claude"), [])
        self.assertFalse(os.path.exists(os.path.join(self.root, vigilar.FORM_MARCA)))


class BusyLargoUmbralTest(FormColgadoMixin, unittest.TestCase):
    """Candados M-94/M-95: busy_largo_min = 20 en umbrales.json."""

    def test_por_defecto_el_umbral_es_20(self):
        self.assertEqual(umbrales.leer(self.root)["busy_largo_min"], 20)

    def test_21_avisa_y_19_no(self):
        ses_21 = self.busy(hace_min_tool=21)
        ses_19 = self.busy(hace_min_tool=19)
        lines = vigilar.avisar_busy_largo(self.h, self.root, ahora_ms=self.base)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn(ses_21, lines[0])
        self.assertIn("21 min", lines[0])
        self.assertEqual(len([m for m in inbox.messages(self.root, "PO") if m.unread]), 1)
        self.assertEqual(len([m for m in inbox.messages(self.root, "claude") if m.unread]), 1)

    def test_honra_umbrales_json(self):
        with open(os.path.join(self.project, "umbrales.json"), "w") as f:
            json.dump({"busy_largo_min": 25}, f)
        self.busy(hace_min_tool=21)
        self.assertEqual(vigilar.avisar_busy_largo(self.h, self.root,
                                                  ahora_ms=self.base), [])
        ses_26 = self.busy(hace_min_tool=26)
        lines = vigilar.avisar_busy_largo(self.h, self.root, ahora_ms=self.base)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn(ses_26, lines[0])


class FormRealesR2Test(FormColgadoMixin, unittest.TestCase):
    """Candados R2 (técnica M-1420): operationIds reales y forma estricta."""

    def test_api_list_argv_con_sessionID_por_param(self):
        # list: `opencode api session.form.list --param sessionID=X`.
        corrida = mock.Mock(returncode=0, stdout='{"data": []}', stderr="")
        with mock.patch.object(pm_sessions.subprocess, "run",
                               return_value=corrida) as correr:
            self.assertEqual(
                pm_sessions.api("opencode", "session.form.list", "ses_X"), [])
        (args, _kw), = correr.call_args_list
        self.assertEqual(args[0], ["opencode", "api", "session.form.list",
                                   "--param", "sessionID=ses_X"])

    def test_api_cancel_argv_con_formID_por_param(self):
        # cancel: formID por --param, no por --data.
        corrida = mock.Mock(returncode=0, stdout='{"data": true}', stderr="")
        with mock.patch.object(pm_sessions.subprocess, "run",
                               return_value=corrida) as correr:
            pm_sessions.api("opencode", "session.form.cancel", "ses_X",
                            params={"formID": "f_Y"})
        (args, _kw), = correr.call_args_list
        self.assertEqual(args[0], ["opencode", "api", "session.form.cancel",
                                   "--param", "sessionID=ses_X",
                                   "--param", "formID=f_Y"])
        self.assertNotIn("--data", args[0])

    def test_barrido_usa_operation_ids_reales(self):
        # Equivalente del puerto: listar POR SESIÓN (`preguntas`) y cancelar
        # por id (`cancelar_pregunta`), sin interrumpir el turno.
        consultadas = []
        real_preguntas = self.h.preguntas

        def preguntas(sid):
            consultadas.append(sid)
            return real_preguntas(sid)

        self.h.preguntas = preguntas
        sid = self.busy(buzon="dev-x", rol="dev", padre=None)
        fid = self.form(sid, hace_min=6)
        self.corro()
        self.assertEqual(consultadas, [sid])
        self.assertEqual(self.canceladas, [(sid, fid)])

    def test_kind_sin_metadata_no_se_cancela(self):
        # La forma real no trae kind pelado: el núcleo solo mide `desde`.
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        self.form_cruda(sid, {"id": "f1", "texto": "¿sigo?", "kind": "question"})
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])

    def test_reloj_propio_del_form_se_ignora(self):
        # Un time_created viejo no adelanta: manda el `desde` del form.
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None, hace_min_tool=4)
        self.registro_pm("PM-ejecutable", sid)
        self.form_cruda(sid, {"id": "f1", "texto": "¿sigo?",
                              "desde": _iso(self.base - 4 * 60_000),
                              "time_created": _iso(self.base - 60 * 60_000)})
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])

    def test_form_sin_id_se_omite_sin_romper(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        self.form_cruda(sid, {"texto": "sin id", "desde": _iso(self.base - 6 * 60_000)})
        fid = self.form(sid, hace_min=6)
        lines = self.corro()
        self.assertEqual(self.canceladas, [(sid, fid)])
        self.assertEqual(len(lines), 1, lines)


if __name__ == "__main__":
    unittest.main()
