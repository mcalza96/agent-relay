"""TOKENS-SIN-HUECO: un salto de muestreo no se carga entero al día de cierre.

Tres candados con dobles, sin red, sin procesos y sin sesión:

1. dos muestras separadas por 23 h que cruzan medianoche escriben `hueco`,
   `desde` y `hasta`, y `tokens()`/`lineas()` atribuyen a hoy solo la parte
   proporcional del día (101087303 de 213 M en el caso fijo);
2. una muestra a los 11 min sigue contando el delta entero y sin `hueco`;
3. un hueco dentro del mismo día no cambia el total de ese día.

Ejecutar: `cd scripts && python3 -m unittest tests.unit.observe.test_tokens_sin_hueco`.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.observe_devs as observa_devs  # noqa: E402
import observe.pulse as pulso  # noqa: E402
import core.records as registros  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
AHORA = datetime.datetime(2026, 11, 30, 11, 10, 0, tzinfo=TZ)
INI_29 = datetime.datetime.fromisoformat("2026-11-29T11:38:15-03:00")
DELTA = 213_000_000
TOTALES_INI = {"entrada": 1_000_000, "cache": 2_000_000, "salida": 3_000_000}
TOTALES_FIN = {k: v + (DELTA if k == "cache" else 0)
               for k, v in TOTALES_INI.items()}


class LectorFalso:
    def __init__(self, por_sesion):
        self.por_sesion = por_sesion

    def crear(self, nombre, root):
        return self

    def detalle_sesion(self, sid):
        totales = self.por_sesion.get(sid)
        return {"totales": totales} if totales is not None else None


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.inbox = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.inbox, ".lanzar"))

    def sesiones(self):
        with open(os.path.join(self.inbox, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-tests": {"harness": "opencode", "id": "ses-x"}}, f)

    def muestras(self, ts, totales):
        with open(observa_devs.ruta_muestras(self.gestion), "w",
                  encoding="utf-8") as f:
            json.dump({"ses-x": {"ts": ts, "totales": totales}}, f)

    def filas(self):
        ruta = registros.ruta(self.gestion, "tokens")
        with open(ruta, encoding="utf-8") as f:
            return [json.loads(linea) for linea in f if linea.strip()]

    def foto(self):
        estado = pulso.Pulso(self.gestion, ahora=AHORA)
        estado.foto()
        return estado

    def rol(self, estado):
        return next(f for f in estado.tokens()["roles"] if f["buzon"] == "PM-tests")

    def linea(self, estado):
        return next(f for f in estado.lineas()["hoy"] if f["pm"] == "PM-tests")


class HuecoMedianocheTest(Base):
    """Criterio 1: 23 h cruzando medianoche no cargan 213 M a hoy."""

    def test_muestra_marca_hueco_con_desde_y_hasta(self):
        self.sesiones()
        self.muestras(INI_29.timestamp(), TOTALES_INI)
        filas = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA,
            crear_lector=LectorFalso({"ses-x": TOTALES_FIN}).crear)
        self.assertEqual(len(filas), 1)
        self.assertIs(filas[0].get("hueco"), True,
                      "un salto de 23 h debe marcarse como hueco")
        self.assertEqual(filas[0].get("desde"), INI_29.isoformat(timespec="seconds"))
        self.assertEqual(filas[0].get("hasta"), AHORA.isoformat(timespec="seconds"))
        self.assertEqual(self.filas()[0]["tokens"]["cache"], DELTA)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_tokens_y_lineas_atribuyen_a_hoy_solo_la_parte_del_dia(self):
        self.sesiones()
        self.muestras(INI_29.timestamp(), TOTALES_INI)
        observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA,
            crear_lector=LectorFalso({"ses-x": TOTALES_FIN}).crear)
        fin, medianoche = AHORA.timestamp(), datetime.datetime(
            2026, 11, 30, tzinfo=TZ).timestamp()
        esperado = DELTA - round(DELTA * (medianoche - INI_29.timestamp())
                                 / (fin - INI_29.timestamp()))
        self.assertNotEqual(esperado, DELTA)
        estado = self.foto()
        self.assertEqual(self.rol(estado)["hoy"]["tokens"], esperado,
                         "hoy no puede cargar el delta entero de ayer y hoy")
        self.assertEqual(self.linea(estado)["tok_pm"], esperado)


class SinHuecoTest(Base):
    """Criterio 2: la cadencia normal y un hueco del mismo día no cambian."""

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_muestra_a_los_11_min_no_lleva_hueco_y_cuenta_entera(self):
        self.sesiones()
        self.muestras(AHORA.timestamp() - 11 * 60, TOTALES_INI)
        filas = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA,
            crear_lector=LectorFalso({"ses-x": TOTALES_FIN}).crear)
        self.assertEqual(len(filas), 1)
        self.assertNotIn("hueco", filas[0])
        self.assertEqual(self.rol(self.foto())["hoy"]["tokens"], DELTA)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_hueco_dentro_del_mismo_dia_cuenta_el_delta_entero(self):
        self.sesiones()
        self.muestras(AHORA.timestamp() - 3 * 3600, TOTALES_INI)
        filas = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA,
            crear_lector=LectorFalso({"ses-x": TOTALES_FIN}).crear)
        self.assertIs(filas[0].get("hueco"), True)
        self.assertEqual(self.rol(self.foto())["hoy"]["tokens"], DELTA)


if __name__ == "__main__":
    unittest.main()
