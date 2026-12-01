"""Identidad de un preview local; nunca mata por nombre ni por puerto solamente."""
from datetime import datetime
from ipaddress import ip_address
import os
from pathlib import Path
import re
import signal
import subprocess
import time


# Tope del cierre: se espera a que el puerto quede libre, sin escalar a SIGKILL.
ESPERA_CIERRE_S = 10.0
_INTERVALO_S = 0.1


def _grupo(pid: int) -> int | None:
    """Grupo de procesos de un PID observable; None si ya no existe."""
    try:
        return os.getpgid(pid)
    except (ProcessLookupError, PermissionError, OSError):
        return None


def _run(*args):
    r = subprocess.run(args, capture_output=True, text=True, env=dict(os.environ, LC_ALL="C"))
    if r.returncode not in (0, 1):
        raise ValueError(f'no se pudo observar {args[0]}: {r.stderr.strip()}')
    return r.stdout.strip()


def identity(pid):
    if not isinstance(pid, int) or isinstance(pid, bool) or pid <= 1:
        raise ValueError('PID inválido')
    started = _run('ps', '-p', str(pid), '-o', 'lstart=')
    if not started:
        return None
    rows = _run('lsof', '-a', '-p', str(pid), '-d', 'cwd', '-Fn').splitlines()
    paths = [row[1:] for row in rows if row.startswith('n')]
    if len(paths) != 1:
        # Cwd no observable (p. ej. directorio borrado): no se puede afirmar que
        # sea el preview del pedido, así que se trata como no-preview y el
        # cierre sigue. `_run` ya propaga cualquier error real de lsof.
        return None
    return {'pid': pid, 'started': started, 'cwd': str(Path(paths[0]).resolve())}


def listeners(port):
    if not isinstance(port, int) or isinstance(port, bool) or not 1 <= port <= 65535:
        raise ValueError('puerto inválido')
    return {int(p) for p in _run('lsof', '-nP', '-tiTCP:' + str(port), '-sTCP:LISTEN').splitlines()}


def loopback_listener(pid: int, port: int) -> bool:
    rows = _run('lsof', '-nP', '-a', '-p', str(pid), f'-iTCP:{port}', '-sTCP:LISTEN', '-Fn')
    addresses = [line[1:].rpartition(':')[0].strip('[]') for line in rows.splitlines()
                 if line.startswith('n')]
    try:
        return bool(addresses) and all(ip_address(host).is_loopback for host in addresses)
    except ValueError:
        return False


def _started(value):
    """Interpreta lstart inglés/español como fecha civil, sin zona horaria."""
    if not isinstance(value, str):
        return None
    match = re.fullmatch(r"(\S+)\s+(\d{1,2}|[A-Za-z]+\.?)\s+(\d{1,2}|[A-Za-z]+\.?)\s+(\d{2}):(\d{2}):(\d{2})\s+(\d{4})", value.strip())
    if not match:
        return None
    weekday, first, second, hour, minute, second_time, year = match.groups()
    weekdays = ("mon lun", "tue mar", "wed mié mie", "thu jue", "fri vie", "sat sáb sab", "sun dom")
    months = ("jan ene", "feb", "mar", "apr abr", "may", "jun", "jul", "aug ago", "sep sept", "oct", "nov", "dec dic")
    # ps C usa mes/día; ps español usa día/mes. No acepta fechas numéricas ambiguas.
    month, day = (second, first) if first.isdigit() else (first, second)
    month_number = next((i for i, names in enumerate(months, 1) if month.lower().rstrip(".") in names.split()), None)
    if month_number is None or not day.isdigit():
        return None
    try:
        civil = datetime(int(year), month_number, int(day), int(hour), int(minute), int(second_time))
    except ValueError:
        return None
    return civil if weekday.lower().rstrip(".") in weekdays[civil.weekday()].split() else None


def same_identity(observed, expected):
    """Exige PID, cwd y una fecha reconocida; desconocidos nunca coinciden."""
    if not observed or not expected:
        return False
    started = _started(observed.get('started'))
    return (isinstance(observed.get('pid'), int) and not isinstance(observed['pid'], bool)
            and observed['pid'] > 1 and isinstance(observed.get('cwd'), str) and bool(observed['cwd'])
            and observed['pid'] == expected.get('pid')
            and observed.get('cwd') == expected.get('cwd')
            and started is not None and started == _started(expected.get('started')))


def alive(preview):
    observed = identity(preview['pid'])
    return same_identity(observed, preview)


def stop(preview):
    observed = identity(preview['pid'])
    if observed is None:
        # El pid registrado murió: el puerto puede estar reutilizado por otro proyecto.
        return
    if observed is not None and not same_identity(observed, preview):
        raise ValueError('PID reutilizado o identidad distinta; no se envió señal')
    owners = listeners(preview['port'])
    grupo = _grupo(preview['pid']) if observed else None
    # `next dev` arranca en su propia sesión: quien escucha el puerto puede ser un
    # hijo del PID registrado. Se acepta solo si comparte su grupo; un listener de
    # otro grupo sigue siendo ajeno y no recibe señal.
    for owner in owners - {preview['pid']}:
        if grupo is None or _grupo(owner) != grupo:
            raise ValueError('el puerto tiene un listener ajeno; no se envió señal')
    hijos = owners - {preview['pid']}
    grupo_senalado = False
    if observed:
        if hijos:
            try:
                os.killpg(grupo, signal.SIGTERM)
                grupo_senalado = True
            except ProcessLookupError:
                pass
        else:
            os.kill(preview['pid'], signal.SIGTERM)
    # Sin escalamiento a SIGKILL. Con un solo PID se mantiene la comprobación
    # inmediata de siempre; con un grupo (el caso de `next dev`) se espera, como
    # máximo ESPERA_CIERRE_S, a que el hijo suelte el puerto antes de declarar
    # «aún activo». El mismo comando se puede repetir con seguridad.
    if not grupo_senalado:
        if same_identity(identity(preview['pid']), preview) or listeners(preview['port']):
            raise ValueError('preview aún activo; repite el cierre cuando termine')
        return
    deadline = time.monotonic() + ESPERA_CIERRE_S
    while same_identity(identity(preview['pid']), preview) or listeners(preview['port']):
        if time.monotonic() >= deadline:
            raise ValueError('preview aún activo; repite el cierre cuando termine')
        time.sleep(_INTERVALO_S)
