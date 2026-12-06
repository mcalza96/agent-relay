//! Single-project view: flow, gate, devs and background blocks.
#![forbid(unsafe_code)]

use super::cells::{cell, cells, minutes, tabla, CellStyle, FLOW_CAUSES, GATE_CAUSES};
use super::format::{
    datum, format_duration, format_ms, format_num, format_pct, nivel, pct_token, short_name,
    texto_ahora,
};
use crate::style::{self, Mode};
use serde_json::Value;

pub fn block_flow(foto: &Value, mode: Option<Mode>) -> Vec<String> {
    let uno = &foto["ventanas"]["1h"]["flujo"];
    let hoy = &foto["ventanas"]["hoy"]["flujo"];
    let mut filas = vec![cells(
        "FLUJO",
        "1h",
        "hoy",
        (None, None),
        mode,
        CellStyle::header(),
    )];
    for (titulo, clave) in [("entregas", "entregas"), ("merges", "merges")] {
        filas.push(cells(
            titulo,
            &cell(foto, "gates", &uno[clave], "1h", format_num, mode),
            &cell(foto, "gates", &hoy[clave], "hoy", format_num, mode),
            (None, None),
            mode,
            CellStyle::plain(),
        ));
    }
    filas.push(cells(
        "devueltas",
        &cell(
            foto,
            "gates",
            &uno["devoluciones"]["total"],
            "1h",
            format_num,
            mode,
        ),
        &cell(
            foto,
            "gates",
            &hoy["devoluciones"]["total"],
            "hoy",
            format_num,
            mode,
        ),
        (None, None),
        mode,
        CellStyle::plain(),
    ));
    for causa in FLOW_CAUSES {
        filas.push(cells(
            &format!(" {causa}"),
            &cell(
                foto,
                "gates",
                &uno["devoluciones"]["por_causa"][causa],
                "1h",
                format_num,
                mode,
            ),
            &cell(
                foto,
                "gates",
                &hoy["devoluciones"]["por_causa"][causa],
                "hoy",
                format_num,
                mode,
            ),
            (None, None),
            mode,
            CellStyle::plain(),
        ));
    }
    let tasa_u = uno["primera_pasada"]["tasa"].clone();
    let tasa_h = hoy["primera_pasada"]["tasa"].clone();
    let nivel_u = nivel("primera_pasada", tasa_u.as_f64().map(|t| t * 100.0));
    let nivel_h = nivel("primera_pasada", tasa_h.as_f64().map(|t| t * 100.0));
    let barra = style::bar(
        tasa_h.as_f64(),
        Some(1.0),
        style::level_color(nivel_h),
        mode,
        8,
    );
    filas.push(cells(
        "1.ª pasada",
        &cell(
            foto,
            "gates",
            &Value::from(format_pct(&tasa_u)),
            "1h",
            |v| v.as_str().unwrap_or("").to_string(),
            mode,
        ),
        &cell(
            foto,
            "gates",
            &Value::from(format_pct(&tasa_h)),
            "hoy",
            |v| v.as_str().unwrap_or("").to_string(),
            mode,
        ),
        (Some(nivel_u), Some(nivel_h)),
        mode,
        CellStyle::barred(&barra),
    ));
    tabla(filas, mode)
}

pub fn block_gate(foto: &Value, mode: Option<Mode>) -> Vec<String> {
    let uno = &foto["ventanas"]["1h"]["gate"];
    let hoy = &foto["ventanas"]["hoy"]["gate"];
    let mut filas = vec![cells(
        "GATE",
        "1h",
        "hoy",
        (None, None),
        mode,
        CellStyle::header(),
    )];
    for (titulo, clave, cual, umbral) in [
        ("espera p50", "espera", "p50", "gate_espera_p50"),
        ("espera p90", "espera", "p90", "gate_espera_p90"),
        ("dura p50", "duracion", "p50", "gate_dura_p50"),
        ("dura p90", "duracion", "p90", "gate_dura_p90"),
    ] {
        filas.push(cells(
            titulo,
            &format_duration(&uno[clave][cual]),
            &format_duration(&hoy[clave][cual]),
            (
                Some(nivel(umbral, minutes(&uno[clave][cual]))),
                Some(nivel(umbral, minutes(&hoy[clave][cual]))),
            ),
            mode,
            CellStyle::plain(),
        ));
    }
    for titulo in ["rojos", "flaky", "incremental", "completa", "cache"] {
        let niveles = if titulo == "flaky" {
            (
                Some(nivel("flaky", uno[titulo].as_f64())),
                Some(nivel("flaky", hoy[titulo].as_f64())),
            )
        } else {
            (None, None)
        };
        filas.push(cells(
            titulo,
            &cell(foto, "gates", &uno[titulo], "1h", format_num, mode),
            &cell(foto, "gates", &hoy[titulo], "hoy", format_num, mode),
            niveles,
            mode,
            CellStyle::plain(),
        ));
    }
    let flujo_u = &foto["ventanas"]["1h"]["flujo"]["devoluciones"]["por_causa"];
    let flujo_h = &foto["ventanas"]["hoy"]["flujo"]["devoluciones"]["por_causa"];
    for causa in GATE_CAUSES {
        filas.push(cells(
            causa,
            &cell(foto, "gates", &flujo_u[causa], "1h", format_num, mode),
            &cell(foto, "gates", &flujo_h[causa], "hoy", format_num, mode),
            (None, None),
            mode,
            CellStyle::plain(),
        ));
    }
    tabla(filas, mode)
}

/// AHORA opens the frame, outside the DEVS table.
pub fn block_now(foto: &Value, mode: Option<Mode>) -> Vec<String> {
    let actual = &foto["ahora"]["carga"];
    let texto = texto_ahora(actual, actual.get("hora").and_then(Value::as_str));
    vec![
        style::paint("AHORA", Some(style::ACCENT), true, false, mode)
            + &style::paint(
                &format!(
                    "  vivos {} · suites {} · {texto}",
                    datum(&actual["devs"], format_num, "CIEGO:carga"),
                    datum(&actual["suites"], format_num, "CIEGO:carga"),
                ),
                None,
                true,
                false,
                mode,
            ),
    ]
}

pub fn block_devs(foto: &Value, mode: Option<Mode>, width: usize) -> Vec<String> {
    let uno = &foto["ventanas"]["1h"]["devs"];
    let hoy = &foto["ventanas"]["hoy"]["devs"];
    let mut filas = vec![cells(
        "DEVS",
        "1h",
        "hoy",
        (None, None),
        mode,
        CellStyle::header(),
    )];
    filas.push(cells(
        "sesiones",
        &cell(foto, "metricas", &uno["sesiones"], "1h", format_num, mode),
        &cell(foto, "metricas", &hoy["sesiones"], "hoy", format_num, mode),
        (None, None),
        mode,
        CellStyle::plain(),
    ));
    filas.push(cells(
        "dur p50",
        &format_duration(&uno["duracion"]["p50"]),
        &format_duration(&hoy["duracion"]["p50"]),
        (
            Some(nivel("dur_sesion_p50", minutes(&uno["duracion"]["p50"]))),
            Some(nivel("dur_sesion_p50", minutes(&hoy["duracion"]["p50"]))),
        ),
        mode,
        CellStyle::plain(),
    ));
    let modelos: Vec<&str> = hoy
        .get("modelos")
        .and_then(Value::as_object)
        .map(|m| m.keys().map(String::as_str).take(2).collect())
        .unwrap_or_default();
    for modelo in &modelos {
        filas.push(cells(
            &short_name(modelo, width),
            &cell(
                foto,
                "metricas",
                &uno["modelos"][modelo],
                "1h",
                format_num,
                mode,
            ),
            &cell(
                foto,
                "metricas",
                &hoy["modelos"][modelo],
                "hoy",
                format_num,
                mode,
            ),
            (None, None),
            mode,
            CellStyle::plain(),
        ));
    }
    let tok = foto.get("tokens").and_then(|t| t.get("devs"));
    let tok_u = tok.and_then(|t| t.get("1h")).unwrap_or(&Value::Null);
    let tok_h = tok.and_then(|t| t.get("hoy")).unwrap_or(&Value::Null);
    filas.push(cells(
        "tok/entr.",
        &datum(&tok_u["tok_p50"], format_num, "ciego"),
        &datum(&tok_h["tok_p50"], format_num, "ciego"),
        (None, None),
        mode,
        CellStyle::plain(),
    ));
    filas.push(cells(
        "caché",
        &datum(&tok_u["cache_pct"], pct_token, "ciego"),
        &datum(&tok_h["cache_pct"], pct_token, "ciego"),
        (None, None),
        mode,
        CellStyle::plain(),
    ));
    for modelo in &modelos {
        let pm_u = &tok_u["por_modelo"][modelo];
        let pm_h = &tok_h["por_modelo"][modelo];
        filas.push(cells(
            &format!(" {}", &modelo[..modelo.len().min(10)]),
            &datum(&pm_u["tok_p50"], format_num, "ciego"),
            &datum(&pm_h["tok_p50"], format_num, "ciego"),
            (None, None),
            mode,
            CellStyle::plain(),
        ));
        filas.push(cells(
            "  caché",
            &datum(&pm_u["cache_pct"], pct_token, "ciego"),
            &datum(&pm_h["cache_pct"], pct_token, "ciego"),
            (None, None),
            mode,
            CellStyle::plain(),
        ));
    }
    tabla(filas, mode)
}

pub fn block_fondo(foto: &Value, mode: Option<Mode>) -> Vec<String> {
    let uno = &foto["ventanas"]["1h"]["fondo"];
    let hoy = &foto["ventanas"]["hoy"]["fondo"];
    let mut marcas = String::new();
    for fuente in ["wakes", "ticks", "costo-fondo"] {
        let cob = &foto["cobertura"][fuente];
        if cob.get("ciego").and_then(Value::as_bool).unwrap_or(false)
            || !cob
                .get("cubre_hoy")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        {
            marcas.push('*');
        }
    }
    let mut filas = vec![cells(
        "FONDO",
        "1h",
        &format!("hoy{marcas}"),
        (None, None),
        mode,
        CellStyle::header(),
    )];
    for (titulo, clave, fuente) in [
        ("despertares", "despertares", "wakes"),
        ("ticks omit.", "ticks_omitidos", "ticks"),
    ] {
        filas.push(cells(
            titulo,
            &cell(foto, fuente, &uno[clave]["total"], "1h", format_num, mode),
            &cell(foto, fuente, &hoy[clave]["total"], "hoy", format_num, mode),
            (None, None),
            mode,
            CellStyle::plain(),
        ));
    }
    filas.push(cells(
        "CPU fondo",
        &cell(
            foto,
            "costo-fondo",
            &uno["cpu"]["total"],
            "1h",
            format_ms,
            mode,
        ),
        &cell(
            foto,
            "costo-fondo",
            &hoy["cpu"]["total"],
            "hoy",
            format_ms,
            mode,
        ),
        (None, None),
        mode,
        CellStyle::plain(),
    ));
    tabla(filas, mode)
}
