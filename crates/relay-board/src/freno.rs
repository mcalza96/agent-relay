//! The register brake note: the gate row of `status sin-retroceso`. No IO.
#![forbid(unsafe_code)]

/// Note prefix of the no-regression brake.
pub const PREFIJO: &str = "ESTADO-SIN-RETROCESO";

/// The gate row note (`status._nota_revision`).
pub fn nota_revision(
    comparados: usize,
    retrocedidos: &[String],
    omitido: Option<&str>,
    estado_ok: Option<&str>,
) -> String {
    let mut nota = format!(
        "{PREFIJO}: comparados={comparados} retrocedidos={}",
        retrocedidos.len()
    );
    if let Some(o) = omitido.filter(|o| !o.trim().is_empty()) {
        nota.push_str(&format!(" omitido={o}"));
    }
    if !retrocedidos.is_empty() {
        nota.push_str(&format!(" ({})", retrocedidos.join(", ")));
    }
    if let Some(ok) = estado_ok.filter(|o| !o.trim().is_empty()) {
        nota.push_str(&format!(" estado-ok={ok}"));
    }
    nota
}
