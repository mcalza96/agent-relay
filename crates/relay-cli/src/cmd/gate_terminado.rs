//! `relay gate terminado <inbox> --pr N --head SHA --verde|--rojo [--actor A]`
//! (MD-7, EVENTOS-T1c): the merge gate verdict enters as a typed event for the
//! cohort orders of the PR. Prints how many orders took it: `0` tells the
//! legacy caller to keep its own notice.

use std::path::Path;

use relay_core::evento::Evento;
use relay_core::ids::Sha;

fn uso() -> i32 {
    eprintln!("uso: relay gate terminado <inbox> --pr N --head SHA --verde|--rojo [--actor A]");
    2
}

fn valor<'a>(args: &'a [String], bandera: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == bandera)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

pub fn ejecutar(args: &[String]) -> i32 {
    let Some(raiz) = args.first().filter(|a| !a.starts_with("--")) else {
        return uso();
    };
    let verde = args.iter().any(|a| a == "--verde");
    let rojo = args.iter().any(|a| a == "--rojo");
    let pr = valor(args, "--pr").and_then(|v| v.parse::<u64>().ok());
    let head = valor(args, "--head").map(Sha::nuevo);
    let (Some(pr), Some(Ok(head))) = (pr, head) else {
        return uso();
    };
    if verde == rojo {
        return uso();
    }
    let actor = valor(args, "--actor").unwrap_or("gate-cola");
    let en = relay_gate::delivery::iso_utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    );
    let hecho = |pedido, actor, en| Evento::GateTerminado {
        pedido,
        head: head.clone(),
        verde,
        actor,
        en,
    };
    match relay_engine::cohorte_eventos::registrar(Path::new(raiz), pr, actor, &en, hecho) {
        Ok(n) => {
            println!("{n}");
            0
        }
        Err(e) => {
            eprintln!("relay gate terminado: {e}");
            1
        }
    }
}
