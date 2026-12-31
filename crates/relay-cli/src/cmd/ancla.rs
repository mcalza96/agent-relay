//! `relay ancla [<proyecto>]`: session-start anchor.
//!
//! Anchor composed here ([`ancla_completa`], the one function behind `relay ancla`
//! and the wake paths); pending block reuses `relay pendientes` child
//! (same binary). Failed child degrades to `[pendientes] no calculado`.

use std::path::{Path, PathBuf};

use relay_board::ancla::{
    buzon_po, focus_dir, leer, lineas_ancla, lineas_objetivo, raiz_pendientes,
};
use relay_board::ancla_check::{directivas, revisar};
use relay_core::entorno::{exe_real, Entorno, Sistema};

use super::focus::{aviso_lineas, epica_de, epica_nombrada, epicas, gestion_del_foco};

/// Hard cap of the whole `relay ancla` output, in characters (not bytes):
/// Claude Code keeps only a preview of a SessionStart hook over 10,000
/// characters, so the anchor must never reach that.
pub const TOPE_ANCLA_CHARS: usize = 9_500;
const SEPARADOR: &str = "\n\n";
pub const ETIQUETA: &str = "[pendientes]";
pub const NO_CALCULADO: &str = "[pendientes] no calculado";
pub const COLA: &str = "… y {n} más: `relay pendientes`";

fn uso() -> i32 {
    eprintln!("uso: relay ancla [<proyecto>] [--epic EPIC]");
    2
}

/// Head of `texto` trimmed to `tope` CHARACTERS (the anchor cap's
/// unit); tail names missing lines, except that the tail never costs
/// the first kept line: with header + first line already kept, they
/// go out without the tail rather than lose that line.
#[must_use]
pub fn recorta(texto: &str, tope: usize) -> String {
    let lineas: Vec<&str> = texto.lines().collect();
    let mut visibles: Vec<&str> = Vec::new();
    for linea in &lineas {
        let mut propuesta = visibles.clone();
        propuesta.push(linea);
        if caracteres(&propuesta.join("\n")) > tope {
            break;
        }
        visibles = propuesta;
    }
    if visibles.len() == lineas.len() {
        return visibles.join("\n");
    }
    loop {
        // No kept line fits: never hand back the tail alone, not even a
        // truncated slice of it. A headless fragment reads as content.
        if visibles.is_empty() {
            return String::new();
        }
        let faltan = lineas.len() - visibles.len();
        let cola = COLA.replace("{n}", &faltan.to_string());
        let mut propuesta = visibles.clone();
        propuesta.push(&cola);
        if caracteres(&propuesta.join("\n")) <= tope {
            return propuesta.join("\n");
        }
        if visibles.len() == 2 {
            return visibles.join("\n");
        }
        visibles.pop();
    }
}

/// Optional sections after the directives: the pending block, the
/// other-epics line and the fixed noted-what-was-said line.
struct SeccionesOpcionales {
    pendientes: Option<String>,
    linea_epicas: Option<String>,
    linea_anota: Option<String>,
}

/// One directive in force, ready to print as a single compact line.
pub(crate) struct FilaAncla {
    id: String,
    clase: String,
    ambito: String,
    texto: String,
    ruta: PathBuf,
    fecha: String,
    linea: usize,
    archivo: usize,
    cuando: String,
}

impl FilaAncla {
    /// Whether the row only applies when creating tickets (`When: ticket`).
    fn es_solo_ticket(&self) -> bool {
        relay_board::ancla_check::cuando_es_ticket(&self.cuando)
    }

    fn linea_visible(&self) -> String {
        let linea = if self.ambito.is_empty() {
            format!("- {}: {}", self.id, self.texto)
        } else {
            format!("- {} ({}): {}", self.id, self.ambito, self.texto)
        };
        linea.trim_end().to_string()
    }
}

fn caracteres(texto: &str) -> usize {
    texto.chars().count()
}

/// Characters of `secciones` joined with the blank-line separator.
fn total_secciones(secciones: &[String]) -> usize {
    if secciones.is_empty() {
        return 0;
    }
    secciones.iter().map(|s| caracteres(s)).sum::<usize>()
        + SEPARADOR.chars().count() * (secciones.len() - 1)
}

/// Extra characters a trailing `pie` costs over `base` (its separator too).
fn costo_pie(base: usize, pie: &str) -> usize {
    if pie.is_empty() {
        0
    } else if base == 0 {
        caracteres(pie)
    } else {
        SEPARADOR.chars().count() + caracteres(pie)
    }
}

/// A format notice (`[focus] … is ignored` or `[ancla] …`): not focus, so
/// it goes after everything else and only when it fits.
pub(crate) fn es_aviso_formato(linea: &str) -> bool {
    let t = linea.trim();
    t.starts_with("[ancla]") || (t.starts_with("[focus]") && t.contains(" is ignored"))
}

/// Permanent-first rank of a `Kind` value: objective, constraint,
/// decision, nuance, and any other value last.
fn rango_clase(clase: &str) -> usize {
    match clase.trim().to_ascii_lowercase().as_str() {
        "objective" => 0,
        "constraint" => 1,
        "decision" => 2,
        "nuance" => 3,
        _ => 4,
    }
}

/// Text with citation markers optionally dropped and whitespace collapsed,
/// to tell whether an `objective` row already says the shown objective.
fn normalizado(texto: &str, quitar_citas: bool) -> String {
    texto
        .lines()
        .map(|l| {
            let t = l.trim();
            if quitar_citas {
                t.trim_start_matches('>').trim()
            } else {
                t
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The overflow footer: one line per file naming the ids that did not fit,
/// with the path where to read them whole. Empty when everything fit.
fn pie_sin_caber(restantes: &[&FilaAncla]) -> String {
    let mut rutas: Vec<&Path> = Vec::new();
    let mut por_ruta: Vec<Vec<&str>> = Vec::new();
    for fila in restantes {
        match rutas.iter().position(|r| *r == fila.ruta.as_path()) {
            Some(i) => por_ruta[i].push(fila.id.as_str()),
            None => {
                rutas.push(fila.ruta.as_path());
                por_ruta.push(vec![fila.id.as_str()]);
            }
        }
    }
    rutas
        .iter()
        .zip(por_ruta.iter())
        .map(|(ruta, ids)| {
            format!(
                "Sin caber en la salida: {} — {}",
                ids.join(", "),
                ruta.display()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The objective of one focus file: its `## Objective` section whole, else
/// its first blockquote, else its first prose paragraph (real epic files
/// carry the objective as a paragraph, with no section of their own).
fn objetivo_de_foco(texto: &str) -> String {
    lineas_objetivo(texto).join("\n").trim().to_string()
}

/// How many in-force project rules trigger the review notice at the top
/// of the anchor.
const REGLAS_SIN_REVISAR_AVISO: usize = 10;

/// The review notice when `PROJECT.md` text holds 10 or more in-force
/// rules newer than its `**Reviewed:**` mark: the count, that the
/// supervisor proposes to the owner which ones to archive, and the
/// `focus archivar --revisado` command that clears it. Not a format
/// notice ([`es_aviso_formato`] leaves it on top).
fn aviso_reglas_sin_revisar(texto: &str, gestion: &Path) -> Option<String> {
    let n = relay_board::foco_mantener::reglas_sin_revisar(texto);
    if n < REGLAS_SIN_REVISAR_AVISO {
        return None;
    }
    Some(format!(
        "Hay {n} reglas nuevas sin revisar en PROJECT.md desde la marca Reviewed: \
         el supervisor propone al dueño cuáles archivar y marca la revisión con \
         `relay focus archivar {} --revisado`",
        gestion.display()
    ))
}

/// The in-force directives of one focus file, as visible rows.
fn filas_de_foco(ruta: &Path, texto: &str, archivo: usize) -> Vec<FilaAncla> {
    directivas(&lineas_ancla(texto))
        .into_iter()
        .filter(|d| d.estado.trim() == "in force")
        .map(|d| FilaAncla {
            id: d.id,
            clase: d.clase,
            ambito: d.ambito,
            texto: d.texto,
            ruta: ruta.to_path_buf(),
            fecha: d.fecha,
            linea: d.linea,
            archivo,
            cuando: d.cuando,
        })
        .collect()
}

/// Gestion root of a focus file: the grandparent of `focus/PROJECT.md`
/// or `epic-*/EPIC.md`; a bare `foco/PROJECT.md` keeps its parent.
fn gestion_de_ruta(ruta: &Path) -> PathBuf {
    ruta.parent()
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| ruta.parent().map(Path::to_path_buf).unwrap_or_default())
}

/// The one anchor line naming the `ticket`-only ids and how to read
/// them whole (`relay focus reglas <gestion> ticket`).
fn linea_reglas_ticket(filas_ticket: &[FilaAncla]) -> Option<String> {
    let primera = filas_ticket.first()?;
    let gestion = gestion_de_ruta(&primera.ruta);
    let ids: Vec<&str> = filas_ticket.iter().map(|f| f.id.as_str()).collect();
    Some(format!(
        "Reglas solo para crear tickets, no incluidas arriba: {} — relay focus reglas {} ticket",
        ids.join(", "),
        gestion.display()
    ))
}

/// In-force `ticket`-only rows of the project and the active epics.
pub(crate) fn filas_reglas_ticket(foco: &Path, gestion: &Path) -> Vec<FilaAncla> {
    let mut filas: Vec<FilaAncla> = Vec::new();
    let ruta_proyecto = foco.join("PROJECT.md");
    if let Ok(texto) = std::fs::read_to_string(&ruta_proyecto) {
        filas.extend(
            filas_de_foco(&ruta_proyecto, &texto, 0)
                .into_iter()
                .filter(|f| f.es_solo_ticket()),
        );
    }
    for ruta in epicas(gestion) {
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        if relay_board::focus::header(&texto, "State")
            .unwrap_or_default()
            .trim()
            != "active"
        {
            continue;
        }
        filas.extend(
            filas_de_foco(&ruta, &texto, 1)
                .into_iter()
                .filter(|f| f.es_solo_ticket()),
        );
    }
    filas
}

/// The `ticket`-only rows whole, grouped by file (`<!-- ruta -->` head).
pub(crate) fn texto_reglas_ticket(filas: &[FilaAncla]) -> String {
    let mut secciones: Vec<String> = Vec::new();
    for fila in filas {
        let cabeza = format!("<!-- {} -->", fila.ruta.display());
        match secciones.last_mut() {
            Some(ultima) if ultima.starts_with(&cabeza) => {
                ultima.push('\n');
                ultima.push_str(&fila.linea_visible());
            }
            _ => secciones.push(format!("{cabeza}\n{}", fila.linea_visible())),
        }
    }
    secciones.join("\n\n")
}

/// Fingerprint of the `ticket`-only rows shown (ids, scope, text, file).
pub(crate) fn huella_reglas_ticket(filas: &[FilaAncla]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for fila in filas {
        fila.id.hash(&mut h);
        fila.ambito.hash(&mut h);
        fila.texto.hash(&mut h);
        fila.ruta.display().to_string().hash(&mut h);
    }
    format!("{:016x}", h.finish())
}

/// Mailbox name safe for the seen-rules marker file name.
fn nombre_buzon_marca(buzon: &str) -> String {
    let limpio: String = buzon
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if limpio.is_empty() {
        "sin-buzon".to_string()
    } else {
        limpio
    }
}

/// Effective mailbox for the marker: the session's own, else the PO's.
pub(crate) fn buzon_de_marca(base: &Path, buzon: &str) -> String {
    let propio = buzon.trim();
    if !propio.is_empty() {
        return propio.to_string();
    }
    let del_po = buzon_po(base).unwrap_or_default();
    if del_po.trim().is_empty() {
        "sin-buzon".to_string()
    } else {
        del_po.trim().to_string()
    }
}

/// Marker file of the last shown `ticket` fingerprint, per mailbox.
fn ruta_marca_reglas(gestion: &Path, buzon: &str) -> PathBuf {
    gestion.join("inbox").join(format!(
        ".reglas-ticket-{}.huella",
        nombre_buzon_marca(buzon)
    ))
}

/// Fingerprint recorded for this mailbox, if it already saw the rules.
pub(crate) fn marca_reglas_ticket(gestion: &Path, buzon: &str) -> Option<String> {
    let texto = std::fs::read_to_string(ruta_marca_reglas(gestion, buzon)).ok()?;
    let huella = texto.trim();
    (!huella.is_empty()).then(|| huella.to_string())
}

/// Records that this mailbox has now seen these `ticket` rules.
pub(crate) fn guardar_marca_reglas_ticket(gestion: &Path, buzon: &str, huella: &str) {
    let ruta = ruta_marca_reglas(gestion, buzon);
    if let Some(padre) = ruta.parent() {
        let _ = std::fs::create_dir_all(padre);
    }
    let _ = std::fs::write(&ruta, format!("{huella}\n"));
}

/// Clears the marker (`relay ancla` at session start re-arms the gate).
pub(crate) fn borrar_marca_reglas_ticket(gestion: &Path, buzon: &str) {
    let _ = std::fs::remove_file(ruta_marca_reglas(gestion, buzon));
}

/// Fixed last-noted reminder ([`linea_anota_lo_dicho`]) for
/// `PROJECT.md` at `ruta`: the newest in-force row (newest date, then
/// the lowest one in the file), or that none is noted yet, plus the
/// instruction to compare the summary's owner words against the focus
/// before going on and to note the missing ones verbatim in that file
/// or in their epic's `EPIC.md`. One line, never starting with `- D-`
/// or `[pendientes]` (the wake reads those forms), and at most 300
/// characters excluding the path.
fn linea_anota_lo_dicho(ruta: &Path, filas: &[FilaAncla]) -> String {
    let ruta_txt = ruta.display();
    let ultima = match filas
        .iter()
        .max_by(|a, b| a.fecha.cmp(&b.fecha).then(a.linea.cmp(&b.linea)))
    {
        Some(f) if f.fecha.is_empty() => {
            format!("Última instrucción anotada en {ruta_txt}: {}.", f.id)
        }
        Some(f) => format!(
            "Última instrucción anotada en {ruta_txt}: {} ({}).",
            f.id, f.fecha
        ),
        None => format!("Todavía no hay ninguna instrucción anotada en {ruta_txt}."),
    };
    let linea = format!(
        "{ultima} Antes de seguir, se comparan con el foco las instrucciones \
         del dueño que trae el resumen; las que falten se anotan con \
         `relay focus agregar` y sus palabras textuales en esa ruta o en \
         el EPIC.md de su épica."
    );
    // A very long id (or date) must not push the line over 300
    // characters excluding the path: same three things, said shorter.
    if caracteres(&linea).saturating_sub(caracteres(&ruta_txt.to_string())) <= 300 {
        linea
    } else {
        format!(
            "{ultima} Compara el resumen con el foco; anota lo que falte \
             con `relay focus agregar`, con sus palabras textuales, en \
             esa ruta o en su EPIC.md."
        )
    }
}

/// The whole anchor under [`TOPE_ANCLA_CHARS`]: the fixed
/// noted-what-was-said line first when there is one (counted in the
/// cap and never omitted for lack of space), then non-format
/// warnings, the objectives, then the in-force directives by kind
/// (objective, constraint, decision, nuance, other; newest first
/// inside each kind, never cut in half; the rest are named in the
/// footer), then commitments, the pending block, the footer, the
/// other-epics line, and only at the very end the format notices
/// ([`es_aviso_formato`]) that still fit. The trailing newline `run`
/// prints is part of the cap, so the content stops one short.
fn salida_ancla_acotada(
    avisos: &[String],
    objetivos: &[(PathBuf, String)],
    filas: Vec<FilaAncla>,
    banderas: &[String],
    compromisos: &[String],
    opcionales: SeccionesOpcionales,
) -> String {
    let SeccionesOpcionales {
        pendientes,
        linea_epicas,
        linea_anota,
    } = opcionales;
    let limite = TOPE_ANCLA_CHARS.saturating_sub(1);
    // `ticket`-only rows never print whole in the anchor: they come
    // out of the fill loop below and leave one ids line (plus the
    // command to read them whole) in their place.
    let (filas_ticket, mut filas): (Vec<FilaAncla>, Vec<FilaAncla>) =
        filas.into_iter().partition(|f| f.es_solo_ticket());
    let linea_ticket = linea_reglas_ticket(&filas_ticket);
    // An `objective` row whose text already appears in the objective
    // shown for its own file is printed nowhere: not as a row and not
    // in the footer (it would compete for the space it already has).
    filas.retain(|fila| {
        !(fila.clase.trim().eq_ignore_ascii_case("objective")
            && !fila.texto.trim().is_empty()
            && objetivos.iter().any(|(ruta, objetivo)| {
                ruta == &fila.ruta
                    && !objetivo.trim().is_empty()
                    && normalizado(objetivo, true)
                        .contains(normalizado(&fila.texto, false).as_str())
            }))
    });
    filas.sort_by(|a, b| {
        rango_clase(&a.clase)
            .cmp(&rango_clase(&b.clase))
            .then(b.fecha.cmp(&a.fecha))
            .then(a.archivo.cmp(&b.archivo))
            .then(b.linea.cmp(&a.linea))
    });
    // Format notices leave the head: missing-anchor and paused-epic
    // warnings stay on top, `[focus] … is ignored` and every `[ancla]`
    // flag are deferred to the end of the output.
    let mut lineas_aviso_top: Vec<String> = Vec::new();
    let mut avisos_formato: Vec<String> = Vec::new();
    for aviso in avisos {
        if es_aviso_formato(aviso) {
            avisos_formato.push(aviso.clone());
        } else {
            lineas_aviso_top.push(aviso.clone());
        }
    }
    avisos_formato.extend(banderas.iter().cloned());
    let objetivos_seccion: Vec<String> = objetivos
        .iter()
        .filter(|(_, objetivo)| !objetivo.trim().is_empty())
        .map(|(ruta, objetivo)| format!("<!-- {} -->\n{}", ruta.display(), objetivo.trim_end()))
        .collect();
    // Pending block, whole for now: its measured length (capped at
    // 400 characters) is reserved before any directive takes space,
    // so a crowded anchor still shows at least its first lines.
    let candidato = match &pendientes {
        Some(cuerpo) => format!("{ETIQUETA}\n{}", cuerpo.trim()),
        None => NO_CALCULADO.to_string(),
    };
    let reserva_pendientes = caracteres(&candidato).min(400);
    let costo_epicas = |base: usize| -> usize {
        match &linea_epicas {
            Some(linea) => costo_pie(base, linea),
            None => 0,
        }
    };
    // Characters still owed after `base`: the pending reserve, the
    // overflow footer for `pie`, and the other-epics line.
    let costo_reservas = |base: usize, pie: &str| -> usize {
        let tras_pendientes = if base == 0 {
            reserva_pendientes
        } else {
            SEPARADOR.chars().count() + reserva_pendientes
        };
        let base_pie = base + tras_pendientes;
        tras_pendientes
            + costo_pie(base_pie, pie)
            + costo_epicas(base_pie + costo_pie(base_pie, pie))
    };
    let mut secciones: Vec<String> = Vec::new();
    // The fixed line goes first and is part of every total computed
    // below, so the directives, commitments and pending block yield
    // space to it instead of crowding it out; the pathological-head
    // trim at the end keeps whole head lines, so it stays even when
    // an objective alone overflows the cap.
    if let Some(linea) = &linea_anota {
        if !linea.is_empty() {
            secciones.push(linea.clone());
        }
    }
    if !lineas_aviso_top.is_empty() {
        secciones.push(lineas_aviso_top.join("\n"));
    }
    secciones.extend(objetivos_seccion);
    if let Some(linea) = &linea_ticket {
        secciones.push(linea.clone());
    }
    // Directives by kind, then newest first, whole or not at all: the
    // first one that does not fit (with every reserve still owed)
    // sends itself and every later one to the footer.
    let mut visibles: Vec<String> = Vec::new();
    let mut corte = filas.len();
    for (i, fila) in filas.iter().enumerate() {
        let pie = pie_sin_caber(&filas[i + 1..].iter().collect::<Vec<_>>());
        let mut prueba = visibles.clone();
        prueba.push(fila.linea_visible());
        let mut secciones_prueba = secciones.clone();
        secciones_prueba.push(prueba.join("\n"));
        let total = total_secciones(&secciones_prueba);
        if total + costo_reservas(total, &pie) <= limite {
            visibles = prueba;
        } else {
            corte = i;
            break;
        }
    }
    if !visibles.is_empty() {
        secciones.push(visibles.join("\n"));
    }
    let pie = pie_sin_caber(&filas[corte..].iter().collect::<Vec<_>>());
    // Commitments fill whole lines into whatever room is left.
    let mut aceptados: Vec<String> = Vec::new();
    for linea in compromisos {
        let mut prueba = aceptados.clone();
        prueba.push(linea.clone());
        let mut secciones_prueba = secciones.clone();
        secciones_prueba.push(format!("[compromiso]\n{}", prueba.join("\n")));
        let total = total_secciones(&secciones_prueba);
        if total + costo_reservas(total, &pie) <= limite {
            aceptados = prueba;
        } else {
            break;
        }
    }
    if !aceptados.is_empty() {
        secciones.push(format!("[compromiso]\n{}", aceptados.join("\n")));
    }
    // Pending block, trimmed by lines to the room that remains once
    // the footer and the other-epics line are paid for. `candidato`
    // was already built above to measure the reserve.
    let ocupado = total_secciones(&secciones);
    let separador = if secciones.is_empty() {
        0
    } else {
        SEPARADOR.chars().count()
    };
    let base_tras_pendientes = ocupado + separador + caracteres(&candidato);
    let reserva = separador
        + costo_pie(base_tras_pendientes, &pie)
        + costo_epicas(base_tras_pendientes + costo_pie(base_tras_pendientes, &pie));
    if ocupado + reserva < limite {
        let disponible = limite - ocupado - reserva;
        // The header plus one whole line must fit, or the block is
        // omitted: `recorta` alone would otherwise return
        // the tail without the `[pendientes]` header. Both the reserve
        // above and this admission measure CHARACTERS (the cap is in
        // characters), so an accented first line is not charged its
        // UTF-8 bytes against the reserve.
        let mut lineas_candidato = candidato.lines();
        let cabecera = lineas_candidato.next().unwrap_or_default();
        let minimo = match lineas_candidato.next() {
            Some(primera) => caracteres(cabecera) + 1 + caracteres(primera),
            None => caracteres(&candidato),
        };
        if disponible >= minimo {
            let ajustado = recorta(&candidato, disponible);
            if ajustado.starts_with(ETIQUETA) && !ajustado.trim().is_empty() {
                secciones.push(ajustado);
            }
        }
    }
    if !pie.is_empty() {
        // The overflow notice goes on the second line (right after the
        // first section), not at the end where nobody saw it. Merged
        // into the first section it costs one newline, less than the
        // separator its reserve paid for, so the cap still holds.
        if secciones.is_empty() {
            secciones.push(pie);
        } else {
            secciones[0].push('\n');
            secciones[0].push_str(&pie);
        }
    }
    if let Some(linea) = &linea_epicas {
        if !linea.is_empty() {
            secciones.push(linea.clone());
        }
    }
    // Format notices last, one section, each only if it still fits:
    // they never displace the footer, the pending block or the epics
    // line, and alone they never push the output over the cap.
    let mut formato_aceptado: Vec<String> = Vec::new();
    for aviso in &avisos_formato {
        let mut prueba = formato_aceptado.clone();
        prueba.push(aviso.clone());
        let mut secciones_prueba = secciones.clone();
        secciones_prueba.push(prueba.join("\n"));
        if total_secciones(&secciones_prueba) <= limite {
            formato_aceptado = prueba;
        }
    }
    if !formato_aceptado.is_empty() {
        secciones.push(formato_aceptado.join("\n"));
    }
    let mut salida = secciones.join(SEPARADOR);
    // Pathological head (warnings + objectives alone over the cap): keep
    // whole lines up to the cap rather than ever exceed it.
    if caracteres(&salida) > limite {
        let hasta: String = salida.chars().take(limite).collect();
        salida = hasta
            .rsplit_once('\n')
            .map(|(cabeza, _)| cabeza.to_string())
            .unwrap_or(hasta);
        while salida.ends_with('\n') {
            salida.pop();
        }
    }
    salida
}

/// Whether two epic paths are the same file (canonical when both exist).
fn misma_ruta(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (relay_core::fs::canonical(a), relay_core::fs::canonical(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a.parent() == b.parent() && a.file_name() == b.file_name(),
    }
}

/// One line naming every `epic-*/EPIC.md` of the gestion that holds
/// in-force rows and is not already in this output, with its count
/// and how to read it. `None` when no such epic exists.
fn linea_epicas(gestion: &Path, incluida: Option<&Path>) -> Option<String> {
    let mut entradas: Vec<String> = Vec::new();
    for ruta in epicas(gestion) {
        if incluida.is_some_and(|inc| misma_ruta(&ruta, inc)) {
            continue;
        }
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        let cantidad = filas_de_foco(&ruta, &texto, 0).len();
        if cantidad == 0 {
            continue;
        }
        let nombre_epica = ruta
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        entradas.push(format!("{nombre_epica} ({cantidad})"));
    }
    if entradas.is_empty() {
        None
    } else {
        Some(format!(
            "Otras épicas con instrucciones vigentes (relay ancla <proyecto> --epic <épica>): {}",
            entradas.join(", ")
        ))
    }
}

/// `[ancla]` flags over the same files the anchor included.
fn banderas(
    ent: &dyn Entorno,
    proyecto: &std::path::Path,
    epica: Option<&std::path::Path>,
) -> Vec<String> {
    let Ok(foco) = focus_dir(ent, proyecto) else {
        return Vec::new();
    };
    let mut rutas = vec![foco.join("PROJECT.md")];
    if let Some(epica) = epica {
        rutas.push(epica.to_path_buf());
    }
    let mut flags = Vec::new();
    for ruta in rutas {
        if !ruta.is_file() {
            continue;
        }
        match leer(&ruta) {
            Ok(Some(texto)) => {
                // A real EPIC.md is prose plus a directive table, not a focus
                // file: only a focus-shaped epic is linted.
                let es_epica = ruta.file_name().is_some_and(|n| n == "EPIC.md");
                let tiene_forma = texto.contains("**Level:**") || texto.contains("**State:**");
                if es_epica && !tiene_forma {
                    continue;
                }
                for f in revisar(&texto, 60, 12000, es_epica) {
                    flags.push(format!(
                        "[ancla] {}: {f}",
                        ruta.file_name().unwrap_or_default().to_string_lossy()
                    ));
                }
            }
            Ok(None) => {}
            Err(e) => flags.push(format!(
                "[ancla] {}: no verificable: {e}",
                ruta.file_name().unwrap_or_default().to_string_lossy()
            )),
        }
    }
    flags
}

/// Pending block via `relay pendientes` child. Same binary ([`exe_real`]:
/// canonical path, so a symlinked `relay` spawns the real one). Failed
/// child degrades to `NO_CALCULADO`.
fn hijo_pendientes(raiz: &std::path::Path, buzon: &str) -> Option<String> {
    let binario = exe_real()?;
    let mut cmd = std::process::Command::new(binario);
    cmd.arg("pendientes").arg(raiz);
    if !buzon.is_empty() {
        cmd.arg("--buzon").arg(buzon);
    }
    let salida = cmd.output().ok()?;
    if !salida.status.success() {
        return None;
    }
    String::from_utf8(salida.stdout).ok()
}

/// Open commitments of the mailbox, one short line each (best effort: an
/// unreadable inbox never blocks the anchor).
fn compromisos(ent: &dyn Entorno, proyecto: &std::path::Path, buzon: &str) -> Vec<String> {
    if buzon.is_empty() {
        return Vec::new();
    }
    let Ok(inbox) = raiz_pendientes(ent, proyecto) else {
        return Vec::new();
    };
    crate::compromiso::mios_lines(&inbox, buzon).unwrap_or_default()
}

pub fn run(args: &[String]) -> i32 {
    let mut proyecto: Option<&str> = None;
    let mut epica_arg: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--epic" => {
                let Some(nombre) = args.get(i + 1) else {
                    return uso();
                };
                epica_arg = Some(nombre.clone());
                i += 2;
            }
            a if a.starts_with('-') => return uso(),
            a => {
                if proyecto.is_some() {
                    return uso();
                }
                proyecto = Some(a);
                i += 1;
            }
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let raiz = match &proyecto {
        Some(p) => {
            let rel = PathBuf::from(p);
            if rel.is_absolute() {
                rel
            } else {
                cwd.join(rel)
            }
        }
        None => cwd,
    };
    let raiz = relay_core::fs::canonical(&raiz).unwrap_or(raiz);
    let sistema = Sistema;
    let buzon = sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim().to_string();
    match ancla_completa(&sistema, &raiz, &buzon, epica_arg.as_deref()) {
        Ok(salida) => {
            println!("{salida}");
            // Only the command (session start / after compaction)
            // re-arms the ticket-rules gate; the wake paths that
            // share `ancla_completa` never clear the marker.
            if let Ok(foco) = focus_dir(&sistema, &raiz) {
                let gestion = gestion_del_foco(&foco);
                // Same base as `relay status alta`, so both name the
                // same marker file.
                let buzon_marca = buzon_de_marca(&gestion, &buzon);
                borrar_marca_reglas_ticket(&gestion, &buzon_marca);
            }
            0
        }
        Err(e) => {
            eprintln!("relay ancla: {e}");
            1
        }
    }
}

/// The whole anchor text for `raiz` and mailbox `buzon`: the one composition
/// behind `relay ancla` and every wake path, so a waking session gets the
/// very same focus text the command prints. `epica` names an epic under the
/// gestion; without it the epic of `raiz` itself applies when there is one.
pub(crate) fn ancla_completa(
    ent: &dyn Entorno,
    raiz: &Path,
    buzon: &str,
    epica: Option<&str>,
) -> Result<String, relay_board::ancla::Error> {
    let foco = focus_dir(ent, raiz)?;
    let epica = match epica {
        Some(nombre) => Some(epica_nombrada(&gestion_del_foco(&foco), nombre)),
        None => epica_de(raiz),
    };
    let mut avisos: Vec<String> = Vec::new();
    if let Some(aviso) = aviso_lineas(&foco) {
        avisos.push(aviso);
    }
    let mut objetivos: Vec<(PathBuf, String)> = Vec::new();
    let mut filas: Vec<FilaAncla> = Vec::new();
    let proyecto_ruta = foco.join("PROJECT.md");
    let mut linea_anota: Option<String> = None;
    match std::fs::read_to_string(&proyecto_ruta) {
        Ok(texto) => {
            if let Some(aviso) = aviso_reglas_sin_revisar(&texto, &gestion_del_foco(&foco)) {
                avisos.push(aviso);
            }
            objetivos.push((proyecto_ruta.clone(), objetivo_de_foco(&texto)));
            let filas_proyecto = filas_de_foco(&proyecto_ruta, &texto, 0);
            // Without PROJECT.md there is no line: the missing-file
            // warning below already covers that case.
            linea_anota = Some(linea_anota_lo_dicho(&proyecto_ruta, &filas_proyecto));
            filas.extend(filas_proyecto);
        }
        Err(_) => avisos.push(format!(
            "[focus] no {}: the project objective is not written down. Ask the PO for it.",
            proyecto_ruta.display()
        )),
    }
    if let Some(ruta_epica) = epica.as_deref() {
        match std::fs::read_to_string(ruta_epica) {
            Ok(texto) => {
                let estado_epica = relay_board::focus::header(&texto, "State").unwrap_or_default();
                if estado_epica != "active" {
                    let estado_txt = if estado_epica.is_empty() {
                        "without state"
                    } else {
                        &estado_epica
                    };
                    avisos.push(format!(
                        "[focus] epic {:?} is {estado_txt}, not active.",
                        ruta_epica
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ));
                }
                objetivos.push((ruta_epica.to_path_buf(), objetivo_de_foco(&texto)));
                let mut filas_epica = filas_de_foco(ruta_epica, &texto, 1);
                if estado_epica != "active" {
                    // `filas_reglas_ticket` skips this epic: its rules go
                    // whole here, or nobody would print them.
                    for fila in &mut filas_epica {
                        fila.cuando.clear();
                    }
                }
                filas.extend(filas_epica);
            }
            Err(_) => avisos.push(format!(
                "[focus] no {}: the epic anchor is not written down.",
                ruta_epica.display()
            )),
        }
    }
    // The supervisor is the PO: without a mailbox in the environment, its
    // commitments are still the ones to show.
    let titular = if buzon.is_empty() {
        buzon_po(raiz).unwrap_or_default()
    } else {
        buzon.to_string()
    };
    let comprometidos = compromisos(ent, raiz, &titular);
    let raiz_pendientes = raiz_pendientes(ent, raiz).unwrap_or_else(|_| raiz.to_path_buf());
    let pendientes = hijo_pendientes(&raiz_pendientes, buzon);
    let banderas = banderas(ent, raiz, epica.as_deref());
    let linea_epicas = linea_epicas(&gestion_del_foco(&foco), epica.as_deref());
    Ok(salida_ancla_acotada(
        &avisos,
        &objetivos,
        filas,
        &banderas,
        &comprometidos,
        SeccionesOpcionales {
            pendientes,
            linea_epicas,
            linea_anota,
        },
    ))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn etiqueta(cuerpo: &str) -> String {
        recorta(&format!("{ETIQUETA}\n{}", cuerpo.trim()), 2 * 1024)
    }

    #[test]
    fn bloque_corto_pasa_intacto() {
        assert_eq!(etiqueta("a\nb\nc"), "[pendientes]\na\nb\nc");
    }

    #[test]
    fn bloque_largo_recorta_por_caracteres_con_cola() {
        let cuerpo = "línea con tildes áéíóú\n".repeat(100);
        let salida = etiqueta(&cuerpo);
        assert!(
            caracteres(&salida) <= 2 * 1024,
            "cabe en 2048 caracteres: {}",
            caracteres(&salida)
        );
        assert!(
            salida.ends_with("`relay pendientes`"),
            "la cola nombra el comando"
        );
        assert!(
            salida.starts_with("[pendientes]\nlínea"),
            "conserva la cabeza"
        );
    }

    fn fila(id: &str, texto: &str, fecha: &str, linea: usize) -> FilaAncla {
        fila_con(id, texto, fecha, linea, "constraint")
    }

    fn fila_con(id: &str, texto: &str, fecha: &str, linea: usize, clase: &str) -> FilaAncla {
        FilaAncla {
            id: id.to_string(),
            clase: clase.to_string(),
            ambito: "project".to_string(),
            texto: texto.to_string(),
            ruta: PathBuf::from("foco").join("PROJECT.md"),
            fecha: fecha.to_string(),
            linea,
            archivo: 0,
            cuando: String::new(),
        }
    }

    #[test]
    fn salida_acotada_ordenada_por_fecha_y_sin_pie_si_cabe() {
        let filas = vec![
            fila("D-1", "primera instrucción", "2026-01-01", 1),
            fila("D-2", "segunda instrucción", "2026-01-03", 2),
            fila("D-3", "tercera instrucción", "2026-01-02", 3),
        ];
        let salida = salida_ancla_acotada(
            &["[focus] aviso".to_string()],
            &[(
                PathBuf::from("foco").join("PROJECT.md"),
                "> el objetivo".to_string(),
            )],
            filas,
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: nada".to_string()),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe: {}",
            caracteres(&salida)
        );
        let p2 = salida
            .find("- D-2 (project): segunda instrucción")
            .expect("D-2 visible");
        let p3 = salida
            .find("- D-3 (project): tercera instrucción")
            .expect("D-3 visible");
        let p1 = salida
            .find("- D-1 (project): primera instrucción")
            .expect("D-1 visible");
        assert!(p2 < p3 && p3 < p1, "la más nueva primero:\n{salida}");
        assert!(
            salida.find("[focus] aviso").expect("aviso") < p2,
            "avisos primero"
        );
        assert!(
            !salida.contains("Sin caber"),
            "sin pie cuando cabe todo:\n{salida}"
        );
    }

    #[test]
    fn salida_acotada_nunca_supera_el_tope_y_nombra_el_resto() {
        let texto = "instrucción larga con tildes áéíóú ".repeat(12);
        let filas: Vec<FilaAncla> = (1..=60)
            .map(|n| fila(&format!("D-{n}"), &texto, "2026-01-01", n))
            .collect();
        let salida = salida_ancla_acotada(
            &[],
            &[(
                PathBuf::from("foco").join("PROJECT.md"),
                "> el objetivo entero del proyecto".to_string(),
            )],
            filas,
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: algo".to_string()),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe: {}",
            caracteres(&salida)
        );
        assert!(
            salida.contains("> el objetivo entero del proyecto"),
            "objetivo entero"
        );
        // The footer now opens the anchor (second line when a fixed
        // line heads it): take only its own line, not the rest.
        let pie = salida
            .rsplit("Sin caber en la salida:")
            .next()
            .expect("pie presente")
            .split("\n\n")
            .next()
            .expect("línea del pie");
        assert!(
            pie.contains(
                &PathBuf::from("foco")
                    .join("PROJECT.md")
                    .display()
                    .to_string()
            ),
            "el pie nombra la ruta"
        );
        let linea60 = format!("- D-60 (project): {}", texto.trim());
        assert!(salida.contains(&linea60), "la más nueva sale entera");
        assert!(!pie.contains("- D-60"), "D-60 no se repite en el pie");
    }

    #[test]
    fn ancla_omite_el_texto_de_reglas_ticket_y_deja_sus_ids_y_el_comando() {
        let texto = "# Foco\n\n## Objective\n\n> objetivo\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-1 | constraint | project | regla normal visible | 2026-12-01 | — | — | in force |\n| D-51 | constraint | project | texto solo para disenar tickets secreto | 2026-12-02 | — | ticket | in force |\n| D-52 | decision | project | otra condicion de ticket | 2026-12-03 | — | ticket | in force |\n| D-53 | constraint | project | texto con When raro visible | 2026-12-04 | — | manana | in force |\n";
        let ruta = PathBuf::from("gestion").join("focus").join("PROJECT.md");
        let filas = filas_de_foco(&ruta, texto, 0);
        assert_eq!(filas.len(), 4, "las cuatro filas en vigor se leen");
        let salida = salida_ancla_acotada(
            &[],
            &[(ruta, "> objetivo".to_string())],
            filas,
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: nada".to_string()),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            !salida.contains("texto solo para disenar tickets secreto"),
            "la regla ticket no sale entera:\n{salida}"
        );
        assert!(
            !salida.contains("otra condicion de ticket"),
            "la segunda regla ticket tampoco:\n{salida}"
        );
        assert!(
            salida.contains("D-51") && salida.contains("D-52"),
            "los ids ticket sí salen:\n{salida}"
        );
        assert!(
            salida.contains("relay focus reglas gestion ticket"),
            "la línea nombra el comando con la gestión:\n{salida}"
        );
        assert!(
            salida.contains("- D-1 (project): regla normal visible"),
            "la regla normal sale entera:\n{salida}"
        );
        assert!(
            salida.contains("texto con When raro visible"),
            "un When desconocido se trata como siempre:\n{salida}"
        );
        assert!(caracteres(&salida) <= TOPE_ANCLA_CHARS, "cabe en el tope");
    }

    #[test]
    fn el_aviso_sin_caber_va_en_la_segunda_linea() {
        let texto = "instrucción larga con tildes áéíóú ".repeat(12);
        let filas: Vec<FilaAncla> = (1..=60)
            .map(|n| fila(&format!("D-{n}"), &texto, "2026-01-01", n))
            .collect();
        let anota = "Última instrucción anotada en foco/PROJECT.md: D-1 (2026-01-01).";
        let salida = salida_ancla_acotada(
            &[],
            &[(
                PathBuf::from("foco").join("PROJECT.md"),
                "> el objetivo entero del proyecto".to_string(),
            )],
            filas,
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: algo".to_string()),
                linea_epicas: None,
                linea_anota: Some(anota.to_string()),
            },
        );
        let mut lineas = salida.lines();
        assert_eq!(lineas.next(), Some(anota), "la primera línea es la fija");
        let segunda = lineas.next().expect("segunda línea");
        assert!(
            segunda.contains("Sin caber en la salida:") && segunda.contains("D-1"),
            "el aviso va en la segunda línea, con ids:\n{salida}"
        );
        assert!(
            segunda.contains("PROJECT.md"),
            "el aviso nombra la ruta:\n{segunda}"
        );
        assert!(caracteres(&salida) <= TOPE_ANCLA_CHARS, "cabe en el tope");
    }

    #[test]
    fn aviso_reglas_sin_revisar_salta_a_las_diez_y_no_es_de_formato() {
        fn proyecto(nuevas: usize, revisado: Option<u32>) -> String {
            let mut texto =
                String::from("# Foco sintetico\n\n**Level:** project\n**State:** active\n");
            if let Some(n) = revisado {
                texto.push_str(&format!("**Reviewed:** 2026-01-01 (D-{n})\n"));
            }
            texto.push_str(
                "\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | objetivo sintetico | 2026-01-01 | — | in force |\n",
            );
            for i in 2..(2 + nuevas) {
                texto.push_str(&format!(
                    "| D-{i} | nuance | project | regla sintetica {i} | 2026-01-02 | — | in force |\n"
                ));
            }
            texto
        }
        let gestion = Path::new("/gestion/sintetica");
        assert!(
            aviso_reglas_sin_revisar(&proyecto(9, Some(1)), gestion).is_none(),
            "con 9 reglas nuevas tras la marca no hay aviso"
        );
        let aviso = aviso_reglas_sin_revisar(&proyecto(10, Some(1)), gestion)
            .expect("con 10 reglas nuevas sí hay aviso");
        assert!(
            aviso.contains("Hay 10 reglas nuevas sin revisar"),
            "{aviso}"
        );
        assert!(
            aviso.contains("el supervisor propone al dueño cuáles archivar"),
            "{aviso}"
        );
        assert!(
            aviso.contains("`relay focus archivar /gestion/sintetica --revisado`"),
            "{aviso}"
        );
        assert!(
            !es_aviso_formato(&aviso),
            "el aviso va arriba, junto a los que no son de formato: {aviso}"
        );
        assert!(
            aviso_reglas_sin_revisar(&proyecto(8, None), gestion).is_none(),
            "sin marca, objetivo más 8 nuevas son 9: sin aviso"
        );
        assert!(
            aviso_reglas_sin_revisar(&proyecto(9, None), gestion).is_some(),
            "sin marca, objetivo más 9 nuevas son 10: con aviso"
        );
    }

    #[test]
    fn el_objetivo_sin_seccion_salta_al_primer_parrafo() {
        let texto = "# Épica real\n\nEl objetivo va en este párrafo suelto, sin sección propia.\n\n## Resultados\n\n| Id | Resultado |\n|---|---|\n| R1 | nada |\n";
        assert!(
            objetivo_de_foco(texto).contains("El objetivo va en este párrafo suelto"),
            "sin sección, el primer párrafo es el objetivo"
        );
        let revisado = "# Foco\n\n**Level:** project\n**State:** active\n**Reviewed:** 2026-01-01 (D-3)\n\nEl objetivo va aquí.\n";
        assert_eq!(
            objetivo_de_foco(revisado),
            "El objetivo va aquí.",
            "la marca de revisión no es el objetivo"
        );
    }

    #[test]
    fn una_instruccion_con_pipe_escapado_sale_entera() {
        let texto = "# Foco\n\n## Objective\n\n> objetivo\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | constraint | project | texto con \\| pipe adentro | 2026-12-01 | — | in force |\n";
        let filas = filas_de_foco(&PathBuf::from("foco").join("PROJECT.md"), texto, 0);
        assert_eq!(filas.len(), 1, "la fila se lee como una sola");
        assert_eq!(filas[0].texto, "texto con | pipe adentro");
        assert_eq!(
            filas[0].linea_visible(),
            "- D-1 (project): texto con | pipe adentro"
        );
    }

    #[test]
    fn una_fila_rota_llega_cruda_al_ancla_aunque_diga_ticket() {
        let texto = "# Foco\n\n## Objective\n\n> objetivo\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-301 | objective | project | objetivo sintetico | 2026-01-01 | — | in force |\n| D-302 | decision | project | texto sintetico de cuatro celdas |\n| D-303 | ticket | project | texto sintetico que dice ticket |\n";
        let filas = filas_de_foco(&PathBuf::from("foco").join("PROJECT.md"), texto, 0);
        let visibles: Vec<String> = filas.iter().map(FilaAncla::linea_visible).collect();
        assert!(
            visibles.iter().any(|l| l == "- D-302 (project): fila mal escrita (4 celdas de 7): | D-302 | decision | project | texto sintetico de cuatro celdas |"),
            "la fila corta llega cruda: {visibles:?}"
        );
        let del_ticket = filas.iter().find(|f| f.id == "D-303");
        assert!(
            del_ticket.is_some(),
            "la fila que dice ticket tambien llega: {visibles:?}"
        );
        let del_ticket = del_ticket.unwrap();
        assert!(
            !del_ticket.es_solo_ticket(),
            "no queda relegada a las reglas de ticket"
        );
        assert!(
            visibles.iter().any(|l| l.contains("D-303")
                && l.contains("fila mal escrita (4 celdas de 7): | D-303 | ticket |")),
            "llega cruda entre las visibles: {visibles:?}"
        );
        let pie = pie_sin_caber(&filas.iter().collect::<Vec<_>>());
        assert!(
            pie.contains("D-302") && pie.contains("D-303"),
            "si no cabe, su id sale en el aviso como cualquier otra: {pie}"
        );
    }

    #[test]
    fn borde_exactamente_al_tope_no_recorta() {
        let cuerpo = format!(
            "{}\n{}",
            "x".repeat(100),
            "y".repeat(2 * 1024 - "[pendientes]\n".len() - 100 - 1)
        );
        assert_eq!(
            etiqueta(&cuerpo),
            format!("[pendientes]\n{}", cuerpo.trim())
        );
    }

    #[test]
    fn recorta_sin_espacio_para_cabecera_y_linea_devuelve_vacio() {
        // Hueco de 12 a 43 bytes: ni la cabecera mas una linea entera
        // caben, asi que no hay cola huerfana ni trozo truncado de ella.
        assert_eq!(recorta("[pendientes] no calculado", 20), "");
        assert_eq!(recorta("[pendientes] no calculado", 12), "");
        assert_eq!(recorta("[pendientes]\nPO: nada", 20), "");
        assert_eq!(recorta("[pendientes]\nPO: nada", 12), "");
    }

    #[test]
    fn sin_hueco_para_pendientes_el_bloque_se_omite() {
        // Deja exactamente 20 de hueco para el bloque: cabe la etiqueta
        // sola, pero no la cabecera mas una linea entera (25 en el caso
        // `no calculado`; 21 con cuerpo `PO: nada`).
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let prefijo = format!("<!-- {} -->\n", ruta.display());
        let limite = TOPE_ANCLA_CHARS - 1;
        // (hueco, pendientes, el bloque cabe entero?)
        let casos: [(usize, Option<String>, bool); 5] = [
            (20, None, false),
            (12, None, false),
            (24, None, false),
            (20, Some("PO: nada".to_string()), false),
            (12, Some("PO: nada".to_string()), false),
        ];
        for (disponible, pendientes, cabe) in casos {
            let cuerpo = "x".repeat(limite - disponible - 2 - caracteres(&prefijo));
            let objetivos = vec![(ruta.clone(), cuerpo)];
            let salida = salida_ancla_acotada(
                &[],
                &objetivos,
                vec![],
                &[],
                &[],
                SeccionesOpcionales {
                    pendientes,
                    linea_epicas: None,
                    linea_anota: None,
                },
            );
            assert_eq!(
                salida.contains(ETIQUETA),
                cabe,
                "hueco {disponible}: bloque presente = {cabe}"
            );
            if !cabe {
                assert!(
                    !salida.contains("relay pendientes"),
                    "hueco {disponible}: sin cola huerfana"
                );
            }
            assert!(caracteres(&salida) <= TOPE_ANCLA_CHARS, "cabe en el tope");
        }
        // Con 25 justos, `no calculado` entra entero y el bloque sale.
        let cuerpo = "x".repeat(limite - 25 - 2 - caracteres(&prefijo));
        let salida = salida_ancla_acotada(
            &[],
            &[(ruta, cuerpo)],
            vec![],
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: None,
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            salida.contains(NO_CALCULADO),
            "con el hueco justo el bloque sale entero"
        );
    }

    #[test]
    fn constraint_antigua_entera_y_nuance_nueva_al_pie_al_no_caber() {
        let texto_largo = "instrucción permanente con palabras completas ".repeat(10);
        let mut filas = vec![fila_con("D-1", &texto_largo, "2025-01-01", 1, "constraint")];
        for n in 2..=25usize {
            filas.push(fila_con(
                &format!("D-{n}"),
                &texto_largo,
                "2026-12-01",
                n,
                "nuance",
            ));
        }
        let salida = salida_ancla_acotada(
            &[],
            &[(
                PathBuf::from("foco").join("PROJECT.md"),
                "> el objetivo".to_string(),
            )],
            filas,
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: algo".to_string()),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe: {}",
            caracteres(&salida)
        );
        let linea_constraint = format!("- D-1 (project): {}", texto_largo.trim());
        assert!(
            salida.contains(&linea_constraint),
            "la constraint antigua sale entera:\n{salida}"
        );
        let (_, pie) = salida
            .split_once("Sin caber en la salida:")
            .expect("pie con el resto");
        assert!(
            pie.contains("D-2"),
            "una nuance más nueva queda nombrada en el pie: {pie}"
        );
        assert!(
            salida.find("- D-1 ").expect("constraint") < salida.find("- D-25 ").expect("nuance"),
            "la constraint va antes que cualquier nuance:\n{salida}"
        );
    }

    #[test]
    fn objective_igual_al_objetivo_no_se_repite_ni_va_al_pie() {
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let salida = salida_ancla_acotada(
            &[],
            &[(ruta.clone(), "> probar el ancla del proyecto".to_string())],
            vec![
                fila_con(
                    "D-1",
                    "probar el ancla del proyecto",
                    "2026-12-01",
                    1,
                    "objective",
                ),
                fila_con(
                    "D-2",
                    "regla permanente distinta",
                    "2026-12-02",
                    2,
                    "constraint",
                ),
            ],
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: nada".to_string()),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert_eq!(
            salida.matches("probar el ancla del proyecto").count(),
            1,
            "el objetivo sale una sola vez:\n{salida}"
        );
        assert!(
            !salida.contains("- D-1 "),
            "la fila repetida no se imprime:\n{salida}"
        );
        assert!(!salida.contains("D-1"), "ni se nombra en el pie:\n{salida}");

        // Con texto distinto, la fila objective sí se imprime.
        let salida = salida_ancla_acotada(
            &[],
            &[(ruta.clone(), "> probar el ancla del proyecto".to_string())],
            vec![fila_con(
                "D-3",
                "un objetivo que no está arriba",
                "2026-12-01",
                1,
                "objective",
            )],
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: nada".to_string()),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            salida.contains("- D-3 (project): un objetivo que no está arriba"),
            "con texto distinto sale como fila:\n{salida}"
        );

        // Mismo texto, otro archivo: el objetivo de ese archivo manda.
        let ruta_epica = PathBuf::from("foco").join("EPIC.md");
        let mut fila_epica = fila_con(
            "D-4",
            "probar el ancla del proyecto",
            "2026-12-01",
            1,
            "objective",
        );
        fila_epica.ruta = ruta_epica.clone();
        let salida = salida_ancla_acotada(
            &[],
            &[
                (ruta, "> probar el ancla del proyecto".to_string()),
                (ruta_epica, "> mandar otra cosa".to_string()),
            ],
            vec![fila_epica],
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: nada".to_string()),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            salida.contains("- D-4 (project): probar el ancla del proyecto"),
            "en su archivo el texto no está en el objetivo y sale:\n{salida}"
        );
    }

    #[test]
    fn pendientes_reserva_su_primera_linea_con_el_espacio_copado() {
        let texto = "instrucción larga con tildes áéíóú ".repeat(12);
        let filas: Vec<FilaAncla> = (1..=60)
            .map(|n| fila(&format!("D-{n}"), &texto, "2026-01-01", n))
            .collect();
        let cuerpo = format!(
            "PO: primera línea de pendientes\n{}",
            "fila de pendiente con texto completo\n".repeat(30)
        );
        let salida = salida_ancla_acotada(
            &[],
            &[(
                PathBuf::from("foco").join("PROJECT.md"),
                "> el objetivo entero del proyecto".to_string(),
            )],
            filas,
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some(cuerpo),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe: {}",
            caracteres(&salida)
        );
        assert!(
            salida.contains("Sin caber"),
            "el espacio está copado:\n{salida}"
        );
        assert!(
            salida.contains("[pendientes]\nPO: primera línea de pendientes"),
            "la primera línea de pendientes sale completa pese al copo:\n{salida}"
        );
    }

    #[test]
    fn primera_linea_acentuada_de_380_caracteres_cabe_en_caracteres() {
        // 380 caracteres y 760 bytes: la reserva topa en 400 caracteres,
        // así que en caracteres la primera línea cabe (cabecera + línea
        // = 393) y en bytes no. Quedan líneas detrás y la cola no cabe
        // con la primera: sale ella, sin cola, antes que omitida.
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let prefijo = format!("<!-- {} -->\n", ruta.display());
        let limite = TOPE_ANCLA_CHARS - 1;
        let disponible = 405;
        let cuerpo = "x".repeat(limite - disponible - 2 - caracteres(&prefijo));
        let primera = "á".repeat(380);
        let pendientes = format!("{primera}\n{}", "y".repeat(50));
        let salida = salida_ancla_acotada(
            &[],
            &[(ruta, cuerpo)],
            vec![],
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some(pendientes),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            salida.contains(&format!("[pendientes]\n{primera}")),
            "la primera línea acentuada sale completa:\n{salida}"
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe en el tope: {}",
            caracteres(&salida)
        );
    }

    #[test]
    fn avisos_de_formato_al_final_solo_si_caben() {
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let avisos = vec![
            "[focus] no /x/PROJECT.md: the project objective is not written down.".to_string(),
            "[focus] /x/lines is ignored: there is no line level.".to_string(),
        ];
        let banderas = vec!["[ancla] PROJECT.md: anchor is 61 lines (max 60)".to_string()];
        let salida = salida_ancla_acotada(
            &avisos,
            &[(ruta.clone(), "> el objetivo".to_string())],
            vec![fila("D-1", "instrucción corta", "2026-01-01", 1)],
            &banderas,
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: nada".to_string()),
                linea_epicas: Some("Otras épicas con instrucciones vigentes (relay ancla <proyecto> --epic <épica>): epic-a (2)".to_string()),
                linea_anota: None,
            },
        );
        let primero = salida.find("[focus] no /x").expect("aviso de falta arriba");
        let objetivo = salida.find("> el objetivo").expect("objetivo");
        assert!(
            primero < objetivo,
            "la falta de archivo sigue arriba:\n{salida}"
        );
        let pos_pendientes = salida.find("[pendientes]").expect("pendientes");
        let pos_formato = salida
            .find("[focus] /x/lines is ignored")
            .expect("formato sale si cabe");
        assert!(
            pos_formato > pos_pendientes && salida.find("[ancla]").expect("ancla") > pos_formato,
            "los avisos de formato van después de todo lo demás:\n{salida}"
        );
        assert!(
            salida.trim_end().ends_with("anchor is 61 lines (max 60)"),
            "el formato cierra la salida:\n{salida}"
        );

        // Copado a propósito: aviso + objetivo dejan 20 caracteres de
        // hueco, menos que un aviso de formato entero.
        let limite = TOPE_ANCLA_CHARS - 1;
        let prefijo = format!("<!-- {} -->\n", ruta.display());
        let aviso_top = &avisos[0];
        let cuerpo = "x".repeat(limite - 20 - caracteres(aviso_top) - 2 - caracteres(&prefijo));
        let salida = salida_ancla_acotada(
            &avisos,
            &[(ruta, cuerpo)],
            vec![],
            &banderas,
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: algo".to_string()),
                linea_epicas: None,
                linea_anota: None,
            },
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe: {}",
            caracteres(&salida)
        );
        assert!(
            !salida.contains("is ignored"),
            "sin hueco el aviso de formato se omite:\n{salida}"
        );
        assert!(
            !salida.contains("[ancla]"),
            "sin hueco la bandera se omite:\n{salida}"
        );
        assert!(
            salida.starts_with("[focus] no /x/PROJECT.md"),
            "la falta de archivo sigue arriba:\n{salida}"
        );
    }

    #[test]
    fn linea_epicas_nombra_solo_las_con_filas_y_excluye_la_incluida() {
        let dir = std::env::temp_dir().join(format!(
            "relay-ancla-epicas-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("reloj")
                .as_nanos()
        ));
        let tabla = "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n";
        let escribir = |epica: &str, cuerpo: &str| {
            std::fs::create_dir_all(dir.join(epica)).expect("dir epica");
            std::fs::write(
                dir.join(epica).join("EPIC.md"),
                format!("# Épica {epica}\n\n## Objective\n\n> objetivo {epica}\n\n{tabla}{cuerpo}"),
            )
            .expect("EPIC.md");
        };
        escribir(
            "epic-a",
            "| D-1 | constraint | project | primera regla | 2026-12-01 | — | in force |\n| D-2 | decision | project | segunda regla | 2026-12-02 | — | in force |\n| D-3 | nuance | project | superada | 2026-12-01 | — | superseded by D-1 |\n",
        );
        escribir(
            "epic-b",
            "| D-1 | constraint | project | superada | 2026-12-01 | — | superseded by D-9 |\n",
        );
        escribir(
            "epic-c",
            "| D-1 | constraint | project | regla incluida | 2026-12-01 | — | in force |\n",
        );
        escribir(
            "epic-d",
            "| D-1 | decision | project | regla suelta | 2026-12-01 | — | in force |\n",
        );
        let incluida = dir.join("epic-c").join("EPIC.md");
        let linea = linea_epicas(&dir, Some(&incluida)).expect("hay una épica con filas");
        assert!(
            linea.contains("epic-a (2)"),
            "nombra la épica con su cantidad: {linea}"
        );
        assert!(
            linea.contains("epic-d (1)"),
            "la segunda épica, solo con su cantidad: {linea}"
        );
        assert!(
            linea.contains("(relay ancla <proyecto> --epic <épica>):"),
            "y cómo leerlas, con el comando una sola vez: {linea}"
        );
        assert_eq!(
            linea.matches("relay ancla <proyecto> --epic").count(),
            1,
            "el comando aparece una sola vez, no por épica: {linea}"
        );
        assert!(
            !linea.contains("epic-b"),
            "sin filas in force no se nombra: {linea}"
        );
        assert!(
            !linea.contains("epic-c"),
            "la ya incluida no se repite: {linea}"
        );
        assert_eq!(linea.matches('\n').count(), 0, "una sola línea: {linea}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn linea_anota_lo_dicho_nombra_la_in_force_mas_nueva_y_desempata_abajo() {
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let texto = "# Foco\n\n## Objective\n\n> objetivo\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | constraint | project | primera | 2026-01-01 | — | in force |\n| D-2 | constraint | project | segunda | 2026-01-03 | — | in force |\n| D-3 | constraint | project | tercera | 2026-01-02 | — | in force |\n| D-4 | constraint | project | cuarta | 2026-01-03 | — | in force |\n| D-9 | constraint | project | archivada más nueva | 2026-12-31 | — | superseded by D-4 |\n";
        let filas = filas_de_foco(&ruta, texto, 0);
        let linea = linea_anota_lo_dicho(&ruta, &filas);
        assert!(
            linea.contains(&format!(
                "Última instrucción anotada en {}: D-4 (2026-01-03).",
                ruta.display()
            )),
            "a igual fecha manda la de más abajo y la archivada no cuenta: {linea}"
        );
        assert!(!linea.contains("D-9"), "la archivada no se nombra: {linea}");
        assert!(
            linea.contains(
                "se comparan con el foco las instrucciones del dueño que trae el resumen"
            ),
            "pide comparar el resumen con el foco: {linea}"
        );
        assert!(
            linea.contains("palabras textuales") && linea.contains("EPIC.md de su épica"),
            "las que falten se anotan textuales en la ruta o en su EPIC.md: {linea}"
        );
        assert!(
            caracteres(&linea.replace(&ruta.display().to_string(), "")) <= 300,
            "sin contar la ruta no pasa de 300: {}",
            caracteres(&linea.replace(&ruta.display().to_string(), ""))
        );
        assert!(
            !linea.starts_with("- D-") && !linea.starts_with("[pendientes]"),
            "no abre con las formas que lee el despertar: {linea}"
        );
        assert_eq!(linea.matches('\n').count(), 0, "una sola línea: {linea}");
    }

    #[test]
    fn linea_anota_lo_dicho_sin_filas_dice_que_todavia_no_hay_ninguna() {
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let linea = linea_anota_lo_dicho(&ruta, &[]);
        assert!(
            linea.contains(&format!(
                "Todavía no hay ninguna instrucción anotada en {}.",
                ruta.display()
            )),
            "sin filas vigentes lo dice: {linea}"
        );
        assert!(
            linea.contains("resumen") && linea.contains("palabras textuales"),
            "y aun así pide anotar las que falten: {linea}"
        );
        assert!(
            caracteres(&linea.replace(&ruta.display().to_string(), "")) <= 300,
            "sin contar la ruta no pasa de 300: {}",
            caracteres(&linea.replace(&ruta.display().to_string(), ""))
        );
    }

    #[test]
    fn linea_anota_lo_dicho_con_un_id_largo_no_pasa_de_300_sin_la_ruta() {
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let id_largo = format!("D-{}", "x".repeat(80));
        let filas = vec![fila(&id_largo, "texto", "2026-01-03", 1)];
        let linea = linea_anota_lo_dicho(&ruta, &filas);
        assert!(
            linea.contains(&id_largo) && linea.contains("2026-01-03"),
            "nombra el id entero y su fecha: {linea}"
        );
        assert!(
            caracteres(&linea.replace(&ruta.display().to_string(), "")) <= 300,
            "sin contar la ruta no pasa de 300 ni con un id largo: {}",
            caracteres(&linea.replace(&ruta.display().to_string(), ""))
        );
        assert!(
            linea.contains("resumen") && linea.contains("palabras textuales"),
            "sigue pidiendo comparar y anotar textual: {linea}"
        );
    }

    #[test]
    fn linea_anota_lo_dicho_nombra_focus_agregar_en_ambas_formas() {
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let normal = linea_anota_lo_dicho(&ruta, &[fila("D-4", "texto", "2026-01-03", 1)]);
        assert!(
            normal.contains("`relay focus agregar`"),
            "la forma normal nombra el comando: {normal}"
        );
        assert!(
            caracteres(&normal.replace(&ruta.display().to_string(), "")) <= 300,
            "sin contar la ruta no pasa de 300: {}",
            caracteres(&normal.replace(&ruta.display().to_string(), ""))
        );
        let id_largo = format!("D-{}", "x".repeat(80));
        let larga = linea_anota_lo_dicho(&ruta, &[fila(&id_largo, "texto", "2026-01-03", 1)]);
        assert!(
            larga.contains("`relay focus agregar`"),
            "la forma corta también nombra el comando: {larga}"
        );
        assert!(
            caracteres(&larga.replace(&ruta.display().to_string(), "")) <= 300,
            "la forma corta no pasa de 300 ni con un id largo: {}",
            caracteres(&larga.replace(&ruta.display().to_string(), ""))
        );
    }

    #[test]
    fn linea_anota_sale_con_el_foco_lleno_antes_de_las_instrucciones() {
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let texto = "instrucción larga con tildes áéíóú ".repeat(12);
        let filas: Vec<FilaAncla> = (1..=60)
            .map(|n| fila(&format!("D-{n}"), &texto, "2026-01-01", n))
            .collect();
        let linea = linea_anota_lo_dicho(&ruta, &filas);
        let salida = salida_ancla_acotada(
            &[],
            &[(
                ruta.clone(),
                "> el objetivo entero del proyecto".to_string(),
            )],
            filas,
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: Some("PO: algo".to_string()),
                linea_epicas: None,
                linea_anota: Some(linea.clone()),
            },
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe en el tope: {}",
            caracteres(&salida)
        );
        assert!(
            salida.contains(&linea),
            "la línea fija sale con el foco lleno:\n{salida}"
        );
        assert!(
            salida.find(&linea).expect("línea fija")
                < salida.find("- D-60 ").expect("primera instrucción"),
            "va antes de las instrucciones:\n{salida}"
        );
        assert!(
            salida.contains("Sin caber"),
            "el foco está lleno de verdad:\n{salida}"
        );
    }

    #[test]
    fn linea_anota_no_se_omite_con_un_objetivo_que_desborda() {
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let linea = linea_anota_lo_dicho(&ruta, &[]);
        let salida = salida_ancla_acotada(
            &[],
            &[(ruta, "x".repeat(12_000))],
            vec![],
            &[],
            &[],
            SeccionesOpcionales {
                pendientes: None,
                linea_epicas: None,
                linea_anota: Some(linea.clone()),
            },
        );
        assert!(
            salida.contains(&linea),
            "nunca se omite por falta de espacio:\n{salida}"
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe en el tope: {}",
            caracteres(&salida)
        );
    }
}
