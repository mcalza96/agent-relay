#!/bin/sh
# RESOURCES-SLOTS: 6-dev load experiment driver (before/after, same sampler).
#
# Usage: carga-ranuras.sh <relay-bin> <heavy_slots> <seconds> <outdir>
#
# Six workers loop `heavy burn` (a one-core CPU burner routed through the
# `relay recursos slot` shim, exactly like a dev shell) for <seconds> while
# `muestreo-carga.sh` samples load + worker CPU. The only difference between
# the before and after runs is <heavy_slots> in an isolated HOME.
set -u

relay=${1:?relay-bin}
ranuras=${2:?heavy_slots}
segundos=${3:?seconds}
salida=${4:?outdir}

aqui=$(dirname "$0")
casa=$salida/home
bin=$salida/bin
proyecto=$salida/proyecto
mkdir -p "$casa/.agent-relay" "$bin" "$proyecto/.agent-relay" "$salida/logs"

# Machine limit for the experiment (isolated HOME, the real one untouched).
printf '[resources]\nheavy_slots = %s\n' "$ranuras" > "$casa/.agent-relay/config.toml"

# The heavy program: one core for 20 s, argv[0] visible as heavy-burn-perl.
cat > "$bin/heavy" <<'EOF'
#!/bin/sh
exec perl -e '$0="heavy-burn-perl"; $e=time()+20; 1 while time()<$e' "$@"
EOF
chmod +x "$bin/heavy"
printf '[resources.heavy]\ncommands = ["heavy burn"]\n' > "$proyecto/.agent-relay/proyecto.toml"

# Materialize the shims (side effect of the resolver) and take their dir.
PATH="$bin:$PATH" HOME="$casa" "$relay" config env-cache --json "$proyecto" > "$salida/env.json" 2> "$salida/env.err"
shims=$(ls -td "$casa"/.agent-relay/shims/*/ 2>/dev/null | head -n 1)
[ -n "$shims" ] || { echo "no shims written"; cat "$salida/env.err"; exit 1; }

fin=$(( $(date +%s) + segundos ))
for i in 1 2 3 4 5 6; do
    (
        export HOME="$casa" PATH="$shims:$bin:$PATH"
        while [ "$(date +%s)" -lt "$fin" ]; do
            heavy burn >> "$salida/logs/dev-$i.log" 2>&1
            date +%s >> "$salida/logs/dev-$i.log"
        done
    ) &
done

sh "$aqui/muestreo-carga.sh" "$salida/muestra.tsv" "$segundos" 10 heavy-burn-perl
wait
awk 'END {print NR}' "$salida"/logs/dev-*.log > "$salida/quemas.txt"
echo "slots=$ranuras burns=$(awk '{s+=$1} END {print s}' "$salida/quemas.txt")"
