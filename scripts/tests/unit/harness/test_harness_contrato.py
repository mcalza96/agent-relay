"""Candado 4 (HARNESS-PUERTO): cada harness cumple el contrato.

El mismo conjunto de casos corre contra cada `adapters/<nombre>/harness.py`
(descubierto por `scripts/harness.py`, no por literal) y comprueba que lo no
declarado en `CAPACIDADES` falla como «no soportado» en vez de fingirse.
`TestFalsoPolitica` fija la semantica de referencia (turno trabado, pregunta
colgada, sesion muerta, reap) contra el doble en memoria. Determinista, sin
fixtures ni procesos: nada habla con una API externa.
"""
import importlib.util
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..", "..")
ADAPTERS = os.path.join(HERE, "../../../../adapters")
sys.path.insert(0, SCRIPTS)
import harness as puerto  # noqa: E402
from doble_ficticio import con_controles


def _modulos():
    """(nombre, modulo) de cada adapter con puerto, ordenados."""
    return [(n, puerto.cargar(ADAPTERS, n)) for n in puerto.adaptadores(ADAPTERS)]


def _pedido(buzon="PM-x", rol="dev", ticket="T-1", padre=None):
    return {"buzon": buzon, "rol": rol, "ticket": ticket, "padre": padre,
            "directorio": "/tmp/wt-1", "prompt": "haz T-1"}


class ContratoDescubrimientoTest(unittest.TestCase):
    def test_hay_puerto_y_caps_conocidas(self):
        mods = _modulos()
        self.assertIn("ficticio", [n for n, _ in mods], "el ficticio es el puerto de referencia")
        for nombre, mod in mods:
            self.assertLessEqual(set(mod.CAPACIDADES), set(puerto.CONOCIDAS),
                                 f"{nombre}: capacidades desconocidas")
            self.assertTrue(callable(mod.crear), f"{nombre}: sin crear()")

    def test_base_sin_capacidades_todo_no_soportado(self):
        with tempfile.TemporaryDirectory() as root:
            base = puerto.Harness(root)
            with self.assertRaises(puerto.NoSoportado):
                base.sesiones(root)
            with self.assertRaises(puerto.NoSoportado):
                base.encontrar(root, "b")
            with self.assertRaises(puerto.NoSoportado):
                base.estado("s")
            with self.assertRaises(puerto.NoSoportado):
                base.enviar("s", "t")
            with self.assertRaises(puerto.NoSoportado):
                base.ultimo_turno("s")
            with self.assertRaises(puerto.NoSoportado):
                base.interrumpir("s")
            with self.assertRaises(puerto.NoSoportado):
                base.preguntas("s")
            with self.assertRaises(puerto.NoSoportado):
                base.cancelar_pregunta("s", "q")
            with self.assertRaises(puerto.NoSoportado):
                base.archivar("s", "d")
            with self.assertRaises(puerto.NoSoportado):
                base.borrar("s")
            with self.assertRaises(puerto.NoSoportado):
                base.lanzar({})
            with self.assertRaises(puerto.NoSoportado):
                base.instalar_guard(root)


class ContratoParametrizadoTest(unittest.TestCase):
    """Bateria comun: lo declarado funciona, lo ausente falla como no soportado."""

    def _casos(self):
        with tempfile.TemporaryDirectory() as root:
            for nombre, mod in _modulos():
                yield nombre, mod.crear(root), root

    def test_basica_redonda(self):
        for nombre, h, root in self._casos():
            if puerto.BASICA not in h.capacidades:
                continue
            with self.subTest(harness=nombre):
                self.assertEqual(h.sesiones(root), [])
                self.assertIsNone(h.encontrar(root, "PM-x"))
                # solo el ficticio lanza en memoria; los reales arrancan su CLI (ContratoLanzarTest)
                sid = h.lanzar(_pedido()) if nombre == "ficticio" and puerto.LANZAR in h.capacidades else None
                if sid is None:
                    continue
                self.assertEqual(h.encontrar(root, "PM-x"), sid)
                self.assertEqual(h.estado(sid)["estado"], "inactiva")
                self.assertTrue(h.enviar(sid, "aviso 1"))
                self.assertEqual(h.estado(sid)["estado"], "ocupada")

    def test_activas_es_una_operacion_del_puerto(self):
        """LANZAR-NUCLEO: el cupo se pregunta al adapter, nunca se finge."""
        for nombre, mod in _modulos():
            with self.subTest(harness=nombre), tempfile.TemporaryDirectory() as root:
                h = mod.crear(root)
                if puerto.BASICA in h.capacidades:
                    self.assertEqual(h.activas(root, []), [])
                sin_basica = mod.crear(root, capacidades=frozenset())
                with self.assertRaises(puerto.NoSoportado, msg=f"{nombre}.activas"):
                    sin_basica.activas(root, [])

    def test_no_declarado_es_no_soportado(self):
        for nombre, mod in _modulos():
            with tempfile.TemporaryDirectory() as root:
                with self.subTest(harness=nombre):
                    parcial = mod.crear(root, capacidades={puerto.BASICA})
                    with self.assertRaises(puerto.NoSoportado, msg=f"{nombre}.ultimo_turno"):
                        parcial.ultimo_turno("s")
                    with self.assertRaises(puerto.NoSoportado, msg=f"{nombre}.interrumpir"):
                        parcial.interrumpir("s")
                    with self.assertRaises(puerto.NoSoportado, msg=f"{nombre}.preguntas"):
                        parcial.preguntas("s")
                    with self.assertRaises(puerto.NoSoportado, msg=f"{nombre}.archivar"):
                        parcial.archivar("s", "d")
                    with self.assertRaises(puerto.NoSoportado, msg=f"{nombre}.borrar"):
                        parcial.borrar("s")
                    with self.assertRaises(puerto.NoSoportado, msg=f"{nombre}.lanzar"):
                        parcial.lanzar({})
                    with self.assertRaises(puerto.NoSoportado, msg=f"{nombre}.instalar_guard"):
                        parcial.instalar_guard(root)


class CupoMuertosTest(unittest.TestCase):
    """LANZAR-NUCLEO rework: `muerta` libera cupo; la regla vive en el puerto."""

    def test_claude_con_estado_muerta_no_cuenta(self):
        # Reproduce el bug: Claude.estado devuelve `muerta` (adapters/claude/harness.py),
        # no `inactiva`; contar «todo lo que no es inactiva» retenía el cupo para siempre.
        root = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, root, ignore_errors=True)
        spec = importlib.util.spec_from_file_location(
            "puerto_claude_cupo", os.path.join(ADAPTERS, "claude", "harness.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["puerto_claude_cupo"] = mod
        spec.loader.exec_module(mod)
        h = mod.crear(root)
        registro = {"session": "ses-muerta"}
        with mock.patch.object(h, "_registrados", return_value={"ses-muerta": "PM-x"}), \
             mock.patch.object(h, "_transcript", return_value=None):
            self.assertEqual(h.estado("ses-muerta")["estado"], "muerta")
            self.assertEqual(h.activas(root, [registro]), [])

    def test_helper_del_puerto_es_la_unica_regla(self):
        with tempfile.TemporaryDirectory() as root:
            class Doble(puerto.Harness):
                CAPACIDADES = frozenset({puerto.BASICA})

                def estado(self, sid):
                    if sid == "no-observable":
                        raise RuntimeError("sin observación")
                    return {"estado": getattr(self, "estados", {}).get(sid, "muerta"),
                            "desde": ""}

            h = Doble(root)
            h.estados = {"ocupada": "ocupada", "inactiva": "inactiva", "muerta": "muerta"}
            entradas = [{"session": s} for s in
                        ("ocupada", "inactiva", "muerta", "no-observable")]
            self.assertEqual(puerto.vivas_por_estado(h, root, entradas),
                             [entradas[0], entradas[3]])


class ContratoLanzarTest(unittest.TestCase):
    """`lanzar(pedido)` de cada adapter que lo declara: devuelve el sid del stream y avisa
    al observarlo. Con un `ejecutar` falso: ningun adapter real arranca su CLI aqui."""

    def test_lanzar_devuelve_el_sid_y_avisa_al_observarlo(self):
        for nombre, mod in _modulos():
            if puerto.LANZAR not in mod.CAPACIDADES or nombre == "ficticio":
                continue  # el ficticio es en memoria y no corre ningun proceso
            with self.subTest(harness=nombre), tempfile.TemporaryDirectory() as root:
                avisos, comandos = [], []

                def ejecutar(cmd, texto, directorio, al_ver, leer):
                    comandos.append((cmd, texto, directorio))
                    for linea in ('{"sessionID": "ses_x"}',
                                  '{"type": "thread.started", "thread_id": "hilo-x"}'):
                        sid = leer(linea)
                        if sid:
                            al_ver(sid)
                    return "", "", 0

                pedido = dict(_pedido(), titulo="dev T-1", binario="/fake/bin", ejecutar=ejecutar,
                              al_observar=avisos.append)
                sid = mod.crear(root).lanzar(pedido)
                self.assertEqual(avisos, [sid])
                self.assertIn(sid, ("ses_x", "hilo-x"))
                (cmd, texto, directorio), = comandos
                self.assertEqual((cmd[0], texto, directorio), ("/fake/bin", "haz T-1", "/tmp/wt-1"))

    def test_sin_id_de_sesion_falla(self):
        for nombre, mod in _modulos():
            if puerto.LANZAR not in mod.CAPACIDADES or nombre == "ficticio":
                continue
            with self.subTest(harness=nombre), tempfile.TemporaryDirectory() as root:
                pedido = dict(_pedido(), titulo="dev T-1", binario="/fake/bin", al_observar=lambda s: None,
                              ejecutar=lambda cmd, t, d, al_ver, leer: ("", "se cayo", 1))
                with self.assertRaisesRegex(RuntimeError, "se cayo"):
                    mod.crear(root).lanzar(pedido)


class TestFalsoPolitica(unittest.TestCase):
    """Semantica de referencia del doble (especificacion ejecutable)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        sys.path.insert(0, SCRIPTS)
        import importlib.util
        spec = importlib.util.spec_from_file_location(
            "puerto_ficticio", os.path.join(ADAPTERS, "ficticio", "harness.py"))
        ficticio = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = ficticio
        spec.loader.exec_module(ficticio)
        self.h = con_controles(ficticio).crear(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def _dev(self, buzon="PM-x", **kw):
        pedido = _pedido(buzon=buzon, **kw)
        return self.h.lanzar(pedido)

    def test_turno_trabado_no_se_interfiere(self):
        sid = self._dev()
        self.h.enviar(sid, "aviso 1")
        with self.assertRaises(puerto.SesionOcupada):
            self.h.enviar(sid, "aviso 2")
        self.assertTrue(self.h.interrumpir(sid))
        self.assertFalse(self.h.interrumpir(sid))
        self.assertTrue(self.h.enviar(sid, "aviso 2"))
        self.assertEqual(self.h.ultimo_turno(sid)["prompt"], "aviso 2")

    def test_pregunta_colgada_se_cancela(self):
        sid = self._dev()
        qid = self.h.simular_pregunta(sid, "¿sigo?")
        abiertas = self.h.preguntas(sid)
        self.assertEqual([p["id"] for p in abiertas], [qid])
        self.assertTrue(self.h.cancelar_pregunta(sid, qid))
        self.assertEqual(self.h.preguntas(sid), [])
        self.assertFalse(self.h.cancelar_pregunta(sid, qid))

    def test_sesion_muerta_la_informa_el_adapter(self):
        sid = self._dev()
        self.h.terminar(sid)
        self.assertEqual(self.h.estado(sid)["estado"], "muerta")
        with self.assertRaises(puerto.SesionMuerta):
            self.h.enviar(sid, "tarde")
        with self.assertRaises(puerto.SesionMuerta):
            self.h.interrumpir(sid)
        # El historial sobrevive a la muerte: es registro, no turno.
        self.assertIn("prompt", self.h.ultimo_turno(sid))
        self.assertEqual(self.h.encontrar(self.root, "PM-x"), None)

    def test_activas_cuenta_solo_las_sesiones_vivas_con_turno(self):
        sid = self._dev()
        registro = {"session": sid}
        self.assertEqual(self.h.activas(self.root, [registro]), [])
        self.h.enviar(sid, "aviso")
        self.assertEqual(self.h.activas(self.root, [registro]), [registro])
        self.h.terminar(sid)
        self.assertEqual(self.h.activas(self.root, [registro]), [])

    def test_reap_archiva_y_borra_con_hijas(self):
        madre = self._dev(buzon="PM-x")
        hija = self._dev(buzon="PM-dev", padre=madre)
        self.assertEqual(self.h.archivar(madre, "/tmp/archivo"), "/tmp/archivo")
        self.assertEqual(self.h.sesiones(self.root), [])
        self.assertTrue(self.h.borrar(madre))
        with self.assertRaises(KeyError):
            self.h.estado(hija)
        self.assertFalse(self.h.borrar(madre))

    def test_guard_y_lanzar_validan(self):
        with self.assertRaises(ValueError):
            self.h.lanzar({"buzon": "PM-x"})
        self.assertIn(os.path.abspath(self.root), self.h.instalar_guard(self.root))


if __name__ == "__main__":
    unittest.main()
