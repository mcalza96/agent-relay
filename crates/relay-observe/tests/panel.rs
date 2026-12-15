//! Global panel tests: the Rust text matches the captured Python.
//!
//! `fixtures/machine.json` is a frozen `PanelMaquina.refresco()` photo
//! captured from Python before the port. The `render_global` snapshots pin
//! the text at 80/120 columns in plain mode; the unit tests below pin every
//! behavior of the single remaining view.
#![forbid(unsafe_code)]

use relay_observe::panel::format::{
    celda_sesiones, datum, format_num, nivel, pct_token, short_name,
};
use relay_observe::panel::roles::block_roles;
use relay_observe::panel::views::render_global;
use relay_observe::style::{self, Mode};
use serde_json::{json, Value};
use std::path::PathBuf;

fn machine() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("machine.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("machine")).expect("machine json")
}

fn plain() -> Option<Mode> {
    Some(Mode::plain())
}

fn ascii() -> Option<Mode> {
    Some(Mode::ascii())
}

fn color() -> Option<Mode> {
    Some(Mode {
        color: true,
        unicode: true,
    })
}

// --- Parity snapshots: Rust text equals the captured Python text ---

#[test]
fn render_global_matches_python() {
    let foto = machine();
    for width in [80, 120] {
        insta::assert_snapshot!(
            format!("global_{width}"),
            render_global(&foto, width, plain(), &foto["gates"])
        );
    }
}

// --- Style ---

#[test]
fn paint_needs_a_mode_with_color() {
    assert_eq!(
        style::paint("12", Some(style::RED), false, false, None),
        "12"
    );
    assert_eq!(
        style::paint("12", Some(style::YELLOW), false, false, plain()),
        "12"
    );
    let got = style::paint("12", Some(style::YELLOW), false, false, color());
    assert_eq!(got, format!("\x1b[{}m12{}", style::YELLOW, style::RESET));
    assert_eq!(style::strip_escapes(&got), "12");
}

#[test]
fn detect_plain_without_tty_and_color_strips_clean() {
    let texto = render_global(&machine(), 80, plain(), &machine()["gates"]);
    assert!(!texto.contains('\x1b'));
    let coloreado = render_global(&machine(), 80, color(), &machine()["gates"]);
    assert_eq!(style::strip_escapes(&coloreado), texto);
}

#[test]
fn no_line_passes_the_width_at_80_120() {
    let foto = machine();
    for width in [80, 120] {
        for mode in [plain(), color()] {
            let texto = render_global(&foto, width, mode, &foto["gates"]);
            assert!(
                texto.lines().all(|l| style::visible_width(l) <= width),
                "{width}"
            );
        }
    }
}

#[test]
fn marks_and_bars_match_python() {
    assert_eq!(style::mark(Some("regular"), plain()), "▲");
    assert_eq!(style::mark(Some("malo"), ascii()), "X");
    assert_eq!(style::mark(None, plain()), "");
    assert_eq!(
        style::bar(Some(8.0), Some(8.0), None, plain(), 8),
        "████████"
    );
    assert_eq!(
        style::bar(Some(4.0), Some(8.0), None, ascii(), 8),
        "####...."
    );
    assert_eq!(style::bar(None, Some(8.0), None, plain(), 8), "");
}

#[test]
fn table_drops_low_priority_columns_first() {
    use relay_observe::style::{table, Column};
    let cols = [
        Column {
            key: "a",
            width: 4,
            right: false,
        },
        Column {
            key: "b",
            width: 4,
            right: true,
        },
        Column {
            key: "c",
            width: 4,
            right: true,
        },
    ];
    let fila = vec![
        ("a".to_string(), "AAA".to_string()),
        ("b".to_string(), "BBB".to_string()),
        ("c".to_string(), "CCC".to_string()),
    ];
    assert_eq!(
        table(&cols, std::slice::from_ref(&fila), 14, " ", None),
        vec!["AAA   BBB  CCC"]
    );
    assert_eq!(
        table(&cols, std::slice::from_ref(&fila), 9, " ", None),
        vec!["AAA   BBB"]
    );
    assert_eq!(table(&cols, &[fila], 4, " ", None), vec!["AAA"]);
}

// --- Global view ---

#[test]
fn machine_table_aggregates_queues_once_per_project() {
    let foto = machine();
    let texto = render_global(&foto, 80, plain(), &foto["gates"]);
    assert!(texto.contains("0/1 corriendo · 0 en cola"), "{texto}");
    assert!(texto.contains("proy-a") && texto.contains("proy-b"));
}

#[test]
fn blind_gate_queue_keeps_the_table_up() {
    let mut foto = machine();
    foto["maquina"]["gates"] = json!({"ciego": true});
    foto["gates"] = json!({"ciego": true});
    let texto = render_global(&foto, 80, plain(), &foto["gates"]);
    assert!(texto.contains("CIEGO:gates"), "{texto}");
}

#[test]
fn global_never_draws_today_lines() {
    let foto = json!({
        "maquina": Value::Null,
        "proyectos": [],
        "roles": [],
        "lineas": {"hoy": [{"pm": "PM-uno"}]},
        "gates": {},
    });
    let texto = render_global(&foto, 120, plain(), &foto["gates"]);
    assert!(!texto.contains("LÍNEAS hoy"));
    assert!(!texto.contains("PM-uno"));
}

// --- Compact roles ---

fn fila_rol(rol: &str, buzon: &str, modelo: &str, uno: u64, hoy: u64) -> Value {
    json!({
        "rol": rol, "buzon": buzon, "harness": "claude", "modelo": modelo,
        "n": 1, "1h": {"tokens": uno, "cache_pct": 90},
        "hoy": {"tokens": hoy, "cache_pct": 90}, "ciego": false,
    })
}

fn foto_roles() -> Value {
    json!({
        "t": 0.0,
        "maquina": {"cubierto": true, "carga_1m": 7.1, "carga_5m": 6.0,
                    "carga_15m": 5.0, "ncpu": 10, "mem_total_mb": 1000,
                    "mem_libre_mb": 200, "mem_recuperable_mb": 100, "top": []},
        "roles": [{
            "nombre": "proy-a",
            "filas": [
                fila_rol("po", "PO-x", "opus", 100, 200),
                fila_rol("pm", "PM-uno", "sonnet", 1000, 2000),
                fila_rol("pm", "PM-dos", "sonnet", 500, 500),
            ],
        }],
    })
}

#[test]
fn token_less_project_draws_one_line() {
    for roles in [
        json!([{"nombre": "proy-x", "filas": []}]),
        json!([{"nombre": "proy-x", "filas": [
            {"rol": "po", "buzon": null, "harness": "claude", "modelo": "claude",
             "n": 1, "1h": {"tokens": null, "cache_pct": 90},
             "hoy": {"tokens": null, "cache_pct": 90}, "ciego": true},
            {"rol": "pm", "buzon": null, "harness": "claude", "modelo": "claude",
             "n": 1, "1h": {"tokens": null, "cache_pct": 90},
             "hoy": {"tokens": null, "cache_pct": 90}, "ciego": true},
        ]}]),
    ] {
        let foto = json!({"roles": roles});
        let texto = block_roles(&foto, 120, plain()).join("\n");
        assert_eq!(texto.matches("proy-x").count(), 1, "{texto}");
        assert!(texto.contains("proy-x  no token data"), "{texto}");
        assert!(!texto.contains("PO+"), "{texto}");
    }
}

#[test]
fn project_with_data_keeps_the_full_table() {
    let foto = foto_roles();
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(texto.contains("proy-a"), "{texto}");
    assert!(texto.contains("PM+"), "{texto}");
    assert!(!texto.contains("no token data"), "{texto}");
}

#[test]
fn collapsed_roles_hide_names() {
    let foto = foto_roles();
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(texto.contains("PM+"), "{texto}");
    assert!(!texto.contains("PM-uno"), "{texto}");
}

#[test]
fn token_columns_share_the_single_formatter() {
    let foto = foto_roles();
    let texto = block_roles(&foto, 120, plain()).join("\n");
    for crudo in [100_u64, 200, 1500, 2500] {
        assert!(
            texto.contains(&format_num(&json!(crudo))),
            "missing formatted {crudo} in:\n{texto}"
        );
    }
}

#[test]
fn blind_role_rows_fold_into_their_group() {
    let foto = json!({"roles": [{"nombre": "proy-c", "filas": [
        {"rol": "po", "buzon": null, "harness": "claude", "modelo": "claude",
         "n": 1, "1h": {"tokens": null, "cache_pct": 90},
         "hoy": {"tokens": null, "cache_pct": 90}, "ciego": true},
        {"rol": "po", "buzon": null, "harness": "claude", "modelo": "claude",
         "n": 1, "1h": {"tokens": null, "cache_pct": 90},
         "hoy": {"tokens": null, "cache_pct": 90}, "ciego": true},
        {"rol": "pm", "buzon": "PM-uno", "harness": "claude", "modelo": "sonnet",
         "n": 1, "1h": {"tokens": 100, "cache_pct": 90},
         "hoy": {"tokens": 200, "cache_pct": 90}, "ciego": false},
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert_eq!(texto.matches("PO+").count(), 1, "{texto}");
    assert!(!texto.contains("no token data"), "{texto}");
}

#[test]
fn machine_table_shows_cpu_trend_memory_and_grouped_top() {
    use relay_observe::panel::machine_table::block_machine_table;
    let maquina = json!({
        "cubierto": true, "carga_1m": 7.1, "carga_5m": 6.0, "carga_15m": 5.0,
        "ncpu": 10, "mem_total_mb": 1000, "mem_libre_mb": 200,
        "mem_recuperable_mb": 100,
        "top": [
            {"nombre": "node", "cpu": 10, "rss_mb": 100, "dueno": "dev PANEL-1"},
            {"nombre": "node", "cpu": 10, "rss_mb": 100, "dueno": "dev PANEL-1"},
            {"nombre": "node", "cpu": 10, "rss_mb": 100, "dueno": "dev PANEL-1"},
            {"nombre": "node", "cpu": 10, "rss_mb": 100, "dueno": "dev PANEL-1"},
            {"nombre": "Python", "cpu": 2, "rss_mb": 20, "dueno": "gate G-461"},
        ],
    });
    let texto = block_machine_table(&maquina, 120, plain(), &json!({})).join("\n");
    assert!(texto.contains("71 %"), "{texto}");
    assert!(texto.contains("↑"), "{texto}");
    assert!(texto.contains("70 %"), "{texto}");
    assert_eq!(texto.matches("dev PANEL-1").count(), 1, "{texto}");
    assert_eq!(texto.matches("gate G-461").count(), 1, "{texto}");
    assert!(texto.contains("40%"), "{texto}");
    assert!(texto.contains("400 MB"), "{texto}");
    assert!(texto.contains("20 MB"), "{texto}");
    assert!(texto.lines().all(|l| style::visible_width(l) <= 120));
}

#[test]
fn machine_table_without_producer_is_all_blind() {
    use relay_observe::panel::machine_table::block_machine_table;
    let lineas = block_machine_table(&json!({"cubierto": false}), 80, plain(), &json!({}));
    let texto = lineas.join("\n");
    assert!(texto.contains("MAQUINA"), "{texto}");
    assert_eq!(texto.matches("CIEGO:carga").count(), 4, "{texto}");
    assert!(lineas.iter().all(|l| style::visible_width(l) <= 80));
}

#[test]
fn global_projects_table_shows_suites_and_names() {
    let foto = json!({
        "maquina": null,
        "proyectos": [{
            "nombre": "app", "gestion": "/g/app-gestion", "devs": 4,
            "suites": 3, "atascos": 1, "prs_espera": 3, "merges_hoy": 7,
            "gates": {}, "tope": 8, "vivos": [], "sesiones": {"ciego": true},
        }],
        "roles": [],
        "gates": {},
    });
    let texto = render_global(&foto, 120, plain(), &json!({}));
    let cabecera = texto
        .lines()
        .find(|l| l.contains("suites"))
        .unwrap_or("")
        .to_string();
    for col in [
        "devs",
        "suites",
        "atascos",
        "PRs en espera",
        "mergeadas hoy",
    ] {
        assert!(cabecera.contains(col), "{cabecera}");
    }
    assert!(texto.contains("app · app-gestion"), "{texto}");
}

#[test]
fn units_use_three_significant_figures() {
    assert_eq!(format_num(&json!(999)), "999");
    assert_eq!(format_num(&json!(1500)), "1,5K");
    assert_eq!(format_num(&json!(354929000)), "355M");
    assert_eq!(format_num(&json!(2.1e9)), "2,1B");
    assert_eq!(format_num(&json!(3e12)), "3T");
    assert_eq!(format_num(&json!(20056900)), "20,1M");
}

#[test]
fn numbers_and_levels() {
    assert_eq!(format_num(&json!(2)), "2");
    assert_eq!(format_num(&json!(7.6)), "7,6");
    assert_eq!(format_num(&json!(1500)), "1,5K");
    assert_eq!(nivel("carga", Some(0.5)), "bueno");
    assert_eq!(nivel("carga", Some(2.0)), "malo");
    assert_eq!(nivel("primera_pasada", Some(100.0)), "bueno");
    assert_eq!(short_name("modelo-x", 120), "modelo-x");
    assert_eq!(short_name("modelo-extra-largo", 8), "modelo-…");
}

#[test]
fn dev_cells_say_ciego_never_zero() {
    assert_eq!(datum(&json!(3), format_num, "ciego"), "3");
    assert_eq!(datum(&Value::Null, format_num, "ciego"), "ciego");
    // A missing share never renders as zero: the caller marks it blind.
    assert_eq!(pct_token(&Value::Null), "—");
    assert_eq!(datum(&Value::Null, pct_token, "ciego"), "ciego");
}

#[test]
fn session_cells() {
    assert_eq!(
        celda_sesiones(&json!({"ciego": true}), plain()),
        "CIEGO:sesiones"
    );
}

// --- Per-PR efficiency block (PANEL-EFICIENCIA-PR) ---

fn bloque_prs() -> Value {
    json!({
        "filas": [{
            "pr": 10, "ticket": "T1", "estado": "mergeada",
            "dev": {"tokens": 150.0, "cache": 10.0, "usd": 0.000205, "razon": null},
            "pm": {"tokens": null, "cache": null, "usd": null,
                   "razon": "sin dato: sin filas pm en ventana"},
            "po": {"tokens": 20.0, "cache": 5.0, "usd": 0.0000325, "razon": null},
            "usd_total": 0.0002375, "sesiones_dev": 1, "sesiones_sin_lectura": 0,
            "devoluciones": {"revision-calidad": 2},
            "lineas_netas": 120, "lanzamiento_merge_h": 5.0,
        }],
        "mediana": {"n": 1, "dev_tokens": 150.0, "pm_tokens": null,
                    "po_tokens": 20.0, "usd_total": 0.0002375, "sesiones_dev": 1,
                    "devoluciones": 2, "lineas_netas": 120.0,
                    "lanzamiento_merge_h": 5.0},
        "nota": "dev: vida de cada PR",
    })
}

#[test]
fn machine_photo_carries_the_prs_block() {
    let detalle = json!({
        "nombre": "proy-a", "gestion": "/g/a",
        "foto": {"ahora": {"carga": {}},
                "ventanas": {"1h": {"devs": {}}, "hoy": {"devs": {}}}},
        "tokens": {}, "tope": 1, "sesiones": null, "prs": 0,
        "prs_bloque": bloque_prs(),
    });
    let maquina = relay_observe::panel::summary::foto_maquina(&[detalle], &json!(1));
    assert_eq!(maquina["prs"][0]["nombre"], json!("proy-a"));
    assert_eq!(maquina["prs"][0]["bloque"]["filas"][0]["pr"], json!(10));
    assert_eq!(
        maquina["prs"][0]["bloque"]["mediana"]["dev_tokens"],
        json!(150.0)
    );
}

#[test]
fn global_draws_the_prs_block_with_honest_cells() {
    let foto = json!({
        "maquina": null, "proyectos": [], "roles": [], "gates": {},
        "prs": [{"nombre": "proy-a", "bloque": bloque_prs()}],
    });
    let texto = render_global(&foto, 120, plain(), &foto["gates"]);
    assert!(texto.contains("PRS"), "{texto}");
    assert!(texto.contains("proy-a"), "{texto}");
    assert!(texto.contains("#10"), "{texto}");
    assert!(texto.contains("T1"), "{texto}");
    assert!(texto.contains("revision-calidad=2"), "{texto}");
    assert!(texto.contains("+120"), "{texto}");
    assert!(texto.contains("mediana"), "{texto}");
    // Honest cells, never zero: the PM column says why it misses.
    assert!(texto.contains("sin dato"), "{texto}");
    assert!(!texto.contains("$0 "), "{texto}");
    assert!(texto.lines().all(|l| style::visible_width(l) <= 120));
}

// --- METRICAS-LINEA: la fila de línea del panel ---

/// La foto trae la estación de trabajo con más horas en 24 h: el panel
/// pinta exactamente una fila y respeta el ancho.
#[test]
fn linea_pinta_la_estacion_top_en_una_fila() {
    let mut foto = machine();
    foto["linea"] = json!({"estacion": "Buzón y avisos", "horas": 3.4});
    for width in [80, 120] {
        let texto = render_global(&foto, width, plain(), &foto["gates"]);
        let filas: Vec<&str> = texto.lines().filter(|l| l.contains("LINEA")).collect();
        assert_eq!(filas, ["LINEA Buzón y avisos 3.40 h (24 h)"], "{width}");
        assert!(
            texto.lines().all(|l| style::visible_width(l) <= width),
            "{width}"
        );
    }
}

/// Sin clave `linea` no hay fila (las fotos viejas no cambian); sin dato
/// dice el porqué y nada más.
#[test]
fn linea_ausente_no_pinta_y_sin_dato_lo_dice() {
    let foto = machine();
    assert!(
        !render_global(&foto, 120, plain(), &foto["gates"]).contains("LINEA"),
        "sin clave no hay fila"
    );
    let mut ciega = machine();
    ciega["linea"] = json!({"sin_dato": "sin tiempos.jsonl"});
    let texto = render_global(&ciega, 120, plain(), &ciega["gates"]);
    let filas: Vec<&str> = texto.lines().filter(|l| l.contains("LINEA")).collect();
    assert_eq!(filas, ["LINEA sin dato: sin tiempos.jsonl"]);
}
