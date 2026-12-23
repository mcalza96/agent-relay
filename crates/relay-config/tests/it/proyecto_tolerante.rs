//! CONFIG-DESFASE-BINARIO: un lector único con dos modos.
//!
//! El tolerante (`leer`, el de todos los lectores salvo `relay generar`, el
//! chequeo de config del gate y los tests de config) ignora una clave que
//! este binario no conoce —la clave nueva en `[mapa]` de un `main` recién
//! fusionado— y entrega las conocidas; el estricto (`desde_texto`) rechaza
//! esa misma clave nombrándola. Sin el aviso en stderr el tolerante pasaría
//! en silencio, así que el aviso se verifica en un proceso hijo real.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;

const CLAVE_NUEVA: &str = "campo_nuevo_binario";

const TEXTO: &str = "gate = \"true\"\n\
                     [mapa]\n\
                     consulta = \"mapa-cmd\"\n\
                     timeout_s = 9\n\
                     campo_nuevo_binario = \"del futuro\"\n";

fn proyecto_con(texto: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&dir).expect("carpeta .agent-relay");
    std::fs::write(dir.join("proyecto.toml"), texto).expect("fixture");
    tmp
}

/// Criterio 1: el lector por defecto lee en modo tolerante una clave nueva
/// en `[mapa]`, con los campos conocidos intactos.
#[test]
fn leer_tolerante_ignora_la_clave_nueva_en_mapa() {
    let tmp = proyecto_con(TEXTO);
    let resultado = relay_config::leer(tmp.path());
    assert!(
        resultado.is_ok(),
        "una clave nueva no debe tumbar al binario anterior: {resultado:?}"
    );
    let config = resultado.unwrap();
    let mapa = config.mapa.expect("[mapa] es una tabla conocida");
    assert_eq!(
        mapa.consulta.as_deref(),
        Some("mapa-cmd"),
        "el campo conocido llega intacto"
    );
    assert_eq!(mapa.timeout_s, 9, "el campo conocido llega intacto");
}

/// Only an explicit, readable `motor = true` turns the motor on; an
/// absent, `false` or unreadable config counts as off, and the motivo
/// names the file and the missing line.
#[test]
fn motor_encendido_exige_un_true_legible() {
    let encendido = proyecto_con("motor = true\ngate = \"true\"\n");
    assert!(relay_config::motor_encendido(encendido.path()));
    let sin_clave = proyecto_con("gate = \"true\"\n");
    assert!(!relay_config::motor_encendido(sin_clave.path()));
    let apagado = proyecto_con("motor = false\n");
    assert!(!relay_config::motor_encendido(apagado.path()));
    let roto = proyecto_con("motor = [\n");
    assert!(
        !relay_config::motor_encendido(roto.path()),
        "una configuración que no se puede leer cuenta como apagada"
    );
    let sin_config = tempfile::tempdir().expect("tempdir");
    assert!(!relay_config::motor_encendido(sin_config.path()));
    let motivo = relay_config::motivo_motor_apagado(sin_clave.path());
    assert!(motivo.contains("motor = true"), "{motivo}");
    assert!(
        motivo.contains(
            &sin_clave
                .path()
                .join(".agent-relay/proyecto.toml")
                .display()
                .to_string()
        ),
        "{motivo}"
    );
}

/// Criterio 2: el mismo archivo en modo estricto falla nombrando la clave.
#[test]
fn estricto_falla_nombrando_la_clave_nueva() {
    let resultado = relay_config::proyecto::desde_texto(TEXTO, Path::new("proyecto.toml"));
    assert!(
        resultado.is_err(),
        "el modo estricto debe rechazar la clave nueva"
    );
    let error = resultado.unwrap_err();
    assert!(
        error.to_string().contains(CLAVE_NUEVA),
        "el error nombra la clave: {error}"
    );
}

/// Criterio 1 (aviso): stderr nombra la clave podada y dice «binario anterior
/// a la config», una sola vez por proceso aunque se lea dos veces. Se corre
/// en un proceso hijo (este mismo test con la marca en el entorno) para
/// capturar el stderr real.
#[test]
fn el_aviso_nombra_la_clave_y_sale_una_sola_vez() {
    const MARCA: &str = "CONFIG_DESFASE_AVISO_HIJO";
    if std::env::var_os(MARCA).is_some() {
        let origen = Path::new("hijo.toml");
        for _ in 0..2 {
            let resultado = relay_config::proyecto::desde_texto_tolerante(TEXTO, origen);
            assert!(resultado.is_ok(), "el hijo lee tolerante: {resultado:?}");
        }
        return;
    }
    let exe = std::env::current_exe().expect("ejecutable del test");
    let salida = std::process::Command::new(exe)
        .args([
            "--exact",
            "proyecto_tolerante::el_aviso_nombra_la_clave_y_sale_una_sola_vez",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(MARCA, "1")
        .output()
        .expect("proceso hijo");
    let stderr = String::from_utf8_lossy(&salida.stderr);
    assert!(
        salida.status.success(),
        "el hijo pasa: stdout={} stderr={stderr}",
        String::from_utf8_lossy(&salida.stdout)
    );
    assert!(
        stderr.contains("binario anterior a la config"),
        "el aviso dice binario anterior a la config: {stderr}"
    );
    assert!(
        stderr.contains(CLAVE_NUEVA),
        "el aviso nombra la clave podada: {stderr}"
    );
    assert_eq!(
        stderr.matches("binario anterior a la config").count(),
        1,
        "una sola línea de aviso por proceso: {stderr}"
    );
}
