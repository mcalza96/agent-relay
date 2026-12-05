"""PANEL-RAPIDO-LANZABLES R3: demanda perezosa y foto del barrido.

La demanda de una gestión ajena sale de un archivo con vigencia de a lo más
una pasada; sin archivo, vencido o ilegible se cierra fail-closed (hay
demanda). La escritura corta en el primer lanzable, sin construir la lista.
Sin sesión ni capturas: todo con dobles.
"""
import hashlib
import json
import os
import tempfile
from integracion import integracion  # noqa: E402  # RUST-52: launchable planning runs in the binary
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from unittest import mock

import tests  # noqa: F401 — aísla el candado global y el turno de suite
import board.launchable as lanzables  # noqa: E402
import core.projects as proyectos  # noqa: E402
import core.thresholds as umbrales  # noqa: E402

TURNO = 42
AHORA = 1_700_000_000.0


@integracion
@worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
class DemandaBarridoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "gestion")
        os.makedirs(self.gestion, exist_ok=True)
        memo = mock.patch.object(lanzables, "_memo_demanda", return_value=tmp.name)  # RUST-52: the binary reads memo_dir
        memo.start()
        self.addCleanup(memo.stop)
        digesto = hashlib.sha256(os.path.realpath(self.gestion).encode()).hexdigest()
        self.path = os.path.join(tmp.name, digesto[:24] + ".json")
        ruta = mock.patch.object(lanzables, "_ruta_demanda_memo",
                                 return_value=self.path)
        ruta.start()
        self.addCleanup(ruta.stop)
        turno = mock.patch.object(proyectos, "turno_actual", return_value=TURNO)
        turno.start()
        self.addCleanup(turno.stop)

    def escribir(self, *, demanda=True, turno=TURNO, ts=AHORA):
        with open(self.path, "w", encoding="utf-8") as f:
            json.dump({"gestion": os.path.realpath(self.gestion), "turno": turno,
                       "ts": ts, "demanda": demanda}, f)

    def test_sin_archivo_hay_demanda(self):
        self.assertTrue(lanzables.demanda_de_barrido(self.gestion, ahora=AHORA))

    def test_archivo_vencido_hay_demanda(self):
        self.escribir(demanda=False)
        self.assertTrue(lanzables.demanda_de_barrido(
            self.gestion, ahora=AHORA + umbrales.barrido_intervalo_s + 1))

    def test_archivo_de_otra_gestion_hay_demanda(self):
        with open(self.path, "w", encoding="utf-8") as f:
            json.dump({"gestion": "/otra", "turno": TURNO, "ts": AHORA,
                       "demanda": False}, f)
        self.assertTrue(lanzables.demanda_de_barrido(self.gestion, ahora=AHORA))

    def test_turno_mas_viejo_de_una_pasada_hay_demanda(self):
        self.escribir(demanda=False, turno=TURNO - 2)
        self.assertTrue(lanzables.demanda_de_barrido(self.gestion, ahora=AHORA))

    def test_archivo_vigente_devuelve_la_demanda_leida(self):
        self.escribir(demanda=False)
        self.assertFalse(lanzables.demanda_de_barrido(self.gestion, ahora=AHORA))
        self.escribir(demanda=True)
        self.assertTrue(lanzables.demanda_de_barrido(self.gestion, ahora=AHORA))

    def test_escribir_corta_en_el_primer_lanzable(self):
        entregadas = []

        def falso_iter(gestion, lector=None):
            entregadas.append(gestion)
            yield {"ticket": "T-BLOQUEADO", "motivo": "dependencia abierta: T-OTRA"}
            yield {"ticket": "T-LISTO", "motivo": None}
            raise AssertionError("la demanda no debe calcular toda la lista")

        with mock.patch.object(lanzables, "_iter_sin_cupo", falso_iter):
            self.assertTrue(lanzables.escribir_demanda(self.gestion, ahora=AHORA))
        self.assertEqual(entregadas, [self.gestion])
        with open(self.path, encoding="utf-8") as f:
            dato = json.load(f)
        self.assertTrue(dato["demanda"])
        self.assertEqual(dato["turno"], TURNO)
        self.assertEqual(dato["ts"], AHORA)

    def test_escribir_sin_lanzables_anota_que_no_hay_demanda(self):
        def falso_iter(gestion, lector=None):
            yield {"ticket": "T-BLOQUEADO", "motivo": "sin PM dueño para la lane"}

        with mock.patch.object(lanzables, "_iter_sin_cupo", falso_iter):
            self.assertFalse(lanzables.escribir_demanda(self.gestion, ahora=AHORA))
        self.assertFalse(lanzables.demanda_de_barrido(self.gestion, ahora=AHORA))


if __name__ == "__main__":
    unittest.main()
