#!/bin/sh
# Ecosistema falso del contrato: corre *.prueba y emite JUnit XML.
# Sin Python ni Node como sujeto: el runner es sh y las pruebas son sh.
set -u

directorio="${1:-.}"
junit="${JUNIT:-$directorio/resultados.xml}"
total=0
casos=''

for prueba in "$directorio"/*.prueba; do
    [ -f "$prueba" ] || continue
    nombre=$(basename "$prueba" .prueba)
    total=$((total + 1))
    (cd "$directorio" && sh "$prueba") >/dev/null 2>&1
    if [ $? -eq 0 ]; then
        casos="$casos  <testcase classname=\"eco\" name=\"$nombre\" time=\"0.001\"/>\n"
    else
        casos="$casos  <testcase classname=\"eco\" name=\"$nombre\" time=\"0.001\"><failure message=\"fallo\"/></testcase>\n"
    fi
done

xml="<testsuite name=\"eco_falso\" tests=\"$total\">\n$casos</testsuite>\n"
printf '%b' "$xml" > "$junit"
printf 'JUnit: %s (%s pruebas)\n' "$junit" "$total"
