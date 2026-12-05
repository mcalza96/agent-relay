"""Machine-quota wiring (CUPO-MAQUINA, owner 2026-11-24): one case table."""
import ast
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- real source of the moved module

NOMBRES, SANOS = ("agent", "portafolio", "costos"), (100.0, False)

# (case, vivos, demanda, steps): "D" via decidir, "P" direct, "V" adds vivos
# mid-case, "F" snapshots logs (read-only check at end). motivo None ->
# assertIsNone, ("in", s) -> assertIn, else assertEqual.
CASOS = [
    ("dos_gestiones_ocho_no_lanzan", {"agent": 8, "costos": 8}, {"agent": True, "costos": True}, [
        ("D", "agent", {"proyectos": ("agent", "costos")}, False, "sin cupo de máquina (16/12)"),
        ("D", "costos", {"proyectos": ("agent", "costos")}, False, "sin cupo de máquina (16/12)")]),
    ("presta_vacio", {"agent": 4, "portafolio": 4}, {"agent": True}, [("D", "agent", {}, True, None)]),
    ("cupo_va_a_c_con_demanda", {"agent": 4, "portafolio": 4}, {"agent": True, "costos": True}, [
        ("D", "agent", {}, False, "parte justa llena (4/4) y costos espera"),
        ("D", "costos", {}, True, None)]),
    ("prestamo_no_mata_devs", {"agent": 6}, {"agent": True, "costos": True}, [
        ("F",), ("D", "agent", {}, False, "parte justa llena (6/4) y costos espera")]),
    ("sin_registro_tope_maquina", {"agent": 11}, {}, [
        ("P", {"tope": 12, "gestiones": []}, True, None), ("V", "agent", 1),
        ("P", {"tope": 12, "gestiones": []}, False, "sin cupo de máquina (12/12)")]),
    ("reutiliza_conteo_lanzador", {}, {}, [
        ("P", {"tope": 12, "gestiones": [], "vivos_local": 12}, False, "sin cupo de máquina (12/12)")]),
    ("disco_bajo_rechaza", {}, {}, [("D", "agent", {"recursos": (12.0, False)}, False, "free disk 12 GB < 20 GB")]),
    ("memoria_baja_rechaza", {}, {}, [("D", "agent", {"recursos": (100.0, True)}, False, ("in", "low memory"))]),
    ("sanos_lanzan", {}, {}, [("D", "agent", {"recursos": SANOS}, True, None)]),
]


class CupoMaquinaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestiones, self.estados, self.demanda = {}, {}, {}
        for nombre in NOMBRES:
            gestion = os.path.join(self.tmp.name, nombre + "-gestion")
            os.makedirs(os.path.join(gestion, "inbox", ".lanzar"))
            self.gestiones[nombre] = gestion
        parche = mock.patch.object(wake_nucleo, "estado_pedido", side_effect=self._estado)
        parche.start()
        self.addCleanup(parche.stop)

    def _estado(self, entry, root, **kw):
        return self.estados.get(entry.get("session"), "terminal")

    def _demanda_de(self, gestion):
        return self.demanda.get(os.path.basename(os.path.realpath(gestion)).split("-")[0], False)

    def vivos(self, nombre, cantidad):
        log = os.path.join(self.gestiones[nombre], "inbox", ".lanzar", "log")
        with open(log, "a", encoding="utf-8") as f:
            for i in range(cantidad):
                sid = f"{nombre}-{i}"
                self.estados[sid] = "vivo"
                f.write(json.dumps({"id": sid, "session": sid, "ticket": "T-" + sid}) + "\n")

    def decidir(self, nombre, tope=12, proyectos=None, recursos=SANOS):
        return wake_nucleo.puede_lanzar(self.gestiones[nombre], tope=tope, recursos=recursos,
            gestiones=[self.gestiones[p] for p in proyectos or NOMBRES], tiene_demanda=self._demanda_de)

    def snapshot_logs(self):
        return {g: sorted(p.name for p in Path(os.path.join(r, "inbox", ".lanzar")).iterdir())
                for g, r in self.gestiones.items()}

    def test_casos(self):
        for nombre, vivos, demanda, pasos in CASOS:
            self.setUp()  # fresh fixture per subTest (old tests had one setUp each)
            with self.subTest(nombre):
                self.demanda = dict(demanda)
                for n, c in vivos.items(): self.vivos(n, c)
                foto = None
                for paso in pasos:
                    op = paso[0]
                    if op == "V": self.vivos(paso[1], paso[2])
                    elif op == "F": foto = self.snapshot_logs()
                    else:
                        if op == "D":
                            puede, motivo = self.decidir(paso[1], **paso[2])
                        else:
                            puede, motivo = wake_nucleo.puede_lanzar(
                                self.gestiones["agent"], **{"recursos": SANOS, **paso[1]})
                        (self.assertTrue if paso[-2] else self.assertFalse)(puede)
                        ref = paso[-1]
                        if ref is None: self.assertIsNone(motivo)
                        elif isinstance(ref, tuple): self.assertIn(ref[1], motivo or "")
                        else: self.assertEqual(motivo, ref)
                if foto is not None: self.assertEqual(self.snapshot_logs(), foto)
        self.assertEqual(umbrales.cupo_maquina, 12)
        self.assertEqual(wake_nucleo.MAX_GLOBAL, umbrales.cupo_maquina)

    def test_lanzables_y_lanzar_consumen_puede_lanzar(self):
<<<<<<< HEAD
        # RUST-52: el cupo lo decide el binario (`plan.lanzables`/`plan.sin_cupo`);
        # `lanzables` es puente fino (llama, no decide) y `lanzar` sigue usando
        # `puede_lanzar` hasta que el motor sea dueño del tick (RUST-53A).
        raiz = Path(__file__).resolve().parents[3]
        puente = (raiz / script("lanzables")).read_text(encoding="utf-8")
        arbol = ast.parse(puente)
        llamadas = [n for n in ast.walk(arbol)
                    if isinstance(n, ast.Call)
                    and ((isinstance(n.func, ast.Attribute)
                          and n.func.attr == "puede_lanzar")
                         or (isinstance(n.func, ast.Name)
                             and n.func.id == "puede_lanzar"))]
        self.assertEqual(llamadas, [], "el puente no decide cupo en Python")
        self.assertIn("plan.lanzables", puente)
        self.assertIn("plan.sin_cupo", puente)
        tick = (raiz / script("lanzar")).read_text(encoding="utf-8")
        arbol = ast.parse(tick)
        llamadas = [n for n in ast.walk(arbol)
                    if isinstance(n, ast.Call)
                    and ((isinstance(n.func, ast.Attribute)
                          and n.func.attr == "puede_lanzar")
                         or (isinstance(n.func, ast.Name)
                             and n.func.id == "puede_lanzar"))]
        self.assertTrue(llamadas, "lanzar aún consume puede_lanzar")
>>>>>>> c5abd846

    def test_lanzables_muestra_la_parte_llena_y_traduce_el_tope(self):
        # RUST-52: el puente no traduce ni decide; reenvía las filas del binario
        # (`plan.lanzables`) tal cual, incluido el `motivo` ya traducido.
        import board.launchable as lanzables
        filas = [{"ticket": "QQ-1",
                  "motivo": "parte justa llena (4/4) y costos espera"},
                 {"ticket": "QQ-2", "motivo": "sin cupo"}]
        with mock.patch.object(lanzables, "_respuesta",
                               return_value={"filas": filas}) as espia:
            salida = lanzables.lanzables("alguna-gestion")
        self.assertEqual(salida, filas)
        self.assertEqual(espia.call_args[0][0], "plan.lanzables")


if __name__ == "__main__":
    unittest.main()
