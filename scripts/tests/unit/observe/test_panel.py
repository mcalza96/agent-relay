"""PANEL-VIVO: `relay panel` como vista pura y barata del `foto()` de PULSO.

Candados: rojo sin el módulo, `--una-vez` con cinco bloques y números de la
fixture, 0 bytes en 10 refrescos sin cambios y solo los bytes nuevos con 5
filas, render puro por ancho (sin líneas más largas que el ancho), JSON válido
por línea con `esquema: 1`, sin escapes sin TTY, sin importar `observa`/`dream`
y sin escribir en la gestión.
"""
import ast
import datetime
import hashlib
import io
import json
import os
import re
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.panel as panel       # noqa: E402
import observe.pulse as pulso       # noqa: E402
import core.records as registros   # noqa: E402

AHORA = datetime.datetime(2026, 11, 24, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
BLOQUES = ("FLUJO", "GATE", "DEVS", "FONDO", "ATASCOS")


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))

    def iso(self, minutos):
        t = AHORA.timestamp() - minutos * 60
        return datetime.datetime.fromtimestamp(t, AHORA.tzinfo).isoformat()

    def escribir(self, nombre, filas):
        path = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def escribir_lineas(self, nombre, lineas):
        path = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def fixtures(self, *, costo_desde=5):
        ancla = self.iso(970)
        self.escribir("gates", [
            {"inicio": ancla, "etapa": "fusionado", "resultado": "ok-incremental"},
            {"inicio": self.iso(30), "etapa": "entrega", "ticket": "A", "resultado": "ok"},
            {"inicio": self.iso(61), "etapa": "entrega", "ticket": "B", "resultado": "rojo"},
            {"inicio": self.iso(10), "etapa": "main-post-merge", "sha": "sha1", "resultado": "ok"},
            {"inicio": self.iso(5), "etapa": "fusionado", "tree": "t1", "resultado": "ok",
             "modo": "completo", "espera_s": 10, "duracion_s": 60},
            {"inicio": self.iso(15), "etapa": "fusionado", "tree": "t2", "resultado": "rojo",
             "espera_s": 20, "duracion_s": 120},
            {"inicio": self.iso(20), "etapa": "fusionado", "tree": "t2", "resultado": "ok",
             "espera_s": 8, "duracion_s": 55},
            {"inicio": self.iso(25), "etapa": "fusionado", "tree": "t3", "resultado": "cache",
             "modo": "cache"},
        ])
        self.escribir("metricas", [
            {"inicio": ancla, "rol": "pm", "fin": ancla},
            {"inicio": self.iso(20), "rol": "dev", "gen_ai.request.model": "modelo-x",
             "duracion_s": 600},
        ])
        self.escribir("costo-fondo", [
            {"inicio_s": AHORA.timestamp() - 5 * 60, "cpu_ms": 100, "tarea": "tick"},
            {"inicio_s": AHORA.timestamp() - costo_desde * 60, "cpu_ms": 50, "tarea": "reap"},
        ])
        self.escribir("carga", [
            {"ts": ancla, "devs": 0, "suites": 0, "carga_1m": 1.0},
            {"ts": self.iso(2), "devs": 2, "suites": 1, "carga_1m": 5.5},
        ])
        # `devs` sale del cupo (`wake_nucleo.vivos_en`), no del evento de carga:
        # dos reservas reclamadas en `.lanzar` mantienen el `vivos 2` de la
        # fixture (un `.json` en cola no cuenta como dev vivo).
        for id_ in ("dev-1", "dev-2"):
            with open(os.path.join(self.gestion, "inbox", ".lanzar", id_ + ".json.claim"),
                      "w", encoding="utf-8") as f:
                json.dump({"id": id_, "ticket": "T-" + id_}, f)
        self.escribir_lineas("wakes", [
            f"{ancla.replace('T', ' ')[:16]} -0300 archivo PM-x: 1 filas leídas",
            f"{self.iso(10).replace('T', ' ')[:16]} -0300 PM-x woke ses_1 for M-1",
        ])
        self.escribir_lineas("ticks", [f"{ancla} tick omitido: otro tick",
                                       f"{self.iso(4)} tick omitido: otro tick"])

    def reloj(self, pasos=()):
        """Reloj inyectado: devuelve los instantes dados, uno por llamada."""
        instantes = iter(pasos or [AHORA] * 50)
        return lambda: next(instantes)

    def foto(self, abrir=None):
        estado = panel.Panel(self.gestion, abrir=abrir, ahora=AHORA)
        return estado.refresco()


class AbridorContado:
    """Cuenta los bytes leídos por los cursores (`costo.bytes`)."""

    def __init__(self):
        self.aperturas = 0
        self.bytes = 0

    def __call__(self, path, modo="rb", *args, **kwargs):
        self.aperturas += 1
        real = open(path, modo, *args, **kwargs)
        padre = self

        class Envuelto:
            def read(self, n=-1):
                datos = real.read(n)
                padre.bytes += len(datos)
                return datos

            def seek(self, *args, **kwargs):
                return real.seek(*args, **kwargs)

            def __enter__(self):
                real.__enter__()
                return self

            def __exit__(self, *exc):
                return real.__exit__(*exc)

        return Envuelto()


class UnaVezTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_una_vez_sale_cero_con_cinco_bloques_y_numeros(self):
        self.fixtures()
        salida = io.StringIO()
        rc = panel.main([self.gestion, "--una-vez"], reloj=self.reloj(),
                        dormir=lambda s: None, tty=False, salida=salida)
        texto = salida.getvalue()
        self.assertEqual(rc, 0)
        for bloque in BLOQUES:
            self.assertIn(bloque, texto)
        self.assertRegex(texto, r"entregas\s+\d+\s+2\b")     # hoy: 2 entregas
        self.assertIn("AHORA  vivos 2", texto)  # fila AHORA: vivos medidos al pintar
        self.assertRegex(texto, r"rojos\s+\d+\s+1\b")         # hoy: 1 rojo
        self.assertNotIn("\x1b", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_tty_ignora_una_vez_y_no_emite_escapes(self):
        self.fixtures()
        salida = io.StringIO()
        rc = panel.main([self.gestion], reloj=self.reloj(),
                        dormir=lambda s: None, tty=False, salida=salida)
        self.assertEqual(rc, 0)
        self.assertNotIn("\x1b", salida.getvalue())
        self.assertIn("FLUJO", salida.getvalue())


class CostoTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_cero_bytes_en_diez_refrescos_y_solo_lo_nuevo(self):
        self.fixtures()
        abrir = AbridorContado()
        estado = panel.Panel(self.gestion, abrir=abrir, ahora=AHORA)
        self.assertGreater(estado.refresco()["costo"]["bytes"], 0)  # historia
        for i in range(10):
            f = estado.refresco(AHORA + datetime.timedelta(seconds=i + 1))
            self.assertEqual(f["costo"]["bytes"], 0, f"refresco {i + 1}")
        nuevas = [{"inicio": self.iso(1), "etapa": "entrega",
                   "ticket": f"N-{i}", "resultado": "ok"} for i in range(5)]
        texto = ("\n".join(json.dumps(x, ensure_ascii=False) for x in nuevas) + "\n")
        with open(registros.ruta(self.gestion, "gates"), "a", encoding="utf-8") as f:
            f.write(texto)
        f = estado.refresco(AHORA + datetime.timedelta(seconds=20))
        self.assertEqual(f["costo"]["bytes"], len(texto.encode("utf-8")))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_json_una_linea_por_refresco_con_esquema_y_costo(self):
        self.fixtures()
        salida = io.StringIO()
        pasos = [AHORA + datetime.timedelta(seconds=i) for i in range(3)]
        rc = panel.main([self.gestion, "--json", "--refrescos", "3"],
                        reloj=self.reloj(pasos + pasos), dormir=lambda s: None,
                        tty=False, salida=salida)
        self.assertEqual(rc, 0)
        lineas = salida.getvalue().splitlines()
        self.assertEqual(len(lineas), 3)
        for linea in lineas:
            foto = json.loads(linea)
            self.assertEqual(foto["esquema"], 1)
            self.assertIn("bytes", foto["costo"])
            self.assertIn("cpu_ms", foto["costo"])


class RenderTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_render_puro_y_ninguna_linea_pasa_del_ancho(self):
        self.fixtures()
        foto = self.foto()
        foto.pop("costo", None)
        for ancho in (80, 120):
            uno = panel.render(foto, ancho)
            self.assertEqual(uno, panel.render(foto, ancho))
            self.assertTrue(all(len(x) <= ancho for x in uno.splitlines()))
        self.assertNotEqual(panel.render(foto, 80), panel.render(foto, 120))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_bajo_80_apila_los_bloques(self):
        self.fixtures()
        texto = panel.render(self.foto(), 60)
        lineas = texto.splitlines()
        self.assertTrue(any(x.strip() == "ATASCOS" for x in lineas))
        self.assertFalse(any("FLUJO" in x and "DEVS" in x for x in lineas))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ciego_y_asterisco_por_retencion(self):
        self.fixtures()
        os.remove(registros.ruta(self.gestion, "ticks"))
        ciego = panel.render(self.foto(), 120)
        self.assertIn("CIEGO:ticks", ciego)
        self.fixtures(costo_desde=120)
        corto = panel.render(self.foto(), 120)
        self.assertIn("*", corto)
        self.assertIn("retención del registro", corto)


class AislamientoTest(Base):
    def test_no_importa_observa_ni_dream_y_no_escribe(self):
        fuente = (os.path.join(HERE, "..", "observe/panel.py"))
        with open(fuente, encoding="utf-8") as f:
            arbol = ast.parse(f.read())
        modulos = set()
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Import):
                modulos.update(a.name.split(".")[0] for a in nodo.names)
            elif isinstance(nodo, ast.ImportFrom):
                modulos.add((nodo.module or "").split(".")[0])
        self.assertFalse(modulos & {"observa", "dream", "curses", "subprocess"})
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Name) \
                    and nodo.func.id == "open":
                for arg in nodo.args[1:]:
                    if isinstance(arg, ast.Constant) and re.search(
                            r"[wax+]", str(arg.value)):
                        self.fail("panel abre para escritura")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_diez_refrescos_dejan_arbol_byte_a_byte(self):
        self.fixtures()
        estado = panel.Panel(self.gestion, ahora=AHORA)

        def huella():
            out = {}
            for raiz, _, archivos in os.walk(self.gestion):
                for nombre in archivos:
                    path = os.path.join(raiz, nombre)
                    with open(path, "rb") as f:
                        out[os.path.relpath(path, self.gestion)] = hashlib.sha256(
                            f.read()).hexdigest()
            return out

        antes = huella()
        for i in range(10):
            estado.refresco(AHORA + datetime.timedelta(seconds=i + 1))
        self.assertEqual(huella(), antes)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_consola_con_tty_restaura_pantalla_al_interrumpir(self):
        self.fixtures()
        salida = io.StringIO()

        def interrumpir(_):
            raise KeyboardInterrupt

        rc = panel.main([self.gestion, "--refrescos", "2"],
                        reloj=self.reloj(), dormir=interrumpir,
                        tty=True, salida=salida)
        self.assertEqual(rc, 0)
        self.assertIn("\x1b[?1049h", salida.getvalue())
        self.assertIn("\x1b[?1049l", salida.getvalue())


if __name__ == "__main__":
    unittest.main()
