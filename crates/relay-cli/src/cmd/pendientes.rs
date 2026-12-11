//! `relay pendientes` (RUST-70-STATUS): read-only projection of the pending work.
//!
//! `relay pendientes [PROYECTO] [--buzon BUZON]` prints what the code already
//! derives, for the PO or one PM, without writing anything. `--payload-json`
//! serves the two bridge ops the wakers use (`bloque`, `texto`).
//!
//! Intentional differences with `board/pending.py`: the `[pendientes]`
//! drop hint now reads `relay status marcar` (native); line-quiet rows and
//! watchlist late rows are not projected (they stay in `relay pr_watch`
//! and the wake notice); the deadline thread is gone — the caller bounds
//! the call itself.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use relay_board::reunir;
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_engine::{vida, vida_lecturas};
use serde_json::{json, Value};

pub(crate) fn uso() -> i32 {
    eprintln!("uso: relay pendientes [PROYECTO] [--buzon BUZON]");
    2
}

pub(crate) fn tomar(args: &[String], flag: &str) -> Option<String> {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == flag {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

pub(crate) fn gestion_de(args: &[String], proyecto: Option<&str>) -> PathBuf {
    if let Some(g) = tomar(args, "--gestion") {
        return PathBuf::from(g);
    }
    match proyecto {
        Some(pr) => crate::status::gestion_de(pr),
        None => crate::status::gestion_de("."),
    }
}

pub(crate) fn ahora_epoch() -> f64 {
    if let Some(fijo) = Sistema.var("RELAY_AHORA_EPOCH") {
        if let Ok(e) = fijo.trim().parse::<f64>() {
            return e;
        }
    }
    // Edge clock like `lanzables::ahora_epoch` (the pure board takes `ahora`
    // as data; only this CLI edge reads the wall clock).
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `RELAY_AHORA` (tests, `store.FMT`) or the system clock.
pub(crate) fn hoy_texto() -> String {
    if let Some(fijo) = Sistema.var("RELAY_AHORA").filter(|s| !s.trim().is_empty()) {
        return fijo.trim().to_string();
    }
    let iso = Sistema.ahora().as_str().to_string();
    iso.get(..16)
        .map_or(iso.clone(), |m| format!("{} +0000", m.replace('T', " ")))
}

pub(crate) fn parse_fecha_minutos(texto: &str) -> Option<f64> {
    // `AAAA-MM-DD HH:MM +ZZZZ` → epoch seconds, best effort (UTC base).
    let t = texto.trim();
    if t.len() < 16 {
        return None;
    }
    let (fecha, resto) = (t.get(..10)?, t.get(11..)?);
    let (y, m, d) = (
        fecha.get(..4)?.parse::<i64>().ok()?,
        fecha.get(5..7)?.parse::<i64>().ok()?,
        fecha.get(8..10)?.parse::<i64>().ok()?,
    );
    let (hh, mm) = (
        resto.get(..2)?.parse::<i64>().ok()?,
        resto.get(3..5)?.parse::<i64>().ok()?,
    );
    let dias = dias_desde_epoch(y, m, d)?;
    let zona: i64 = resto.get(6..11).and_then(|z| z.parse().ok()).unwrap_or(0);
    let zona_s = (zona / 100) * 3600 + (zona % 100) * 60;
    Some((dias * 86400 + hh * 3600 + mm * 60 - zona_s) as f64)
}

pub(crate) fn dias_desde_epoch(y: i64, m: i64, d: i64) -> Option<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (y, m) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m - 3) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

/// Minutes since the row's Updated (or the date inside State).
pub(crate) fn edad_fila(celdas: &[String], ahora: f64) -> Option<f64> {
    let actual = celdas.get(6).map_or("", String::as_str).trim().to_string();
    let mut minutos = if !actual.is_empty() {
        parse_fecha_minutos(&actual).map(|e| (ahora - e) / 60.0)
    } else {
        None
    };
    if minutos.is_none() {
        let estado = celdas.get(3).map_or("", String::as_str);
        let fecha = estado
            .split_whitespace()
            .find(|w| w.len() >= 10 && w.as_bytes()[4] == b'-' && w.as_bytes()[7] == b'-');
        if let Some(f) = fecha {
            let base = if f.len() == 10 {
                format!("{f} 00:00 +0000")
            } else {
                f.to_string()
            };
            minutos = parse_fecha_minutos(&base).map(|e| (ahora - e) / 60.0);
        }
    }
    minutos
}

pub(crate) struct Lanz {
    pub(crate) ticket: String,
    pub(crate) pm: String,
    pub(crate) motivo: Option<String>,
    pub(crate) linea: Option<String>,
    pub(crate) files: Vec<String>,
    pub(crate) epic: String,
}

/// Same base as `launchable._base` + `_estados_pedido`: casa/memo/clock from
/// the edge, liveness resolved here through the single reader (the engine
/// never resolves the port by itself). Without `estados` the file-visible
/// subset keeps live tickets as candidates (`en_vuelo` never fires), which
/// is why the native CLI must hand them over like Python does.
pub(crate) fn gather_lanzables(gestion: &Path, args: &[String]) -> Vec<Lanz> {
    let root = gestion.join("inbox");
    let recibos = reunir::leer_recibos(&root);
    let lanzamientos = reunir::leer_lanzamientos(&root);
    let en_log: BTreeSet<String> = lanzamientos
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let hechos = vida_lecturas::procesados(&root);
    let mut estados: BTreeMap<String, String> = BTreeMap::new();
    for e in &lanzamientos {
        let Some(pid) = e.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let recibo = recibos.get(pid);
        let en_cola = vida_lecturas::en_cola(&root, Some(pid), None);
        let en_puerta = vida_lecturas::en_gate(gestion, Some(pid), None);
        let en_log_aqui = en_log.contains(pid);
        let firmado = recibo
            .and_then(|r| r.get("pr"))
            .filter(|pr| !pr.is_null())
            .is_some_and(|pr| vida_lecturas::firmado(gestion, pr));
        let o = vida::Observado {
            recibo,
            en_cola: &|| en_cola,
            lanzado: &|| en_log_aqui,
            en_gate: &|| en_puerta,
            procesado: &|s: &str| hechos.contains(s),
            firmado: &|_| firmado,
            corriendo: &|| None,
            nacio_muerta: &|| false,
        };
        let (estado, _) = vida::estado(e, &o);
        estados.insert(pid.to_string(), estado.nombre().to_string());
    }
    let casa = crate::lanzables::casa_de(args);
    let memo = crate::lanzables::memo_de(args);
    let mut carga = json!({
        "op": "plan.lanzables",
        "gestion": gestion.to_string_lossy(),
        "casa": casa.to_string_lossy(),
        "memo_dir": memo.to_string_lossy(),
        "estados": estados,
    });
    if let Some(min) = relay_engine::lanzables::minutos_de_instante(Sistema.ahora().as_str()) {
        carga["ahora_min"] = min.into();
    }
    carga["ahora_epoch"] = ahora_epoch().into();
    let Ok(valor) = relay_engine::puente::atender(&carga) else {
        return Vec::new();
    };
    valor
        .get("filas")
        .and_then(|v| v.as_array())
        .map(|fs| {
            fs.iter()
                .map(|f| Lanz {
                    ticket: f
                        .get("ticket")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    pm: f
                        .get("pm")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    motivo: f.get("motivo").and_then(|v| v.as_str()).map(str::to_string),
                    linea: f.get("linea").and_then(|v| v.as_str()).map(str::to_string),
                    files: f
                        .get("files")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    epic: f
                        .get("epic")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) struct Abierta {
    pub(crate) pid: String,
    pub(crate) status: String,
    pub(crate) ticket: String,
    pub(crate) linea: String,
}

pub(crate) fn abiertas_de(root: &Path) -> Vec<(Abierta, String)> {
    // (row, pm): `plan.entregas_abiertas` answers in-process.
    let carga = json!({"op": "plan.entregas_abiertas", "root": root.to_string_lossy()});
    let Ok(respuesta) = relay_engine::puente::atender(&carga) else {
        return Vec::new();
    };
    respuesta
        .get("abiertas")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|e| {
                    let (pid, datos, pm, ticket) = match e {
                        Value::Array(a) => (
                            a.first()?.as_str().unwrap_or("").to_string(),
                            a.get(2)?.clone(),
                            a.get(3)?.as_str().unwrap_or("").to_string(),
                            a.get(4)?.as_str().unwrap_or("").to_string(),
                        ),
                        Value::Object(m) => (
                            m.get("id")?.as_str().unwrap_or("").to_string(),
                            m.get("datos")?.clone(),
                            m.get("pm")?.as_str().unwrap_or("").to_string(),
                            m.get("ticket")?.as_str().unwrap_or("").to_string(),
                        ),
                        _ => return None,
                    };
                    Some((
                        Abierta {
                            pid,
                            status: datos
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            ticket,
                            linea: datos
                                .get("linea")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                        },
                        pm,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn noleidos_de(root: &Path, buzon: &str) -> Vec<(String, String, String)> {
    let Ok(mb) = relay_notify::mailbox::Mailbox::new(root, buzon) else {
        return Vec::new();
    };
    mb.messages()
        .unwrap_or_default()
        .into_iter()
        .filter(|m| m.unread())
        .map(|m| (m.id, m.sender, m.text))
        .collect()
}

/// `orden_drop` with the native command.
pub(crate) fn orden_drop(gestion: &Path, ticket: &str) -> String {
    format!(
        "relay status marcar {} {ticket} dropped --nota <porque>",
        gestion.display()
    )
}

/// `0` always (read-only); `2` on misuse.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--payload-json") {
        return super::pendientes_puente::puente(args);
    }
    let mut proyecto: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--buzon" || a == "--gestion" {
            if args.get(i + 1).is_none() {
                return uso();
            }
            i += 2;
            continue;
        }
        if a.starts_with('-') {
            return uso();
        }
        if proyecto.is_none() {
            proyecto = Some(a.clone());
        } else {
            return uso();
        }
        i += 1;
    }
    let buzon = tomar(args, "--buzon")
        .or_else(|| {
            Sistema
                .var("AGENT_RELAY_BUZON")
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "PO".to_string());
    let gestion = gestion_de(args, proyecto.as_deref());
    let root = gestion.join("inbox");
    let hoy = hoy_texto();
    let ahora = ahora_epoch();
    print!(
        "{}",
        super::pendientes_puente::texto_pendientes(
            &root,
            &gestion,
            buzon.trim(),
            &hoy,
            ahora,
            args
        )
    );
    0
}

/// `relay estado [INBOX|GESTION|PROYECTO] [--rol R]` (ESTADO-NATIVO): the
/// pending work of one role's mailbox, as `pendientes` projects it. The
/// Python `estado` died with `scripts/observe` (PY-CUT-OBSERVE) and nothing
/// replaced it; this maps its arguments onto `pendientes`. `--rol` resolves
/// through the project's `[roles]` (`po` by default).
pub fn estado(args: &[String]) -> i32 {
    let mut ruta: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--rol" => i += 2,
            a if a.starts_with('-') => return uso_estado(),
            a if ruta.is_none() => {
                ruta = Some(a);
                i += 1;
            }
            _ => return uso_estado(),
        }
    }
    let rol = tomar(args, "--rol").unwrap_or_else(|| "po".to_string());
    let ruta = Path::new(ruta.unwrap_or("."));
    let gestion = if ruta.file_name().is_some_and(|n| n == "inbox") {
        ruta.parent().unwrap_or(ruta).to_path_buf()
    } else {
        crate::status::gestion_de(&ruta.to_string_lossy())
    };
    let roles = relay_engine::avisos_real::config_de(Path::new(".")).roles_vigentes();
    let buzon =
        relay_config::roles::buzon_de_rol(&roles, &rol).map_or_else(|| rol.clone(), str::to_string);
    run(&[
        "--gestion".to_string(),
        gestion.to_string_lossy().into_owned(),
        "--buzon".to_string(),
        buzon,
    ])
}

fn uso_estado() -> i32 {
    eprintln!("uso: relay estado [INBOX|GESTION|PROYECTO] [--rol R]");
    2
}
