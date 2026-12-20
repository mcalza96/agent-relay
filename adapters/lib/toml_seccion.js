// Minimal reader of one section of the project config
// (`.agent-relay/proyecto.toml`). The hook rules only need a string list and
// a string value, so this stays a small reader instead of a TOML dependency;
// the strict parser is the core's (`relay-config`), never this one.
import { readFileSync } from "node:fs";
import { join } from "node:path";

// Body of section `nombre` (its lines, joined), or null when absent.
export function seccion(texto, nombre) {
  let dentro = false;
  const cuerpo = [];
  for (const linea of String(texto || "").split("\n")) {
    const cabecera = linea.match(/^\s*\[([^\]]+)\]\s*(?:#.*)?$/);
    if (cabecera) {
      dentro = cabecera[1].trim() === nombre;
      continue;
    }
    if (dentro) cuerpo.push(linea);
  }
  return cuerpo.length ? cuerpo.join("\n") : null;
}

// `[nombre]` of the project config under `projectDir`, or null.
export function proyectoSeccion(projectDir, nombre) {
  try {
    const texto = readFileSync(join(projectDir || ".", ".agent-relay", "proyecto.toml"), "utf8");
    return seccion(texto, nombre);
  } catch {
    return null;
  }
}

// String list of `clave` inside a section body (`completa = ["a", 'b']`,
// possibly multiline). Empty when the key or its array is missing.
export function listaDeSeccion(cuerpo, clave) {
  const texto = String(cuerpo || "");
  const asignacion = texto.match(new RegExp(`(^|\\n)\\s*${clave}\\s*=`));
  if (!asignacion) return [];
  const inicio = texto.indexOf("[", asignacion.index);
  if (inicio < 0) return [];
  const salida = [];
  let actual = "";
  let comilla = null;
  for (let i = inicio + 1; i < texto.length; i++) {
    const c = texto[i];
    if (comilla) {
      if (c === comilla) {
        salida.push(actual);
        actual = "";
        comilla = null;
      } else actual += c;
    } else if (c === '"' || c === "'") comilla = c;
    else if (c === "]") break;
  }
  return salida;
}

// Quoted string value of `clave` inside a section body, or null.
export function valorDeSeccion(cuerpo, clave) {
  const texto = String(cuerpo || "");
  const m = texto.match(new RegExp(`(^|\\n)\\s*${clave}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`));
  const valor = m ? (m[2] ?? m[3] ?? "").trim() : "";
  return valor || null;
}
