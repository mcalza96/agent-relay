"""PANEL-RAZONES: razones en vez de conteos en GATE y FONDO.

Candados: los porcentajes de la foto de prueba son los exactos (23 %, 21 %,
103 %, mayor 65 %); con 0 corridas la razón dice `—`, nunca `0 %` ni una
división por cero; con `cpu.cubierto` falso la línea dice `ciego`. Sin sesión,
sin git y sin capturas: todo sale de la foto ya calculada y de la cola ya leída.
"""
import os
import sys
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.pulse as pulso        # noqa: E402
from unit.observe.test_panel import AHORA, Base, AbridorContado  # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)
# Foto de prueba de la maqueta (Fable, §2): 13/56, 15/71, 3708000 ms y sweep.
ESPERADOS = ("rojas 13 (23 %)", "caché 15 de 71 (21 %)",
             "más larga 52,7 m (G-622)",
             "CPU 103 % de un núcleo (mayor: sweep 65 %)")


class RazonesTest(Base):
    def preparar(self, *, inicio_ts=AHORA.timestamp() - 3762):
        """Escribe una cola con un pedido terminado hoy y arma la foto de prueba."""
        self.fixtures()
        pedido = {"id": "G-622", "ticket": "G-622", "estado": "ok",
                  "fin": self.iso(10)}
        if inicio_ts is not None:
            pedido["inicio_ts"] = inicio_ts
        self.escribir("gate-cola", [pedido])
        estado = pulso.Pulso(self.gestion, ahora=AHORA)
        foto = estado.foto()
        for v in ("1h", "hoy"):
            foto["ventanas"][v]["gate"].update(
                rojos=13, completa=56, incremental=0, cache=15)
        foto["ventanas"]["1h"]["fondo"]["cpu"].update(
            total=3708000, por_tarea={"sweep": 2410200}, cubierto=True)
        return foto, estado

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_los_porcentajes_de_la_foto_de_prueba_son_los_exactos(self):
        foto, estado = self.preparar()
        razones = estado.razones(foto)
        self.assertEqual(razones["hoy"]["rojas"], (13, 56, 23))
        self.assertEqual(razones["hoy"]["cache"], (15, 71, 21))
        self.assertEqual(razones["larga"], (3162, "G-622"))
        self.assertEqual(razones["cpu"], (103, "sweep", 65))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_las_lineas_exactas_caben_en_60_80_y_120(self):
        foto, estado = self.preparar()
        foto["razones"] = estado.razones(foto)
        for ancho in (60, 80, 120):
            texto = panel.render(foto, ancho, modo=PLANO)
            for esperado in ESPERADOS:
                self.assertIn(esperado, texto, (ancho, esperado))
            self.assertTrue(all(estilo.ancho_visible(x) <= ancho
                                for x in texto.splitlines()), ancho)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_cero_corridas_dice_guion_no_por_ciento_ni_division_por_cero(self):
        foto, estado = self.preparar()
        for v in ("1h", "hoy"):
            foto["ventanas"][v]["gate"].update(
                rojos=0, completa=0, incremental=0, cache=0)
        foto["razones"] = estado.razones(foto)
        texto = panel.render(foto, 60, modo=PLANO)
        self.assertIn("corridas 0 · rojas 0 (—)", texto)
        self.assertIn("caché 0 de 0 (—)", texto)
        self.assertNotIn("0 %", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_cpu_sin_cobertura_dice_ciego(self):
        foto, estado = self.preparar()
        foto["ventanas"]["1h"]["fondo"]["cpu"]["cubierto"] = False
        foto["razones"] = estado.razones(foto)
        texto = panel.render(foto, 60, modo=PLANO)
        self.assertIn("FONDO CPU ciego", texto)
        self.assertNotIn("103 %", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_corrida_sin_inicio_no_es_la_mas_larga(self):
        foto, estado = self.preparar(inicio_ts=None)
        self.assertIsNone(estado.razones(foto)["larga"])
        foto["razones"] = estado.razones(foto)
        self.assertNotIn("más larga", panel.render(foto, 60, modo=PLANO))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_cola_no_aparece_el_bloque(self):
        self.fixtures()
        foto = self.foto()
        self.assertNotIn("razones", foto)
        self.assertNotIn("RAZONES", panel.render(foto, 120, modo=PLANO))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_el_panel_inyecta_razones_cuando_hay_cola(self):
        self.fixtures()
        self.escribir("gate-cola", [{"id": "G-1", "ticket": "G-1",
                                     "estado": "ok", "fin": self.iso(10),
                                     "inicio_ts": AHORA.timestamp() - 120}])
        self.assertIn("razones", self.foto())

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_derivar_razones_no_abre_archivos(self):
        self.fixtures()
        self.escribir("gate-cola", [{"id": "G-1", "ticket": "G-1",
                                     "estado": "ok", "fin": self.iso(10),
                                     "inicio_ts": AHORA.timestamp() - 120}])
        abrir = AbridorContado()
        estado = pulso.Pulso(self.gestion, ahora=AHORA, abrir=abrir)
        foto = estado.foto()
        antes = (abrir.aperturas, abrir.bytes)
        self.assertIsNotNone(estado.razones(foto))
        self.assertEqual((abrir.aperturas, abrir.bytes), antes)


if __name__ == "__main__":
    unittest.main()
