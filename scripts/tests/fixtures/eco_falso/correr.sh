#!/bin/sh
# Ecosistema falso del contrato: corre *.prueba y emite JUnit XML.
# Sin Python ni Node como sujeto: el runner es sh y las pruebas son sh.
# Un .prueba sale 0 (pasa), 1 (failure), 2 (error de carga, imprime el mensaje)
# o 3 (sin testcase: pase vacuo).
set -u

if [ $# -gt 0 ] && [ -f "$1" ]; then
    junit="${JUNIT:-resultados.xml}"
    lista="$*"
else
    directorio="${1:-.}"
    junit="${JUNIT:-$directorio/resultados.xml}"
    lista=$(ls "$directorio"/*.prueba 2>/dev/null || true)
fi
total=0
casos=''

for prueba in $lista; do
    [ -f "$prueba" ] || continue
    nombre=$(basename "$prueba" .prueba)
    mensaje=$(sh "$prueba" 2>&1)
    codigo=$?
    case "$codigo" in
        0) casos="$casos  <testcase classname=\"eco\" name=\"$nombre\" time=\"0.001\"/>\n"; total=$((total + 1));;
        1) casos="$casos  <testcase classname=\"eco\" name=\"$nombre\" time=\"0.001\"><failure message=\"fallo\"/></testcase>\n"; total=$((total + 1));;
        2) casos="$casos  <testcase classname=\"eco\" name=\"$nombre\" time=\"0.001\"><error message=\"$mensaje\"/></testcase>\n"; total=$((total + 1)); printf '%s\n' "$mensaje";;
        3) : ;;  # sin testcase: la suite queda vacía aunque el script salga 1
    esac
done

xml="<testsuite name=\"eco_falso\" tests=\"$total\">\n$casos</testsuite>\n"
printf '%b' "$xml" > "$junit"
printf 'JUnit: %s (%s pruebas)\n' "$junit" "$total"
[ "$total" -eq 0 ] && exit 1
exit 0
