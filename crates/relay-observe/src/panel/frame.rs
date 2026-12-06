//! Single-project view: cycle, reasons, footer and layout.
#![forbid(unsafe_code)]

use super::cells::{cells, CellStyle};
use super::format::{format_duration, format_num};
use super::running::{block_running, block_stuck};
use super::single::{block_devs, block_flow, block_fondo, block_gate, block_now};
use crate::style::{self, Column, Mode};
use serde_json::Value;

/// Stacked layout under this width; side by side above it.
pub const STACKED_WIDTH: usize = 100;

fn block_cycle(foto: &Value, mode: Option<Mode>) -> Vec<String> {
    let cols = [
        Column {
            key: "etapa",
            width: 24,
            right: false,
        },
        Column {
            key: "1h",
            width: 7,
            right: true,
        },
        Column {
            key: "hoy",
            width: 16,
            right: true,
        },
    ];
    let width: usize = cols.iter().map(|c| c.width).sum();
    let hoy_c = &foto["ciclo"]["hoy"];
    let ayer = &foto["ciclo"]["ayer"];
    let mut filas = vec![cells(
        "CICLO p50",
        "hoy",
        "ayer a esta hora",
        (None, None),
        mode,
        CellStyle::header(),
    )];
    for (titulo, clave) in [
        ("lanzar → entrega verde", "lanzar_entrega"),
        ("entrega verde → aprobada", "entrega_aprobada"),
        ("aprobada → main", "aprobada_main"),
        ("lanzar → main", "total"),
    ] {
        filas.push(vec![
            (
                "titulo".to_string(),
                style::paint(titulo, None, false, true, mode),
            ),
            ("1h".to_string(), format_duration(&hoy_c[clave]["p50"])),
            ("hoy".to_string(), format_duration(&ayer[clave]["p50"])),
        ]);
    }
    style::table(&cols, &filas, width, "", mode)
}

fn block_reasons(foto: &Value, mode: Option<Mode>) -> Vec<String> {
    let Some(razones) = foto.get("razones") else {
        return Vec::new();
    };
    let g = &razones["hoy"];
    let (rojas, corridas, rp) = (&g["rojas"][0], &g["rojas"][1], g["rojas"][2].clone());
    let (cache, ped, cp) = (&g["cache"][0], &g["cache"][1], g["cache"][2].clone());
    let mut filas = vec![
        format!(
            "RAZONES GATE  corridas {} · rojas {}{}",
            format_num(corridas),
            format_num(rojas),
            match rp {
                Value::Null => " (—)".to_string(),
                _ => format!(" ({} %)", format_num(&rp)),
            }
        ),
        format!(
            "              caché {} de {}{}",
            format_num(cache),
            format_num(ped),
            match cp {
                Value::Null => " (—)".to_string(),
                _ => format!(" ({} %)", format_num(&cp)),
            }
        ),
    ];
    if let Some(larga) = razones.get("larga").and_then(Value::as_array) {
        if larga.len() >= 2 {
            filas.push(format!(
                "              más larga {} ({})",
                format_duration(&larga[0]),
                larga[1].as_str().unwrap_or(""),
            ));
        }
    }
    let cpu = razones.get("cpu").unwrap_or(&Value::Null);
    if cpu.is_null() {
        filas.push("        FONDO CPU ciego".to_string());
    } else if let Some(arr) = cpu.as_array() {
        filas.push(format!(
            "        FONDO CPU {} % de un núcleo (mayor: {} {} %)",
            format_num(&arr[0]),
            arr.get(1).and_then(Value::as_str).unwrap_or(""),
            format_num(arr.get(2).unwrap_or(&Value::Null)),
        ));
    }
    filas
        .into_iter()
        .map(|x| style::paint(&x, None, false, true, mode))
        .collect()
}

/// Footer with the local hour, refresh rate and coverage notes.
pub fn footer(
    foto: &Value,
    nombre: &str,
    cada: f64,
    hora: &str,
    mode: Option<Mode>,
) -> Vec<String> {
    let cpu_ms = foto
        .get("costo")
        .and_then(|c| c.get("cpu_ms"))
        .unwrap_or(&Value::Null);
    let mut filas = vec![format!(
        "relay panel · {nombre} · {hora} · refresco {} s · {} ms CPU",
        format_num(&Value::from(cada)),
        format_num(cpu_ms),
    )];
    let mut notas = Vec::new();
    if let Some(cobertura) = foto.get("cobertura").and_then(Value::as_object) {
        for (fuente, cob) in cobertura {
            if cob.get("ciego").and_then(Value::as_bool).unwrap_or(false) {
                notas.push(format!(
                    "CIEGO:{}",
                    cob.get("registro")
                        .and_then(Value::as_str)
                        .unwrap_or(fuente)
                ));
            } else if !cob
                .get("cubre_hoy")
                .and_then(Value::as_bool)
                .unwrap_or(true)
            {
                if let Some(desde) = cob.get("desde").and_then(Value::as_f64) {
                    let t = foto.get("t").and_then(Value::as_f64).unwrap_or(0.0);
                    notas.push(format!(
                        "* {fuente} cubre {} h (retención del registro)",
                        format_num(&Value::from(
                            (0.0f64.max(t - desde) / 3600.0 * 10.0).round_ties_even() / 10.0
                        )),
                    ));
                }
            }
        }
    }
    if !notas.is_empty() {
        filas.push(notas.join(" · "));
    }
    filas
        .into_iter()
        .map(|x| style::paint(&x, None, false, true, mode))
        .collect()
}

fn side_by_side(
    bloques: Vec<Vec<String>>,
    width: usize,
    partes: &[usize],
    mode: Option<Mode>,
) -> Vec<String> {
    let disp = width.saturating_sub(2 * bloques.len().saturating_sub(1));
    let mut anchos: Vec<usize> = partes.iter().map(|p| (disp * p / 100).max(8)).collect();
    if !anchos.is_empty() {
        let resto: usize = anchos[..anchos.len() - 1].iter().sum();
        let last = anchos.len() - 1;
        anchos[last] = disp.saturating_sub(resto);
    }
    let cols: Vec<Column> = anchos
        .iter()
        .enumerate()
        .map(|(i, w)| Column {
            key: Box::leak(format!("b{i}").into_boxed_str()),
            width: *w,
            right: false,
        })
        .collect();
    let filas = vec![bloques
        .into_iter()
        .enumerate()
        .map(|(i, b)| (format!("b{i}"), b.join("\n")))
        .collect::<Vec<(String, String)>>()];
    style::table(&cols, &filas, width, "  ", mode)
}

/// Full single-project text: a pure function of photo, width and label.
pub fn render(
    foto: &Value,
    width: usize,
    nombre: &str,
    cada: f64,
    hora: &str,
    mode: Option<Mode>,
) -> String {
    let width = width.max(24);
    let abiertas = foto["ahora"]
        .get("en_curso")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let bloques = vec![
        block_flow(foto, mode),
        block_gate(foto, mode),
        block_devs(foto, mode, width),
        block_fondo(foto, mode),
    ];
    let pie = footer(foto, nombre, cada, hora, mode);
    let cut_all = |lineas: Vec<String>| {
        lineas
            .into_iter()
            .map(|x| style::cut(&x, width, mode))
            .collect::<Vec<String>>()
    };
    let mut lineas = cut_all(block_now(foto, mode));
    if !abiertas.is_empty() {
        lineas.push(String::new());
        lineas.extend(cut_all(block_running(foto, mode)));
    } else {
        let mut con_atascos = bloques.clone();
        con_atascos.push(block_stuck(foto, mode));
        if width <= STACKED_WIDTH {
            for bloque in con_atascos {
                lineas.extend(cut_all([String::new()].into_iter().chain(bloque).collect()));
            }
        } else {
            lineas.push(String::new());
            lineas.extend(side_by_side(
                con_atascos[..3].to_vec(),
                width,
                &[40, 28, 32],
                mode,
            ));
            lineas.push(String::new());
            lineas.extend(side_by_side(
                con_atascos[3..].to_vec(),
                width,
                &[33, 67],
                mode,
            ));
        }
        return finish(lineas, foto, width, &pie, mode);
    }
    if width <= STACKED_WIDTH {
        for bloque in bloques {
            lineas.extend(cut_all([String::new()].into_iter().chain(bloque).collect()));
        }
    } else {
        lineas.push(String::new());
        lineas.extend(side_by_side(
            bloques[..3].to_vec(),
            width,
            &[40, 28, 32],
            mode,
        ));
        lineas.push(String::new());
        lineas.extend(side_by_side(bloques[3..].to_vec(), width, &[33, 67], mode));
    }
    finish(lineas, foto, width, &pie, mode)
}

fn finish(
    mut lineas: Vec<String>,
    foto: &Value,
    width: usize,
    pie: &[String],
    mode: Option<Mode>,
) -> String {
    let ciclo = foto.get("ciclo").unwrap_or(&Value::Null);
    let hay_n = ["hoy", "ayer"].iter().any(|v| {
        ciclo
            .get(v)
            .and_then(|c| c.get("n"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0
    });
    if hay_n {
        lineas.push(String::new());
        lineas.extend(
            block_cycle(foto, mode)
                .into_iter()
                .map(|x| style::cut(&x, width, mode)),
        );
    }
    if foto.get("razones").is_some() {
        lineas.push(String::new());
        lineas.extend(
            block_reasons(foto, mode)
                .into_iter()
                .map(|x| style::cut(&x, width, mode)),
        );
    }
    lineas.push(String::new());
    lineas.extend(pie.iter().map(|x| style::cut(x, width, mode)));
    lineas.join("\n").trim_end().to_string()
}
