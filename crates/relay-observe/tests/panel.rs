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
    Some(Mode {
        color: false,
        unicode: true,
    })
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
