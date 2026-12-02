//! Entorno y reloj como traits inyectables: nada de `std::env` ni reloj real
//! fuera de este modulo. Un solo doble comun en [`testkit`].

use crate::evento::Instante;

/// Reloj monotono del motor: descuenta el reposo, lo pone quien lo inyecta.
pub trait Reloj {
    /// Momento actual en RFC 3339.
    fn ahora(&self) -> Instante;
}

/// Entorno (variables, casa, sesion): se inyecta, no se hereda.
pub trait Entorno {
    /// Una variable del entorno del lanzador.
    fn var(&self, nombre: &str) -> Option<String>;
}

/// Entorno real del proceso. El unico punto con `std::env` del workspace.
pub struct Sistema;

impl Entorno for Sistema {
    fn var(&self, nombre: &str) -> Option<String> {
        std::env::var(nombre).ok()
    }
}

impl Reloj for Sistema {
    fn ahora(&self) -> Instante {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // Dias a fecha civil (algoritmo de Hinnant): sin reloj externo.
        let dias = (secs / 86_400) as i64 + 719_468;
        let era = dias.div_euclid(146_097);
        let dia_era = dias.rem_euclid(146_097);
        let anyo_era = (dia_era - dia_era / 1_460 + dia_era / 36_524 - dia_era / 146_096) / 365;
        let dia_anyo = dia_era - (365 * anyo_era + anyo_era / 4 - anyo_era / 100);
        let mes_p = (5 * dia_anyo + 2) / 153;
        let dia = (dia_anyo - (153 * mes_p + 2) / 5 + 1) as u32;
        let mes = if mes_p < 10 { mes_p + 3 } else { mes_p - 9 } as u32;
        let anyo = (era * 400 + anyo_era + i64::from(mes <= 2)) as u32;
        let resto = (secs % 86_400) as u32;
        // Válido por construcción (ASCII de 20 caracteres con `T`): la reserva
        // solo existe porque el reloj no puede fallar (M-79, sin `expect`).
        Instante::nuevo(format!(
            "{anyo:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}Z",
            resto / 3_600,
            resto % 3_600 / 60,
            resto % 60,
        ))
        .unwrap_or_else(|_| Instante::epoca())
    }
}

/// Doble comun para tests: un solo reloj y entorno falsos en todo el crate.
pub mod testkit {
    use super::{Entorno, Reloj};
    use crate::evento::Instante;
    use std::collections::HashMap;

    /// Reloj fijo: siempre la misma hora.
    pub struct FalsoReloj(pub &'static str);

    impl Reloj for FalsoReloj {
        fn ahora(&self) -> Instante {
            // Hora fija del doble: si alguien la escribe mal, el test lo
            // ve como época en vez de tumbar el harness (M-79, sin `expect`).
            Instante::nuevo(self.0).unwrap_or_else(|_| Instante::epoca())
        }
    }

    /// Entorno de mapa en memoria.
    #[derive(Default)]
    pub struct FalsoEntorno {
        vars: HashMap<String, String>,
    }

    impl FalsoEntorno {
        /// Con una variable prepuesta.
        pub fn con(nombre: &str, valor: &str) -> Self {
            let mut vars = HashMap::new();
            vars.insert(nombre.to_string(), valor.to_string());
            Self { vars }
        }
    }

    impl Entorno for FalsoEntorno {
        fn var(&self, nombre: &str) -> Option<String> {
            self.vars.get(nombre).cloned()
        }
    }
}
