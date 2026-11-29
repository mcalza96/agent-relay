"""TICK-PLAZO: plazo duro del tick y lectura JSON acotada, sin esperas reales.

El reloj se inyecta en `adquirir_tick` (`ahora`), igual que en el resto del núcleo:
un arriendo con `fin` en el pasado simula el tick colgado del incidente y se
comprueba que el siguiente tick lo corta, deja la causa en tick.log y corre.
Todo es unitario: ni procesos ni dormidas; el pid se inyecta con `es_vivo`.
"""
import importlib.util
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent
SCRIPTS = AQUI.parent
ADAPTER = SCRIPTS.parent / "adapters" / "opencode"
sys.path.insert(0, str(SCRIPTS))

import lanzar  # noqa: E402
import tick_plazo  # noqa: E402
import umbrales  # noqa: E402

# Referencia directa al módulo del adapter antes de que se sustituya por el
# núcleo en sys.modules (igual que hace `_db` en adapters/opencode/wake.py).
_spec = importlib.util.spec_from_file_location("adapter_plazo", str(ADAPTER / "lanzar.py"))
adapter = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = adapter
_spec.loader.exec_module(adapter)


class TickPlazoTest(unittest.TestCase):
    """El arriendo con vencimiento decide; el flock queda para el estado viejo."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        self.muertos = []

    def _lease(self, pid, fin, inicio=0.0):
        ruta = Path(self.root, ".lanzar", tick_plazo.TICK_PLAZO)
        ruta.write_text(json.dumps({"pid": pid, "inicio": inicio, "fin": fin}))
        return ruta

    def _arriendo(self):
        return json.loads(Path(self.root, ".lanzar", tick_plazo.TICK_PLAZO).read_text())

    def _lineas(self):
        p = Path(self.root, ".lanzar", lanzar.TICK_LOG)
        return p.read_text(encoding="utf-8").splitlines() if p.exists() else []

    def _adquirir(self, ahora, yo=222, plazo=10.0, es_vivo=None, matar=None,
                  tomar_flock=None):
        avisar = lambda motivo: lanzar._tick_skip(self.root, motivo)
        resultado = tick_plazo.adquirir_tick(
            self.root, avisar=avisar, tomar_flock=tomar_flock,
            ahora=ahora, yo=yo, plazo_s=plazo,
            es_vivo=es_vivo if es_vivo is not None else (lambda pid: True),
            matar=matar if matar is not None else (lambda pid: self.muertos.append(pid)))
        if resultado is not None and resultado[1] is not None:
            resultado[1].close()
        return resultado

    def test_tick_vencido_se_corta_y_no_bloquea_al_siguiente(self):
        self._lease(pid=111, fin=100.0)

        resultado = self._adquirir(ahora=200.0)

        self.assertIsNotNone(resultado)
        self.assertEqual(resultado[0], 210.0)
        self.assertEqual(self.muertos, [111])  # se corta al dueño colgado
        lineas = self._lineas()
        self.assertEqual(len(lineas), 1, lineas)
        self.assertIn("plazo vencido", lineas[0])
        self.assertIn("fin 100", lineas[0])
        self.assertNotIn("otro tick en curso", lineas[0])
        self.assertEqual(self._arriendo()["pid"], 222)
        self.assertEqual(self._arriendo()["fin"], 210.0)

    def test_tick_vigente_si_bloquea_al_siguiente(self):
        self._lease(pid=111, fin=300.0)

        self.assertIsNone(self._adquirir(ahora=200.0))

        self.assertEqual(self.muertos, [])
        self.assertEqual(len(self._lineas()), 1)
        self.assertIn("otro tick en curso", self._lineas()[0])
        self.assertEqual(self._arriendo()["pid"], 111)

    def test_dueno_muerto_tambien_entrega_el_arriendo_sin_matar(self):
        self._lease(pid=111, fin=1000.0)  # no vencido, pero el pid ya no vive

        resultado = self._adquirir(ahora=200.0, es_vivo=lambda pid: False)

        self.assertIsNotNone(resultado)
        self.assertEqual(self.muertos, [])
        self.assertIn("dueño muerto", self._lineas()[0])
        self.assertEqual(self._arriendo()["pid"], 222)

    def test_sin_arriendo_respeta_el_flock_de_siempre(self):
        self.assertIsNone(self._adquirir(ahora=200.0, tomar_flock=lambda: None))
        self.assertIn("otro tick en curso", self._lineas()[0])
        self.assertFalse(Path(self.root, ".lanzar", tick_plazo.TICK_PLAZO).exists())

    def test_el_tick_que_termina_tarde_no_borra_el_arriendo_del_relevo(self):
        self._lease(pid=111, fin=100.0)
        self._adquirir(ahora=200.0)  # pid 222 toma con fin 210

        tick_plazo.borrar_arriendo(self.root, 111, 100.0)  # el colgado, al fin
        self.assertEqual(self._arriendo()["pid"], 222)
        tick_plazo.borrar_arriendo(self.root, 222, 210.0)
        self.assertFalse(Path(self.root, ".lanzar", tick_plazo.TICK_PLAZO).exists())

    def test_main_pasa_el_flock_y_suelta_el_arriendo(self):
        llamadas = []
        with mock.patch.object(tick_plazo, "adquirir_tick",
                               return_value=(210.0, None)) as adquirir, \
                mock.patch.object(tick_plazo, "borrar_arriendo") as borrar, \
                mock.patch.object(lanzar, "_try_flock", return_value=mock.MagicMock()), \
                mock.patch.object(lanzar, "lanzar_auto"), \
                mock.patch.object(lanzar, "try_launch_one", return_value=None):
            self.assertEqual(lanzar.main([self.root]), 0)
        adquirir.assert_called_once()
        self.assertIsNotNone(adquirir.call_args.kwargs["avisar"])
        self.assertIsNotNone(adquirir.call_args.kwargs["tomar_flock"])
        borrar.assert_called_once_with(self.root, os.getpid(), 210.0)

    def test_plazo_propuesto_vive_en_umbrales(self):
        self.assertEqual(umbrales.tick_plazo_s, 180)
        self.assertEqual(tick_plazo._tick_plazo_s(), umbrales.tick_plazo_s)
        self.assertGreater(umbrales.tick_json_max_bytes, 0)


class LecturaAcotadaTest(unittest.TestCase):
    """Ni la cola del log ni un `data` descomunal llegan a json.loads."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)

    def test_log_grande_no_se_parsea_entero(self):
        tope = tick_plazo._tick_json_max_bytes()
        lineas = ["x" * (tope + 10)] + [
            json.dumps({"session": f"s{i}"}) for i in range(30)]
        Path(self.root, ".lanzar", "log").write_text("\n".join(lineas) + "\n")

        vistos = []

        class _Puerto:
            def _is_session_failed(self, sid, db_path=None):
                vistos.append(sid)

        with mock.patch.object(lanzar, "_puerto_lecturas", return_value=_Puerto()):
            lanzar._reap_failed(self.root)

        self.assertEqual(len(vistos), 30, vistos[:5])
        self.assertEqual(vistos[0], "s0")

    def test_blob_idle_gigante_no_entra_al_parser(self):
        tope = tick_plazo._tick_json_max_bytes()
        data = json.dumps({"outcome": "failed", "error": {"message": "boom"},
                           "relleno": "x" * (tope + 100)})
        db = os.path.join(self.tmp.name, "opencode.db")
        Path(db).write_text("")

        class _Fila:
            def fetchone(self):
                return (data,)

        class _DB:
            def execute(self, *args):
                return _Fila()

            def close(self):
                pass

        with mock.patch.object(adapter, "_db_path", return_value=db), \
                mock.patch.object(adapter, "_db", return_value=_DB()):
            self.assertIsNone(adapter._is_session_failed("sid"))



class RenuevaPlazoTest(unittest.TestCase):
    """TICK-RENUEVA-PLAZO: el dueño que avanza renueva; uno ajeno no se pisa."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)

    def _arriendo(self):
        return json.loads(Path(self.root, ".lanzar", tick_plazo.TICK_PLAZO).read_text())

    def _adquirir(self, ahora, yo=222, plazo=10.0, es_vivo=lambda _p: True, muertos=None):
        return tick_plazo.adquirir_tick(
            self.root, avisar=lambda _m: None, tomar_flock=lambda: object(),
            ahora=ahora, yo=yo, plazo_s=plazo, es_vivo=es_vivo,
            matar=(muertos.append if muertos is not None else lambda _p: None))

    def test_renovar_extiende_el_propio(self):
        fin, _g = self._adquirir(100.0)
        nuevo = tick_plazo.renovar_arriendo(self.root, [fin], yo=222, ahora=105.0, plazo_s=10.0)
        self.assertEqual(nuevo, 115.0)
        self.assertEqual(self._arriendo()["fin"], 115.0)
        self.assertEqual(self._arriendo()["pid"], 222)

    def test_renovado_no_se_releva_donde_antes_si(self):
        fin, _g = self._adquirir(100.0)
        tick_plazo.renovar_arriendo(self.root, [fin], yo=222, ahora=108.0, plazo_s=10.0)
        muertos = []
        # A los 112 s el plazo original (110) habría vencido; el renovado (118) no.
        self.assertIsNone(self._adquirir(112.0, yo=333, muertos=muertos))
        self.assertEqual(muertos, [])
        self.assertEqual(self._arriendo()["pid"], 222)

    def test_sin_renovar_se_releva(self):
        self._adquirir(100.0)
        muertos = []
        self.assertIsNotNone(self._adquirir(112.0, yo=333, muertos=muertos))
        self.assertEqual(muertos, [222])

    def test_no_renueva_el_ajeno_tras_relevo(self):
        fin, _g = self._adquirir(100.0)
        self._adquirir(112.0, yo=333)
        ref = [fin]
        self.assertIsNone(tick_plazo.renovar_arriendo(self.root, ref, yo=222, ahora=113.0, plazo_s=10.0))
        self.assertEqual(ref, [fin])
        self.assertEqual(self._arriendo()["pid"], 333)

    def test_tick_renueva_antes_de_cada_lanzamiento_y_suelta_el_ultimo(self):
        renovados, borrados = [], []
        lanzados = iter(["s1", "s2", None])
        real = tick_plazo.renovar_arriendo

        def renovar(root, arriendo, **kw):
            renovados.append(arriendo[0])
            arriendo[0] += 1.0
            return arriendo[0]

        def correr(_nombre, _root, trabajar, **_kw):
            return trabajar()

        with mock.patch.object(tick_plazo, "adquirir_tick", return_value=(50.0, None)), \
                mock.patch.object(tick_plazo, "renovar_arriendo", side_effect=renovar), \
                mock.patch.object(tick_plazo, "borrar_arriendo",
                                  side_effect=lambda r, y, f: borrados.append(f)), \
                mock.patch.object(lanzar, "_try_flock", return_value=mock.Mock()), \
                mock.patch.object(lanzar, "lanzar_auto"), \
                mock.patch.object(lanzar, "try_launch_one", side_effect=lambda *a, **k: next(lanzados)), \
                mock.patch("consumidor.correr", side_effect=correr):
            self.assertEqual(lanzar.tick(self.root), "s2")
        self.assertIs(tick_plazo.renovar_arriendo, real)
        self.assertEqual(renovados, [50.0, 51.0, 52.0])
        self.assertEqual(borrados, [53.0])

if __name__ == "__main__":
    unittest.main()
