#!/usr/bin/env python3
"""Un solo archivo de umbrales por proyecto (UMBRALES-UNICO).

Defaults globales aqui (`POR_DEFECTO`); cada proyecto ajusta los suyos en la
seccion `[topes]` de `.agent-relay/proyecto.toml`, que abre SOLO
`dw/contrato.py` (enmienda 19:4x). El json de la gestion sigue vigente como
parcial heredado, para no cambiar conducta fuera del cambio de fuente. Lo leen
los 3 `wake.py` (`adapters/*/wake.py`), las alertas del barrido (`reap_finished`,
bloqueos, `pr_watch`) y el gate de `dev_worktree` (`gate_tope_s`); las
claves `dp_*` quedan reservadas para EJEC-DP
(encolado: STOP 30 min solo al PO, 60 min tambien al rol tecnico, enjambre 10 min,
atasco 15 min + 3 wakes), que las leera cuando se implemente.

Solo stdlib. `leer()` nunca muta la cache: retorna una copia. Sin archivo rigen
los defaults (movimiento puro: mismos valores que los literales anteriores).
Un archivo invalido o ilegible no tumba a nadie: `leer()` avisa en voz alta por
stderr y cae a los defaults.
"""
from __future__ import annotations

import json
import os
import sys
import time
import tomllib

from core import receipt_contract as contrato  # único lector de `.agent-relay/proyecto.toml`

ARCHIVO = "umbrales.json"
TABLA_TOPES = "topes"  # sección del config único; la abre contrato, no este módulo

# Segundos por minuto, ms por segundo y por minuto, minutos por hora: las
# conversiones de unidad tambien viven aqui para que ningun lector necesite
# literales de tiempo. No son ajustables por proyecto.
SEG_POR_MIN = 60
MS_POR_SEG = 1000
# MS_POR_MIN es conversion de unidades (ms por minuto), no un umbral
# ajustable: vive fuera de POR_DEFECTO y ningun proyecto lo sobrescribe.
MS_POR_MIN = 60_000
MIN_POR_HORA = 60

# LOTE-CHICOS: ventana de medición de 24 h. El lapso vive aquí para que ningún
# lector lo construya con literales de tiempo.
VENTANA_METRICAS_S = 24 * MIN_POR_HORA * SEG_POR_MIN

# PULSO-RELOJES (dueño 2026-11-26 14:2x): fracción máxima del CPU del resto
# del fondo que PULSO puede gastar en una hora. Fuera de POR_DEFECTO: ese dict
# es el candado con la lista exacta de defaults históricos.
pulso_tope_fraccion = 0.10

# DESPERTAR-POR-EVENTO (dueño 2026-11-26, opción a): con el PM ocupado, el
# proceso que nació con el mensaje vuelve a mirar cada tanto (el mismo paso de
# los drivers del proyecto) hasta `dp_turno_sin_tokens_s`, y sale.
despertar_poll_s = 20

# BARRIDO-MAQUINA (decision del dueno 2026-11-24, "hazlo con tus recomendaciones";
# P y minimo aprobados por el dueno 2026-11-26 05:3x): presupuesto `P` de una
# pasada y piso por proyecto con trabajo. Del perfil medido en el ticket: una
# pasada normal tarda 148-182 s, el reap 0,4-6,1 s y la pasada colgada de 754 s
# es la que hay que cortar. Con P=300 un proyecto solo agota una pasada normal,
# el outlier vence y se anota; con tres proyectos con trabajo el reparto inicial
# es de 100 s y lo que uno no usa pasa a los siguientes. El piso de 60 s evita
# que un proyecto con trabajo quede en cero. Viven aqui, fuera de POR_DEFECTO,
# por la misma razon que el intervalo: son topes de la maquina, no umbrales que
# un proyecto pueda sobrescribir.
barrido_presupuesto_s = 300
barrido_cuota_minima_s = 60

# RELOJ-SIN-REPOSO R5: cuánto del registro de `pmset` se guarda en caché.
# Constante de máquina, fuera de POR_DEFECTO por el mismo candado que las
# anteriores: ese dict se compara literal en `test_umbrales`.
reposo_cache_s = 48 * 3600

# CONFIRMACION-ARRANQUE (WAKE-ARRANQUE, decision wake-agnostico 2026-11-21):
# tras `enviar`, el nucleo consulta `estado(sid)` hasta `arranque_espera_s`;
# si la sesion no queda `ocupada`, reintenta `enviar` una sola vez con la
# misma espera. Viven aqui y no como literales en `despertar.py` (el mismo
# patron que `barrido_intervalo_s`: constantes del archivo unico, fuera de
# POR_DEFECTO, que es un candado con la lista exacta de defaults historicos).
arranque_espera_s = 60
arranque_poll_s = 2

# ANCLA-CON-PENDIENTES (D4, decision del dueno 2026-11-26): tope de tiempo
# para calcular el bloque de pendientes que `relay ancla` agrega al ancla.
# El VALOR lo fija el dueno: el dev deja solo el nombre, sin inventar numero.
# `None` = sin tope acordado todavia (sin deadline activo); el PO lleva la
# constante al dueno y la completa cuando decida el valor. Fuera de
# POR_DEFECTO por el mismo candado que las constantes de maquina: ese dict
# es la lista exacta de defaults historicos y test_umbrales lo compara literal.
pendientes_tope_s = None

# DRENADOR-SIN-BUCLE-ACTIVO: tope (s) de la espera del drenador entre eventos.
drenador_espera_max_s = 1.0

# LIBRO-GATE-INDEXADO (dueño 2026-11-28): tope de avisos que quedan en la fila
# liviana del libro; el resto va al archivo de detalle. Fuera de POR_DEFECTO:
# es la forma del registro, no un umbral que un proyecto pueda sobrescribir.
libro_gate_avisos_k = 20

# PANEL-TOKENS (dueño 2026-12-01): cadencia del muestreo de tokens de PO/PM.
# Lo dispara el despertar del rol (M-2666); sin tope golpearía el puerto en
# cada mensaje, con el subprocess de hasta 30 s de #940.
# Fuera de POR_DEFECTO por el mismo candado que `reposo_cache_s`: es un tope de
# máquina, no un umbral que un proyecto pueda sobrescribir.
tokens_muestreo_cada_s = 600

# REGLAS-ENTREGA-COMPLETAS (dueño 2026-12-01): presupuesto del conjunto
# `gate_siempre` que `entregar` corre en el paso de reglas. Antes 30 s (el
# conjunto se curaba a mano en `test_gate_siempre_completo.py`); sube a 60 s
# para cobrar las cinco reglas que más rechazan entregas y sigue por debajo de
# `reglas_entrega_s` (120 s, tope del paso). Fuera de POR_DEFECTO por el mismo
# candado que `barrido_presupuesto_s`: es un presupuesto de ejecución, no un
# umbral que un proyecto pueda sobrescribir. El lector no lleva el número
# escrito: lo toma de aquí.
gate_siempre_presupuesto_s = 60

# Los lectores externos al puerto aún piden la clave con prefijo de harness;
# una regla comun resuelve por sufijo, sin que el nucleo nombre a ninguno.
class _Umbrales(dict):
    def __missing__(self, clave):
        comun = clave.partition("_")[2] if isinstance(clave, str) else ""
        if comun in self:
            return self[comun]
        raise KeyError(clave)


# Defaults globales = valores historicos (no cambiar sin decision del dueno).
POR_DEFECTO: dict[str, float] = _Umbrales({
    # El nucleo agnostico no trae espera propia (solo stdlib, candado EJEC-0C):
    # cada driver pasa la suya, ya resuelta del archivo del proyecto.
    # Frescura de un turno `inProgress` (rancio = sesion muerta). El adapter la
    # recibe del puerto con este nombre neutral (FRONTERA-CERO-PUERTO).
    "ocupada_frescura_s": 15 * 60,
    # Barrido: nudge tras IDLE, jubilada tras STALE.
    "idle_s": 20 * 60,
    "stale_s": 12 * 3600,
    # Aviso de dev terminado: solo lo fresco (cubre reap cada minuto y
    # barrido cada 15) y tope para un job en segundo plano sin cierre.
    "recent_ms": 30 * 60 * 1000,
    "job_tope_ms": 30 * 60 * 1000,
    # Borrado: nada con actividad en la ventana; bloqueo: sin leer.
    "inactividad_min": 60,
    "bloqueo_stale_min": 10,
    # DEV-DETENIDO-DESPIERTA: minutos lanzado sin commit y sin dev vivo a partir
    # de los cuales el motor declara la espera `resume`. Vive aquí, como los
    # otros relojes, para que el proyecto lo ajuste en `[topes]` sin tocar código.
    "detenido_min": 30,
    # Pausa con dueno: empujon y aviso al PO.
    "pausa_idle_s": 5 * 60,
    "pausa_alerta_s": 15 * 60,
    # Un merge reciente no es un cierre pendiente (lo esta cerrando el PO).
    "gracia_cierre_min": 30,
    # Tope del gate de dev_worktree (antes TOPE_GATE en ese archivo).
    "gate_tope_s": 900,
    # REGLAS-EN-ENTREGAR: tope para prefirma y gate_reglas en sincronia.
    "reglas_entrega_s": 120,
    # UN-AVISO-POR-ESTADO: ventana corta para juntar avisos de máquina sobre
    # el mismo ticket en un solo mensaje y despertar. Vive aquí, con los
    # relojes, no como tope escrito en `messaging/routing.py`.
    "aviso_ventana_s": 120,
    # WAKE-AGRUPADO: un [aviso]/[oportunidades] que llega dentro de esta
    # ventana tras el último despertar del buzón espera al siguiente en vez
    # de abrir un turno. Vive aquí, con los relojes, no como constante suelta.
    "ventana_wake_s": 300,
    # Umbrales del dream (p90 de tickets/gates sanos, DREAM-UMBRALES): 0 =
    # sin umbral (sin umbral vigente no hay atípicos; 0 nunca cuenta como
    # «todo es atípico», ver `dream.umbrales`). Los aplica el dueño
    # editando <gestion>/umbrales.json, nunca el dream.
    "ticket_p90_s": 0,
    "gate_p90_s": 0,
    # Cita mínima en caracteres para `dream validar-atipicos` (CITA-MINIMA):
    # la evidencia (cita literal) más corta se rechaza. La aplica el dueño
    # editando <gestion>/umbrales.json, nunca el dream (solo la lee vía
    # `umbrales.leer`).
    "cita_minima": 20,
    # Ventana por defecto de `wake.py --activos`.
    "activos_min": 10,
    # Reservadas para EJEC-DP (encolado): STOP sin cambio 30 min solo al PO,
    # 60 min tambien al rol tecnico; enjambre 10 min; atasco 15 min + 3 wakes.
    "dp_stop_min": 30,
    "dp_po_tecnica_min": 60,
    "dp_enjambre_min": 10,
    "dp_atasco_min": 15,
    "dp_atasco_wakes": 3,
    # VIGILANTE-TURNOS (dueño 2026-11-19, M-721): turno dev busy sin
    # actualizacion de ninguna parte del turno mas alla de esto se corta
    # (300 s = 5 min; los atipicos de dream fueron 17-22 min colgados).
    "dp_turno_sin_tokens_s": 300,
    # TURNO-TRABADO-B (dueño M-1333, corrección M-1338 vía M-94/M-95):
    # alarma de busy largo con tool en running: solo avisa, no aborta.
    "busy_largo_min": 20,
    # PO-PROACTIVO (dueño 2026-11-20, M-309/M-311): `check` despierta al PO
    # con la lista de oportunidades cuando algo lleva quieto mas alla de esto
    # (fila reported, PR registrado, vigilancia agotada).
    "po_espera_min": 10,
    # CUPO-OCIOSO R2 (dueño M-2610): `check` avisa al PO cuando un lanzable
    # (motivo None en `inbox.lanzables`) lleva quieto mas de esto. La
    # elegibilidad NO vive aquí: la decide la función única del núcleo.
    "cupo_ocioso_min": 10,
    # M-598 (ESCALA-DUENO): pasado este numero de reenvios (wakes) de un
    # mismo sin-leer sin ack, `wake` entrega resumen en vez del cuerpo y
    # `check` marca ATASCO aunque la sesion siga activa. Vivia como
    # TOPE_REENVIOS en scripts/relay.py inbox.
    # Evidencia del 5: daño observado con 14 sin-leer reenviados 10-17 veces
    # (sesion activa sin ack, contexto llenado, check «sin atasco»); el
    # umbral de inactivo es 3 wakes (dp_atasco_wakes), asi que 5 da aire a
    # la sesion activa y corta a mitad de camino del daño observado.
    "dp_tope_reenvios": 5,
    # DESPERTAR-CON-MENSAJES (dueño 2026-11-27): topes del aviso que trae los
    # mensajes ya cargados. ~2 k tokens; por encima engorda el historial en
    # ráfagas y por debajo obliga a `read` en ráfagas (informe §4 y rec. 4).
    "dp_aviso_max_mensajes": 10,
    "dp_aviso_max_chars": 8000,
    # COMPACTAR-PM-ANTES (dueño 2026-11-27): contexto a partir del cual el
    # despertar pide compactar el buzón de gestión antes de entregar el aviso.
    "pm_compactar_tokens": 120_000,
    # PM-SESION-ROTA (M-2330): contexto acumulado a partir del cual se renueva
    # la sesión de un PM. Vive aquí para que el validador de [topes] acepte
    # la clave del proyecto; el valor efectivo lo fija .agent-relay/proyecto.toml.
    "pm_rotar_tokens": 150_000_000,
    # ASISTENTE-DUENO (dueño 2026-11-23): `check` avisa al asistente cuando un
    # [al-dueño] lleva más de esto sin un [decisión-dueño] que cite su M-NNN.
    "al_dueno_min": 10,
    # VIGIA-MECANICO: minutos que un rojo de main puede seguir sin pedido que
    # lo arregle antes de avisar al PO. Unico umbral nuevo del ticket; el
    # valor vive aqui y [topes] de proyecto.toml lo ajusta como los demas.
    "main_rojo_min": 10,
    # TOPES-POR-COHESION: tope de líneas de frontera.txt. Lo lee gate.boundary
    # desde [topes]; sin declararlo aquí, _validar rechazaba el bloque entero.
    "frontera_lineas": 0,
    # CAZA-BUGS-MUSE: sesiones efimeras de caza por dia calendario y tope de
    # filas del delta que entra al prompt. Viven aqui, no como literales en
    # `sweep/bug_hunt.py`; [topes] de proyecto.toml los ajusta como los demas.
    "caza_max_dia": 1,
    "delta_max_filas": 200,
    # POLITICA-TESTS §3: criterios del JUnit como datos (v1 solo avisa, sin
    # lectores propios: se leen con leer(), igual que el resto).
    "pt_fallos_max": 0,
    "pt_test_max_s": 10,
    # VIGIA-MEMORIA (decision del dueno 18:4x): cadencia del hilo del vigia
    # mientras corre una suite y tope de huella del grupo (MB) para killpg.
    # RECIBOS-SIN-BARRIDO-CUADRATICO punto 0 (dueno 2026-11-30 ~20:50): 60 s
    # mientras una muestra tarda mas de 1 s; vuelve a 5 cuando baje de 1 s.
    "vigia_intervalo_s": 60,
    "vigia_huella_mb": 2048,
    # AVISOS-SOLO-CON-ACCION: cada aviso va a quien debe actuar, una vez por
    # hecho. Un [encargo] de oportunidad sin leer pasado este plazo escala al
    # PO; una devolución solo calla si el PM despertó dentro de `pm_vivo_min`;
    # la lentitud del vigía se anota en la métrica cuando pasa `vigia_lento_s`.
    "aviso_pm_sin_leer_min": 30,
    "pm_vivo_min": 10,
    "vigia_lento_s": 2,
    # PULSO-RELOJES (enmienda 19:4x): los dos relojes se registran AQUI, no como
    # literales sueltos. El plist instalado ya corre a 120 s y el barrido usa
    # 300 s para no reactivar marcas recientes; ningun valor cambia respecto
    # a los literales que reemplazan.
    "barrido_intervalo_s": 120,
    "kick_intervalo_s": 300,
    "gate_disco_min_gb": 20, "relay_procesos_alarma": 200,  # GUARDA-RECURSOS floors
})

# PULSO-RELOJES (enmienda 19:4x): un solo registro. No es un dict nuevo: son
# las claves de intervalo de POR_DEFECTO; el período se lee de ahí, sin copias.
RELOJES = tuple(k for k in POR_DEFECTO if k.endswith("_intervalo_s"))

# Correspondencia entre la clave del reloj y la `tarea` del jsonl (el período
# sigue viviendo solo en POR_DEFECTO). La consume la tabla de PULSO; `None` es
# un reloj sin productor en costo-fondo (se muestra «sin corridas»).
TAREA_DE_RELOJ = {
    "barrido_intervalo_s": "sweep",
    "kick_intervalo_s": "tick",
    "vigia_intervalo_s": None,
}

# Alias derivados: el valor vive solo en POR_DEFECTO; los lectores que ya usan
# `umbrales.barrido_intervalo_s` siguen funcionando sin cambiar conducta.
barrido_intervalo_s = POR_DEFECTO["barrido_intervalo_s"]

# GATE-COLA (disposicion 2 del dueno 2026-11-24, M-4005): 2 suites del gate
# a la vez en la cola visible. Fuera de POR_DEFECTO por el mismo candado que
# reap_alarma_s: ese dict es un candado global con la lista exacta de defaults
# historicos y test_umbrales la compara literal. 2 por defecto (antes 1; el
# semaforo original dejaba pasar 2). La lee el worker (`gate_cola._concurrencia`).
gate_concurrencia = 2

# GATE-CONCURRENCIA-3 (dueño 11:4x): el valor efectivo se lee de config, no se
# cambia la constante de arriba. Nivel máquina (`~/.agent-relay/config.toml`,
# sección `[topes]`) porque los turnos del gate son globales. `AGENT_RELAY_DIR`
# es el mismo override de solo-tests que usa `proyectos.base`. Sin caché: se
# relee en cada llamada para que un cambio no exija reiniciar el worker.
CONFIG_NOMBRE = "config.toml"


def ruta_config() -> str:
    """Ruta del config.toml de la máquina: el resolvedor es `proyectos.base`."""
    from core.projects import base  # perezoso: proyectos ya importa umbrales
    return os.path.join(base(), CONFIG_NOMBRE)


def _aviso_config(ruta: str, motivo: str, nombre: str = "gate_concurrencia",
                  valor=gate_concurrencia) -> None:
    try:
        print(f"[bloqueo] {ruta}: {motivo}; {nombre} = {valor}", file=sys.stderr)
    except OSError:
        pass


def _topes_config(ruta: str, nombre: str, valor):
    """La tabla [topes] de config.toml, o None si no aplica; nunca lanza.

    Unico lector del config de máquina: lo comparten los topes del gate
    (GATE-CONCURRENCIA-3 y ENTREGA-SIN-INANICION).
    """
    try:
        with open(ruta, "rb") as f:
            datos = tomllib.load(f)
    except FileNotFoundError:
        return None
    except (OSError, tomllib.TOMLDecodeError) as exc:
        _aviso_config(ruta, f"config.toml ilegible ({exc})", nombre, valor)
        return None
    topes = datos.get("topes")
    if topes is None:
        return None
    if not isinstance(topes, dict):
        _aviso_config(ruta, "[topes] no es una tabla", nombre, valor)
        return None
    return topes


def gate_concurrencia_efectiva() -> int:
    """Suites del gate: `[topes].gate_concurrencia` de config.toml, o el default.

    Relee el archivo en cada llamada (sin caché), así que cambiar el config se
    ve en el próximo reclamo sin reiniciar. Nunca lanza: sin archivo rige el
    default `gate_concurrencia`; si está roto o el valor no es un entero >= 1,
    avisa por stderr y usa el default.
    """
    ruta = ruta_config()
    topes = _topes_config(ruta, "gate_concurrencia", gate_concurrencia)
    if topes is None:
        return gate_concurrencia
    valor = topes.get("gate_concurrencia")
    if valor is None:
        return gate_concurrencia
    if isinstance(valor, bool) or not isinstance(valor, int) or valor < 1:
        _aviso_config(ruta, f"gate_concurrencia inválido ({valor!r})")
        return gate_concurrencia
    return valor


# GATE-CARRIL-ENTREGA (dueño 2026-11-30, «haz ambas palancas»): cupo extra
# para entregas que no esperan detrás de un merge. Fuera de POR_DEFECTO por el
# mismo candado que gate_concurrencia. 0 apaga el carril; inválido o ausente,
# default 1 con aviso (fail-closed). Lo sirve `relay gate` (`carril.cupo`).
gate_carril_entrega = 1


def gate_carril_entrega_efectiva() -> int:
    """Carril extra: `[topes].gate_carril_entrega` de config.toml, o el default.

    Misma lectura sin caché que `gate_concurrencia_efectiva`; a diferencia de
    ella, 0 es válido (apaga el carril) y solo negativos/no enteros son
    inválidos. Nunca lanza.
    """
    ruta = ruta_config()
    topes = _topes_config(ruta, "gate_carril_entrega", gate_carril_entrega)
    if topes is None:
        return gate_carril_entrega
    valor = topes.get("gate_carril_entrega")
    if valor is None:
        return gate_carril_entrega
    if isinstance(valor, bool) or not isinstance(valor, int) or valor < 0:
        _aviso_config(ruta, f"gate_carril_entrega inválido ({valor!r})",
                      "gate_carril_entrega", gate_carril_entrega)
        return gate_carril_entrega
    return valor


# CUPO-MAQUINA (dueño 2026-11-24): tope de devs vivos en la máquina, repartido
# en partes justas entre los proyectos registrados (12/3 = 4). Fuera de
# POR_DEFECTO por el mismo candado que gate_concurrencia/reap_alarma_s: ese
# dict es la lista literal que test_umbrales compara completa. Lo lee
# wake_nucleo.puede_lanzar y, a través de él, lanzables y lanzar. El 12 es el
# ejemplo del dueño, no un literal del núcleo (antes MAX_GLOBAL = 10).
cupo_maquina = 12

# REAP-COSTO (decision del dueno 2026-11-22): tope de duracion de una pasada del
# reap. Fuera de POR_DEFECTO: ese dict es un candado global con la lista exacta
# de defaults historicos y este umbral es nuevo. El mismo archivo lo lee wake.py.
reap_alarma_s = 30

# ESTADO-NO-ES-MENSAJE (decision 4 del dueno 2026-11-27): minutos que una clave
# de estado debe permanecer activa para que el fondo emita UN [al-dueño] al
# asistente. Fuera de POR_DEFECTO por el mismo candado literal que reap_alarma_s:
# ese dict es la lista exacta de defaults historicos y test_umbrales la compara.
alarma_dueno_min = 15

# TICKET-PREVIO (mejora, OK dueno 2026-11-23): margen minimo (tope - lineas) para
# que `lanzables` avise de un archivo de Files que ya casi no cabe. Fuera de
# POR_DEFECTO por el mismo candado literal que reap_alarma_s; lo lee lanzables.
margen_alerta = 25

# PULSO-DEVUELTAS (enmienda del PO 2026-11-25, M-1145): ventana de ±30 min
# para decidir si un test fallido en el rojo de otro ticket dentro de ese
# margen hace infra los dos rojos. Fuera de POR_DEFECTO por el mismo candado
# que reap_alarma_s: ese dict es la lista literal que test_umbrales compara
# completa. Lo lee `pulso._es_infra` en cada clasificación (no como literal).
rojo_infra_ventana_s = 30 * 60

# CUOTA-AGOTADA (ticket aprobado 2026-11-21): si el mensaje del proveedor no
# trae hora de reanudación, se pausa el harness este número de minutos. Vive
# fuera de POR_DEFECTO por el mismo motivo que reap_alarma_s: ese dict es un
# candado global con la lista exacta de defaults históricos y test_umbrales lo
# compara literal. TOPES-CONFIG lo llevará a config.toml. Lo leen los adapters
# al reconocer su propio mensaje (la hora explícita gana sobre este umbral).
cuota_reanudar = 60

# RECIBO-PR-TERMINAL (ampliacion M-2096): una linea sin dev y sin movimiento
# mas de esto se ofrece al PO para descarte. Fuera de POR_DEFECTO por el mismo
# candado que reap_alarma_s/cuota_reanudar: esa lista es literal y test_umbrales
# la compara completa. Lo lee `inbox._oportunidades`; el indicador de lineas
# quietas por PM alimenta a MEJORA-CICLO.
LINEA_QUIETA_MIN = 30

# LANZAR-AUTO (F2 de CUPO-OCIOSO): tope de lanzamientos automaticos por tick.
# Fuera de POR_DEFECTO por el mismo candado que reap_alarma_s/cuota_reanudar/
# LINEA_QUIETA_MIN: ese dict es un candado global con la lista exacta de
# defaults historicos y test_umbrales lo compara literal. Lo lee `lanzar`.
lanzar_auto_por_tick = 1

# TICK-PLAZO (dueño M-929, OK al plazo duro 2026-11-26): plazo duro de un tick
# del lanzador. VALOR PROPUESTO por el dev, no definitivo: el dueño decide antes
# del merge. Medición estable (ver reports/TICK-PLAZO.md): el incidente duró
# 46 min = 2760 s (ticket), la lectura de DB ya está acotada a 60 s
# (`PLAZO_DB_S`) y el límite del CLI es 300 s (`_LIMITE_CLI_S`). 180 s = 3 × el
# plazo de DB, por debajo del límite del CLI y 1/15 del incidente: deja holgura
# para un tick lento sin repetir el bloqueo de 46 min.
# Fuera de POR_DEFECTO por el mismo candado que lanzar_auto_por_tick.
tick_plazo_s = 180

# TICK-PLAZO (alcance 1): tope de una lectura JSON del tick, tanto por línea
# individual como por el total de bytes del log de la cola que lee `_reap_failed`.
# El log real crece sin cota (673 KB / 775 líneas el 2026-11-26) y cada línea se
# parseaba con `json.loads` en un bucle (`_json.scanner_call`). Solo importan las
# entradas recientes, así que se lee la cola y se descarta cualquier línea mayor
# que el tope. Fuera de POR_DEFECTO por el mismo candado que tick_plazo_s.
tick_json_max_bytes = 256 * 1024

# Defaults for improvement-cycle snapshots; keep operational thresholds intact.
MEJORA_POR_DEFECTO = {"intervalo_h": 1, "n_minima": 5}

_CACHE: dict[str, tuple[float, dict]] = {}


def _gestion_de(origen: str) -> str | None:
    """La gestion a la que pertenece `origen` (repo, gestion o buzon)."""
    o = os.path.abspath(origen)
    if os.path.basename(o) == "inbox":
        return os.path.dirname(o)
    if os.path.isdir(o) and os.path.isfile(os.path.join(o, ARCHIVO)):
        return o
    try:
        import core.config as gestion  # type: ignore
    except ImportError:
        return None
    try:
        return gestion.raiz_gestion(o)
    except Exception:
        return None


def ruta(origen: str | None = None) -> str | None:
    """Ruta del `umbrales.json` del proyecto, o None si no hay."""
    if origen is None:
        return None
    g = _gestion_de(origen)
    if not g:
        return None
    p = os.path.join(g, ARCHIVO)
    return p if os.path.isfile(p) else None


def _validar(datos, path: str) -> dict:
    if not isinstance(datos, dict):
        raise ValueError(f"{path}: el umbral raiz debe ser un objeto JSON")
    for clave, valor in datos.items():
        if clave not in POR_DEFECTO:
            raise ValueError(f"{path}: umbral desconocido {clave!r}")
        if isinstance(valor, bool) or not isinstance(valor, (int, float)):
            raise ValueError(f"{path}: {clave} debe ser numero, no {valor!r}")
        if valor < 0:
            raise ValueError(f"{path}: {clave} no puede ser negativo")
    return datos


def _aviso(ruta: str, motivo: str) -> None:
    try:
        print(f"[bloqueo] {ruta}: {motivo}; rigen los defaults", file=sys.stderr)
    except OSError:
        pass


def _repo_de(origen: str | None) -> str | None:
    """Directorio del proyecto cuya config consulta `contrato.leer`.

    Sube desde `origen` (repo, gestion o buzon) hasta encontrar la config que
    decide `contrato.ruta`. Solo comprueba existencia: ningun modulo abre el
    toml fuera de `contrato.py`.
    """
    if origen is None:
        return None
    o = os.path.abspath(origen)
    nivel = os.path.dirname(o) if os.path.isfile(o) else o
    for _ in range(6):
        if contrato.ruta(nivel) is not None:
            return nivel
        superior = os.path.dirname(nivel)
        if superior == nivel:
            break
        nivel = superior
    return None


def leer(origen: str | None = None) -> dict:
    """Umbrales efectivos: defaults + parcial heredado + `[topes]` del config.

    Nunca lanza: sin archivo rigen los defaults en silencio; un archivo invalido
    o ilegible avisa en voz alta por stderr (marca `[bloqueo]`) y cae a los
    defaults, para que un config roto no tumbe los wakes en segundo plano.
    El toml lo abre solo `dw.contrato.leer`; aqui se valida su tabla `[topes]`.
    """
    merged = dict(POR_DEFECTO)
    # Parcial heredado: sigue vigente para no cambiar conducta fuera del cambio
    # de fuente. El toml manda si ambos definen la misma clave.
    path = ruta(origen)
    if path is not None:
        try:
            mtime = os.path.getmtime(path)
            cached = _CACHE.get(path)
            if cached is not None and cached[0] == mtime:
                merged.update(cached[1])
            else:
                with open(path, encoding="utf-8") as f:
                    datos = _validar(json.load(f), path)
                merged.update(datos)
                _CACHE[path] = (mtime, datos)
        except (OSError, ValueError) as exc:
            _aviso(path, f"umbrales invalidos ({exc})")
    # Fuente nueva: `[topes]` de `.agent-relay/proyecto.toml`, leida por
    # contrato.leer (unico modulo que abre el toml).
    repo = _repo_de(origen)
    if repo is not None:
        cfg = contrato.leer(repo)
        topes = cfg.get(TABLA_TOPES) if isinstance(cfg, dict) else None
        if topes is not None:
            if not isinstance(topes, dict):
                _aviso(contrato.RUTA_CONFIG, "[topes] debe ser una tabla")
            else:
                try:
                    datos = _validar(topes, contrato.RUTA_CONFIG)
                except ValueError as exc:
                    _aviso(contrato.RUTA_CONFIG, f"topes invalidos ({exc})")
                else:
                    merged.update(datos)
    return dict(merged)


def ahora_ms() -> int:
    """Ahora en ms de epoch (la unidad que comparan recent/job)."""
    return int(time.time() * MS_POR_SEG)


# PANEL-ESTILO (decisión del dueño 2026-11-25, recalibrada con siete días de
# datos): tabla única del semáforo del panel. Vive fuera de POR_DEFECTO por el
# mismo candado que `gate_concurrencia`: ese dict es la lista literal que
# `test_umbrales` compara completa. `panel.py` no lleva ningún número de
# umbral; todos los límites se leen de aquí con `nivel(clave, valor)`.
#
# `sentido="menor"`: bueno si valor <= bueno, regular si <= regular, malo si no.
# `sentido="mayor"`: bueno si valor >= bueno, regular si >= regular, malo si no.
# Las unidades son las de la tabla de la propuesta: carga por núcleo, porcentaje
# de memoria disponible, minutos en los gate y en la duración de sesión,
# millones de tokens por entrega y porcentaje de caché.
SEMAFORO: dict[str, dict] = {
    "carga":           {"bueno": 0.75, "regular": 1.5,  "sentido": "menor"},
    "memoria":         {"bueno": 45,   "regular": 25,   "sentido": "mayor"},
    "gate_espera_p50": {"bueno": 1,    "regular": 3,    "sentido": "menor"},
    "gate_espera_p90": {"bueno": 3,    "regular": 10,   "sentido": "menor"},
    "gate_dura_p50":   {"bueno": 3,    "regular": 5,    "sentido": "menor"},
    "gate_dura_p90":   {"bueno": 5,    "regular": 10,   "sentido": "menor"},
    "flaky":           {"bueno": 0,    "regular": 2,    "sentido": "menor"},
    "primera_pasada":  {"bueno": 70,   "regular": 50,   "sentido": "mayor"},
    "dur_sesion_p50":  {"bueno": 12,   "regular": 20,   "sentido": "menor"},
    "tok_entrega_p50": {"bueno": 5,    "regular": 10,   "sentido": "menor"},
    "cache":           {"bueno": 95,   "regular": 90,   "sentido": "mayor"},
    # atasco: el umbral real vive en `dp_atasco_min` / `LINEA_QUIETA_MIN` (no
    # se crea uno nuevo). `valor` es la razón minutos/umbral: <= 1 sin alerta,
    # > 1 sobre el umbral, > 2 sobre el doble. No se lee config aquí.
    "atasco":          {"bueno": 1,    "regular": 2,    "sentido": "menor"},
    # atraso: razón atraso/período (la misma regla que atasco, sin número
    # nuevo). > 1 amarillo, > 2 rojo; lo calcula `pulso.relojes`.
    "atraso":          {"bueno": 1,    "regular": 2,    "sentido": "menor"},
    "cpu_panel":       {"bueno": 50,   "regular": 100,  "sentido": "menor"},
}

BUENO, REGULAR, MALO, CIEGO = "bueno", "regular", "malo", "ciego"


def nivel(clave: str, valor) -> str:
    """Nivel del semáforo para un valor ya en las unidades de `SEMAFORO`.

    Sin dato (None, bool) da `ciego`: falta de dato no es dato malo. Quien
    consume el JSON puede llamar a esta función; el nivel no va en `--json`.
    """
    if valor is None or isinstance(valor, bool) or not isinstance(valor, (int, float)):
        return CIEGO
    regla = SEMAFORO[clave]
    bueno, regular = regla["bueno"], regla["regular"]
    if regla["sentido"] == "mayor":
        if valor >= bueno:
            return BUENO
        return REGULAR if valor >= regular else MALO
    if valor <= bueno:
        return BUENO
    return REGULAR if valor <= regular else MALO
