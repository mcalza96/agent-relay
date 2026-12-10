#!/bin/sh
# RESOURCES-SLOTS: load/CPU sampler for the 6-dev before/after comparison.
#
# Usage: muestreo-carga.sh <out.tsv> <duration_s> <interval_s> <pattern>
#
# Every <interval_s> seconds for <duration_s> seconds it appends one line:
#   epoch  load1  load5  load15  procs  cpu
# where procs/cpu count the processes whose command line matches <pattern>
# (the sampler's own awk is excluded by pid). macOS and Linux both work:
# load comes from `sysctl -n vm.loadavg` (`{ a b c }`) or /proc/loadavg.
set -u

salida=${1:?out.tsv}
duracion=${2:?duration_s}
intervalo=${3:?interval_s}
patron=${4:?pattern}

: > "$salida"
printf 'epoch\tload1\tload5\tload15\tprocs\tcpu\n' >> "$salida"

cargas() {
    if sysctl -n vm.loadavg 2>/dev/null | tr -d '{}' >/dev/null; then
        sysctl -n vm.loadavg 2>/dev/null | tr -d '{}'
    else
        awk '{print $1, $2, $3}' /proc/loadavg
    fi
}

fin=$(( $(date +%s) + duracion ))
while [ "$(date +%s)" -lt "$fin" ]; do
    ahora=$(date +%s)
    set -- $(cargas)
    yo=$$
    conteo=$(ps -Ao pid,%cpu,command | awk -v pat="$patron" -v yo="$yo" '
        NR > 1 && $0 ~ pat && $1 != yo { n++; cpu += $2 }
        END { printf "%d %.1f", n + 0, cpu + 0 }')
    printf '%s\t%s\t%s\t%s\t%s\n' "$ahora" "$1" "$2" "$3" "$conteo" >> "$salida"
    sleep "$intervalo"
done
