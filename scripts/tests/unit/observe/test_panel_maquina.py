"""PANEL-MAQUINA: `relay panel` sin gestión muestra la máquina y los proyectos.

Candados del ticket: dos gestiones falsas registradas muestran los dos
proyectos y la memoria libre de la fila de carga más nueva; con una gestión el
texto de `relay panel <gestion> --una-vez` no cambia; el refresco de máquina no
agrega lecturas (conteo determinista de aperturas del lector, no `cpu_ms`);
sin productor dice CIEGO y el panel es solo vista.
"""
import datetime
import hashlib
import io
import json
import os
import re
import shutil
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.panel as panel       # noqa: E402
import observe.pulse as pulso       # noqa: E402
import core.records as registros   # noqa: E402
# Fixtures moved from `test_panel.py` (RUST-81 deleted it as an orphan
# suite; the shared `Base` stays here for the surviving panel suites).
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


# Texto literal de `panel.render(foto, 120, nombre="gestion", cada=2.0)` sobre
# la fixture de `test_panel.Base` DESPUÉS de PANEL-ANCHO, con el CPU del pie
# reemplazado por «—» porque `costo` se quitó de la foto para medir. La fila
# AHORA sustituye a las tres filas de «ahora» que antes iban en la tabla.
UNA_GESTION = """AHORA  vivos 2 · suites 0 · carga 2

FLUJO           1h    hoy                       GATE            1h    hoy         DEVS            1h    hoy
entregas         1      2                       espera p50    10 s   10 s         sesiones         1      1
merges           0      0                       espera p90    20 s   20 s         dur p50       10 m   10 m
devueltas        0      0                       dura p50       1 m    1 m         modelo-x         1      1
 rojo-dev        0      0                       dura p90       2 m    2 m         tok/entr.    ciego  ciego
 sin-rojo        0      0                       rojos            1      1         caché        ciego  ciego
1.ª pasada    100%   100% ████████              flaky          ▲ 1    ▲ 1          modelo-x    ciego  ciego
                                                incremental      0      0           caché      ciego  ciego
                                                completa         3      3
                                                cache            1      1
                                                rojo-infra       0      1

FONDO           1h   hoy*               ATASCOS
despertares      1      1               sin atascos
ticks omit.      1      1
CPU fondo        —  ciego

relay panel · gestion · 16:00:00 · refresco 2 s · — ms CPU
* costo-fondo cubre 0,1 h (retención del registro)"""


# Lo que mide el panel (`carga.maquina`), fijo para que el texto sea determinista.
MEDIDA = {"cubierto": True, "registro": None, "carga_1m": 2.0, "carga_5m": 1.5,
          "carga_15m": 1.2, "ncpu": 8, "mem_total_mb": 8000.0, "mem_libre_mb": 1234.5,
          "mem_recuperable_mb": 500.0,
          "top": [{"pid": 424, "cpu": 95.0, "rss_mb": 200.0, "nombre": "motor"}]}


class BaseMaquina(Base):
    """Dos gestiones falsas registradas en un fondo aislado (`AGENT_RELAY_DIR`)."""

    def setUp(self):
        super().setUp()
        self.medir_real = medir = panel.carga.maquina
        panel.carga.maquina = lambda: dict(MEDIDA)
        self.addCleanup(setattr, panel.carga, "maquina", medir)
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(self.casa, exist_ok=True)
        self.otra = os.path.join(self.tmp.name, "gestion2")
        shutil.copytree(self.gestion, self.otra)

    def registrar(self, gestiones):
        lineas = ["# generado por el test"]
        for repo, gestion in gestiones:
            lineas.append(f'[[proyecto]]\nrepo = "{repo}"\ngestion = "{gestion}"')
        with open(os.path.join(self.casa, "proyectos.toml"), "w",
                  encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def dos(self):
        self.registrar([("/tmp/proy-a", self.gestion),
                        ("/tmp/proy-b", self.otra)])

    def una(self):
        self.registrar([("/tmp/proy-a", self.gestion)])

    def fila_carga(self, gestion, minutos, libre, cpu=95.0, rss=200.0):
        fila = {
            "ts": self.iso(minutos), "buzon": gestion,
            "carga_1m": 2.0, "carga_5m": 1.5, "carga_15m": 1.2,
            "ncpu": 8, "mem_total_mb": 8000.0, "mem_libre_mb": libre,
            "mem_recuperable_mb": 500.0, "devs": 2, "suites": 1,
            "top": [{"pid": 424, "cpu": cpu, "rss_mb": rss, "nombre": "motor"}],
        }
        with open(registros.ruta(gestion, "carga"), "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def panel(self, argv=(), **kwargs):
        kwargs.setdefault("reloj", self.reloj())
        kwargs.setdefault("dormir", lambda s: None)
        kwargs.setdefault("tty", False)
        kwargs.setdefault("salida", io.StringIO())
        rc = panel.main(list(argv), casa=self.casa, **kwargs)
        return rc, kwargs["salida"].getvalue()


class MaquinaTest(BaseMaquina):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_dos_gestiones_muestran_los_proyectos_y_la_memoria_mas_nueva(self):
        """Rojo sin el fix: hoy `relay panel` exige una gestión."""
        self.fixtures()
        self.dos()
        self.fila_carga(self.gestion, 3, 100.0, cpu=11.0, rss=10.0)
        rc, texto = self.panel(["--una-vez"])
        self.assertEqual(rc, 0)
        self.assertIn("proy-a", texto)
        self.assertIn("proy-b", texto)
        self.assertIn("gestion2", texto)
        self.assertIn("mem libre 1234,5 / 8000 MB", texto)  # el medidor, no la fila
        self.assertNotIn("mem libre 100", texto)
        self.assertIn("MAQUINA", texto)
        self.assertIn("devs", texto)
        self.assertIn("suites", texto)
        self.assertIn("atascos", texto)
        self.assertIn("PRs en espera", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_prs_en_espera_cuenta_recibos_delivered_con_pr(self):
        """Rojo con la vieja aproximación (`entregas − merges`): sin gates,
        daba 0/CIEGO aunque hubiera PRs registradas sin integrar."""
        self.una()  # sin fixtures: `gates` no cubre, la vieja fórmula daba CIEGO
        lanzar = os.path.join(self.gestion, "inbox", ".lanzar")
        for pr, status in ((371, "delivered"), (373, "delivered"), (375, "closed")):
            with open(os.path.join(lanzar, f"pedido-{pr}.delivery"), "w",
                      encoding="utf-8") as f:
                json.dump({"id": f"pedido-{pr}", "pr": pr, "status": status}, f)
        rc, texto = self.panel(["--una-vez"])
        self.assertEqual(rc, 0)
        cabecera = next(l for l in texto.splitlines() if "PRs en espera" in l)
        tramo = slice(cabecera.index("PRs en espera"),
                      cabecera.index("PRs en espera") + len("PRs en espera"))
        fila = next(l for l in texto.splitlines() if l.startswith("proy-a · "))
        self.assertEqual(fila[tramo].strip(), "2", fila)  # columna PRs en espera
        for rotulo in ("devs", "suites", "atascos", "PRs en espera", "mergeadas hoy"):
            self.assertNotIn(rotulo, fila)  # PANEL-SIN-ROTULO: la cabecera ya rotula
        foto = panel.PanelMaquina(casa=self.casa, ahora=AHORA).refresco()
        self.assertEqual(foto["proyectos"][0]["prs_espera"], 2)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_maquina_sale_del_medidor_aunque_el_registro_este_vencido(self):
        """Rojo sin el fix: con la última fila de carga de hace 60 min, MAQUINA
        decía CIEGO aunque el panel pudiera medir la máquina (dueño 2026-11-26)."""
        self.fixtures()
        self.dos()
        self.fila_carga(self.gestion, 60, 100.0)
        estado = panel.PanelMaquina(casa=self.casa, ahora=AHORA)
        foto = estado.refresco()
        self.assertEqual(foto["maquina"]["mem_libre_mb"], 1234.5)
        self.assertEqual(foto["maquina"]["carga_1m"], 2.0)
        self.assertEqual(foto["maquina"]["ncpu"], 8)
        self.assertEqual(foto["maquina"]["top"][0]["nombre"], "motor")
        texto = panel.render_maquina(foto, 120)
        self.assertIn("1m 2  5m 1,5  15m 1,2", texto)
        self.assertIn("motor 95% 200 MB", texto)
        self.assertIn("sobre 8 CPU", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_carga_sin_productor_dice_ciego(self):
        self.dos()  # dos gestiones vacías y un medidor que no logra medir
        medir = panel.carga.maquina
        panel.carga.maquina = lambda: {"cubierto": False}
        self.addCleanup(setattr, panel.carga, "maquina", medir)
        rc, texto = self.panel(["--una-vez"])
        self.assertEqual(rc, 0)
        self.assertIn("MAQUINA", texto)
        self.assertIn("CIEGO:carga", texto)
        self.assertIn("top CIEGO:carga", texto)
        self.assertNotIn("mem libre 0", texto)
        estado = panel.PanelMaquina(casa=self.casa, ahora=AHORA)
        self.assertFalse(estado.refresco()["maquina"]["cubierto"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_campo_sin_muestreo_dice_ciego_y_no_inventa_cero(self):
        self.fixtures()
        self.una()
        fila = dict(MEDIDA, mem_libre_mb=None, top=None)
        texto = panel.render_maquina(panel.PanelMaquina(
            casa=self.casa, ahora=AHORA, medir=lambda: fila).refresco(), 120)
        self.assertIn("memoria CIEGO:carga", texto)
        self.assertIn("top CIEGO:carga", texto)
        self.assertNotIn("mem libre 0", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_json_una_linea_por_refresco_con_esquema_y_costo(self):
        self.fixtures()
        self.dos()
        self.fila_carga(self.gestion, 3, 100.0)
        pasos = [AHORA + datetime.timedelta(seconds=i) for i in range(2)]
        rc, texto = self.panel(["--json", "--refrescos", "2"],
                               reloj=self.reloj(pasos + pasos))
        self.assertEqual(rc, 0)
        lineas = texto.splitlines()
        self.assertEqual(len(lineas), 2)
        for linea in lineas:
            foto = json.loads(linea)
            self.assertEqual(foto["esquema"], 1)
            self.assertEqual(foto["maquina"]["mem_libre_mb"], 1234.5)
            self.assertEqual(len(foto["proyectos"]), 2)
            self.assertIn("cpu_ms", foto["costo"])
            self.assertIn("bytes", foto["costo"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_tty_no_emite_escapes_y_render_es_puro(self):
        self.fixtures()
        self.dos()
        self.fila_carga(self.otra, 1, 1234.5)
        rc, texto = self.panel(["--una-vez"])
        self.assertEqual(rc, 0)
        self.assertNotIn("\x1b", texto)
        foto = panel.PanelMaquina(casa=self.casa, ahora=AHORA).refresco()
        self.assertEqual(panel.render_maquina(foto, 80),
                         panel.render_maquina(foto, 80))
        self.assertTrue(all(len(x) <= 80
                            for x in panel.render_maquina(foto, 80).splitlines()))


class SinCambiosTest(BaseMaquina):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_una_gestion_el_texto_no_cambia(self):
        self.fixtures()
        self.una()
        rc, texto = self.panel([self.gestion, "--una-vez"])
        self.assertEqual(rc, 0)
        sin_cpu = re.sub(r"[\d,]+(?:\.\d+)? ms CPU", "— ms CPU", texto).rstrip()
        self.assertEqual(sin_cpu, UNA_GESTION)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_refresco_de_maquina_no_cuesta_el_doble_que_un_proyecto(self):
        """Conteo determinista de lecturas, no milisegundos de CPU.

        Rojo sin el fix: si `PanelMaquina.refresco` agregara un lector nuevo de
        la misma gestión, las aperturas del doble crecen y el candado cae sin
        depender de la carga de la máquina. `cpu_ms` sigue en la salida, pero
        ningún test lo compara.
        """
        self.fixtures()
        self.una()  # una gestión: la máquina no debe agregar una segunda lectura
        abrir_proyecto = AbridorContado()
        panel.Panel(self.gestion, abrir=abrir_proyecto, ahora=AHORA).refresco()
        self.assertGreater(abrir_proyecto.aperturas, 0)

        abrir_maquina = AbridorContado()
        panel.PanelMaquina(casa=self.casa, abrir=abrir_maquina,
                           ahora=AHORA).refresco()
        self.assertLessEqual(abrir_maquina.aperturas, abrir_proyecto.aperturas,
                             f"una gestión {abrir_maquina.aperturas} aperturas vs "
                             f"proyecto {abrir_proyecto.aperturas} aperturas")

        self.dos()  # dos gestiones: tampoco debe duplicar la lectura
        abrir_dos = AbridorContado()
        panel.PanelMaquina(casa=self.casa, abrir=abrir_dos,
                           ahora=AHORA).refresco()
        self.assertLess(abrir_dos.aperturas, 2 * abrir_proyecto.aperturas,
                        f"dos gestiones {abrir_dos.aperturas} aperturas vs "
                        f"proyecto {abrir_proyecto.aperturas} aperturas")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_diez_refrescos_dejan_el_arbol_byte_a_byte(self):
        self.fixtures()
        self.dos()
        self.fila_carga(self.otra, 1, 1234.5)
        estado = panel.PanelMaquina(casa=self.casa, ahora=AHORA)

        def huella():
            out = {}
            for raiz in (self.gestion, self.otra, self.casa):
                for carpeta, _, archivos in os.walk(raiz):
                    for nombre in archivos:
                        ruta = os.path.join(carpeta, nombre)
                        with open(ruta, "rb") as f:
                            out[os.path.relpath(ruta, self.tmp.name)] = \
                                hashlib.sha256(f.read()).hexdigest()
            return out

        antes = huella()
        for i in range(10):
            estado.refresco(AHORA + datetime.timedelta(seconds=i + 1))
        self.assertEqual(huella(), antes)


class PulsoTest(BaseMaquina):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ultima_carga_expone_la_fila_completa(self):
        self.fixtures()
        self.fila_carga(self.gestion, 3, 100.0)
        self.fila_carga(self.gestion, 1, 1234.5)
        estado = pulso.Pulso(self.gestion, ahora=AHORA)
        estado.foto()
        fila = estado.ultima_carga()
        self.assertTrue(fila["cubierto"])
        self.assertIsNone(fila["registro"])
        self.assertEqual(fila["mem_libre_mb"], 1234.5)
        self.assertEqual(fila["mem_total_mb"], 8000.0)
        self.assertEqual(fila["mem_recuperable_mb"], 500.0)
        self.assertEqual(fila["ncpu"], 8)
        self.assertEqual(fila["carga_1m"], 2.0)
        self.assertEqual(fila["carga_5m"], 1.5)
        self.assertEqual(fila["carga_15m"], 1.2)
        self.assertEqual(len(fila["top"]), 1)
        self.assertEqual(fila["top"][0]["nombre"], "motor")
        self.assertEqual(fila["devs"], 2)
        self.assertEqual(fila["suites"], 1)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_carga_dice_ciego(self):
        estado = pulso.Pulso(self.gestion, ahora=AHORA)
        estado.foto()
        self.assertEqual(estado.ultima_carga(),
                         {"cubierto": False, "registro": "carga"})

    def test_panel_mide_la_maquina_sin_leer_el_registro_de_carga(self):
        fuente = os.path.join(HERE, "..", "observe/panel.py")
        with open(fuente, encoding="utf-8") as f:
            texto = f.read()
        self.assertNotIn("carga.jsonl", texto)
        self.assertNotIn("ultima_carga", texto)  # MAQUINA no vuelve al registro vencible
        self.assertIn("carga.maquina", texto)

    def test_medidor_repite_el_ps_del_top_solo_cada_30_s(self):
        import launcher.load as carga
        llamadas, t = [], [1000.0]
        top = carga._top
        carga._top = lambda: llamadas.append(1) or []
        self.addCleanup(setattr, carga, "_top", top)
        carga._top_memo[:] = [None, None]
        for dt in (0, 10, 29.9, 30, 31):
            t[0] = 1000.0 + dt
            fila = self.medir_real(reloj=lambda: t[0])
            self.assertTrue(fila["cubierto"])
            self.assertIn("carga_1m", fila)
        self.assertEqual(len(llamadas), 2)


if __name__ == "__main__":
    unittest.main()
