//! Fuente y texto del árbol generado (REGISTRO-TRAS-MERGE A).
//!
//! El texto es función pura de archivos commiteados (config y roles versionados) y el
//! hash es reproducible en cualquier clon.

/// This file, as the workspace names it: part of the generator.
pub(crate) const FUENTE: &str = file!();
/// The closed key list the README prints: also part of the generator.
pub(crate) const FUENTE_CLAVES: &str = relay_config::local::FUENTE;

use serde_json::Value;
use std::collections::BTreeMap;

use crate::arbol_limpieza::limpiar;

/// Versión mínima de la skill cuando la config no la declara.
pub const SKILL_MIN: &str = "0.10.0";

/// `str()` de Python para los escalares que la config admite.
fn py_str(valor: &Value) -> String {
    match valor {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        resto => serde_json::to_string(resto).unwrap_or_default(),
    }
}

/// Falsedad como en Python (vacío, nulo, falso o cero): no entra al papel.
fn veraz(valor: &Value) -> bool {
    match valor {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn acciones_de(lista: &Value) -> Option<String> {
    if !veraz(lista) {
        return None;
    }
    match lista {
        Value::Array(items) => Some(items.iter().map(py_str).collect::<Vec<_>>().join(", ")),
        // Config patológica (un escalar donde va una lista): Python uniría
        // sus caracteres; aquí se toma el valor entero.
        otro => Some(py_str(otro)),
    }
}

/// Foto sanitizada de la fuente real: config y roles versionados.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fuente {
    pub papeles: Vec<String>,
    pub po: String,
    pub portavoz: String,
    pub skill_min: String,
}

/// Arma la fuente desde la config ya fusionada (tabla `roles`, `skill_min`).
#[must_use]
pub fn fuente_de(
    roles: &BTreeMap<String, Value>,
    po: &str,
    portavoz: &str,
    skill_min: Option<&str>,
) -> Fuente {
    let mut papeles = Vec::new();
    let mut nombres: Vec<&String> = roles.keys().collect();
    nombres.sort();
    for rol in nombres {
        let entrada = roles.get(rol).cloned().unwrap_or(Value::Null);
        let mapa = entrada.as_object();
        let campo = |k: &str| mapa.and_then(|m| m.get(k));
        let mut partes = vec![rol.clone()];
        if let Some(b) = campo("buzon").filter(|v| veraz(v)) {
            partes.push(format!("buzón {}", py_str(b)));
        }
        if let Some(a) = campo("acciones").and_then(acciones_de) {
            partes.push(a);
        }
        papeles.push(format!("- {}", limpiar(&partes.join(" · "))));
    }
    Fuente {
        papeles,
        po: po.to_string(),
        portavoz: portavoz.to_string(),
        skill_min: skill_min
            .filter(|s| !s.is_empty())
            .unwrap_or(SKILL_MIN)
            .to_string(),
    }
}

/// Los tres archivos generados, como texto determinista de lo versionado.
#[must_use]
pub fn contenidos(f: &Fuente) -> BTreeMap<String, String> {
    let minimo = f.skill_min.as_str();
    let po = f.po.as_str();
    let portavoz = f.portavoz.as_str();
    let aviso = "Generado por `relay generar` desde la fuente real (config y roles \
                 versionados). No editar a mano: se regenera en una PR cuando cambia \
                 la config. Sin datos privados: ni IDs de sesión, ni rutas de máquina, \
                 ni contenido de buzones.";
    let claves = relay_config::local::LOCAL_KEYS
        .map(|k| format!("`{k}`"))
        .join(", ");
    let readme = format!(
        "# .agent-relay\n\nEste proyecto usa **agent-relay** (skill \
         `agent-relay`, versión mínima `{minimo}`).\n\nAntes de tocar \
         nada:\n\n1. Carga la skill (versión mínima `{minimo}`).\n2. Regístrate: \
         `relay registrar --rol <rol>`.\n3. Lee `ORG.md` y `FLUJO.md`.\n\n\
         `local.toml` (no versionado) solo puede fijar estas claves, que \
         mandan sobre `proyecto.toml` en esa máquina: {claves}.\n\n`gestion` no está en esa lista: en `local.toml` solo rellena el hueco cuando `proyecto.toml` no declara ninguna (no manda sobre lo versionado). Para una gestión externa también valen las variables `AGENT_RELAY_GESTION` y `GESTION`, que mandan sobre la declarada, y `relay setup` crea la gestión hermana por defecto (`<proyecto>-gestion`) si no hay declarada.\n\nCasa y gestión son cosas distintas: la casa de máquina (`~/.agent-relay`) se fija con `AGENT_RELAY_CASA`, y `AGENT_RELAY_DIR` es su alias legacy, **no** de la gestión; la gestión se declara con `AGENT_RELAY_GESTION`/`GESTION` como se dijo arriba.\n\nLos comandos se invocan como `relay …` desde el PATH (`relay trinquete`, \
         `relay init <gestion>` en una máquina limpia), nunca con una ruta absoluta.\n\n{aviso}\n\n"
    );
    let mut org = format!(
        "# ORG.md (generado)\n\n> {aviso}\n\n## Dueño\n\nEl dueño del proyecto. \
         Decide diseño, releases y prioridades; su palabra (vía portavoz o \
         directa) rige sobre este archivo.\n\n## Portavoz del dueño: {portavoz} \
         (cuenta maestra)\n\nDecide en nombre del dueño SOLO lo delegado: \
         técnica de PRs (veredicto merge/no-merge) y candados con reemplazo \
         verificado. Escala al dueño todo lo demás (diseño, releases, \
         prioridades, conflictos entre épicas).\n\n## PO (product owner): \
         {po}\n\nEs el supervisor: escribe los tickets, resuelve lo escalado \
         (`relay resolve`) y audita; presenta localhost + cambios al dueño y \
         firma. No está en el camino normal: el motor lleva cada pedido por \
         sus estados.\n\n## Roles declarados\n\n"
    );
    for papel in &f.papeles {
        org.push_str(papel);
        org.push('\n');
    }
    org.push_str(
        "\nRoles, pedidos y decisiones vivas: `relay panel` / gestión.\n\n## Cómo \
         escalar\n\n1. Dev trabado o decisión fuera de su ticket → `[bloqueo]` \
         a su buzón.\n2. Duda de diseño o choque entre épicas → PO; \
         el PO escala al dueño vía portavoz.\n3. `[decisión-dueño]` o veredicto \
         → solo del dueño (vía portavoz); nadie la inventa.\n4. Urgencia (bug \
         validado) → `[al-dueño]` al asistente del dueño.\n\n",
    );
    let flujo = format!(
        "# FLUJO.md (generado)\n\n> {aviso}\n\nTicket → worktree → entrega → \
         gate → PR → revisión → firma del PO → merge del motor.\n\n1. \
         **Ticket:** una tarea por sesión; el dev trabaja en su propio \
         worktree.\n2. **Worktree:** el dev entrega un commit; no hace push, \
         PR ni merge.\n3. **Gate:** la suite completa corre una vez por árbol \
         en `relay dev_worktree mergear`; `relay dev_worktree entregar` corre \
         la selección afectada sobre el commit del dev y \
         `relay dev_worktree registrar-pr` no corre suite. El dev corre solo \
         los tests de lo que tocó.\n4. **PR:** el motor registra la PR del \
         pedido; los revisores miran el head por lente y el veredicto \
         combinado emite `Approved`.\n5. **Firma:** el PO firma sobre el head \
         exacto (`aprobar`); sin su firma no se encola el merge.\n6. \
         **Merge:** el motor encola, fusiona main en la PR (F), corre la \
         completa sobre F y empuja ese mismo F a main.\n\n## Qué impone el \
         código\n\n- `relay registrar --rol …` exige el hash vigente de esta \
         carpeta; sin `.agent-relay/` o con hash viejo rechaza con los 3 \
         pasos del README.\n- Regeneración idempotente: misma fuente, mismo \
         hash. Solo `relay generar` escribe, en una PR y cuando cambia la \
         config; el barrido no toca el checkout.\n- Sin datos privados en \
         esta carpeta; la ruta de la gestión sigue en \
         `.agent-relay/local.toml`.\n\n"
    );
    BTreeMap::from([
        ("README.md".to_string(), readme),
        ("ORG.md".to_string(), org),
        ("FLUJO.md".to_string(), flujo),
    ])
}

/// Hash del árbol generado vigente, con la regla única del hash.
#[must_use]
pub fn hash_de(textos: &BTreeMap<String, String>) -> String {
    use sha2::{Digest, Sha256};
    let mut suma = Sha256::new();
    let mut nombres: Vec<&String> = textos.keys().collect();
    nombres.sort();
    for nombre in nombres {
        suma.update(textos[nombre].as_bytes());
        suma.update(b"\x00");
    }
    suma.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
