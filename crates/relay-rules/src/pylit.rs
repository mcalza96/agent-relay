//! Minimal reader of top-level Python literal assignments (RUST-66 B): names,
//! strings, dicts, tuples, lists, sets and calls; the rest is opaque. A source
//! the tokenizer flags as unparseable reads as empty (`except SyntaxError`).

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    Nombre(String),
    Cad(Option<String>),
    Punt(char),
    Otro,
    Fin,
}

fn lexer(src: &str) -> Vec<(Tok, usize)> {
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut col, mut prof) = (0usize, 0usize, 0i32);
    let mut out: Vec<(Tok, usize)> = Vec::new();
    let fin = |out: &mut Vec<(Tok, usize)>| {
        if out.last().is_some_and(|t| t.0 != Tok::Fin) {
            out.push((Tok::Fin, 0));
        }
    };
    while i < c.len() {
        let ch = c[i];
        if ch == '\n' {
            if prof <= 0 {
                fin(&mut out);
            }
            i += 1;
            col = 0;
            continue;
        }
        if ch == '\\' && c.get(i + 1) == Some(&'\n') {
            i += 2;
            col = 0;
            continue;
        }
        if ch == '#' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        let inicio = col;
        if ch.is_alphabetic() || ch == '_' {
            let j0 = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let palabra: String = c[j0..i].iter().collect();
            col += i - j0;
            let prefijo = palabra.len() <= 2
                && palabra.chars().all(|x| "rRbBuUfF".contains(x))
                && matches!(c.get(i), Some('"') | Some('\''));
            if !prefijo {
                out.push((Tok::Nombre(palabra), inicio));
                continue;
            }
            let crudo = palabra.contains(['r', 'R']);
            let es_f = palabra.contains(['f', 'F']);
            let (valor, k) = cadena(&c, i, crudo);
            col += k - i;
            i = k;
            out.push((Tok::Cad(valor.filter(|_| !es_f)), inicio));
            continue;
        }
        if ch == '"' || ch == '\'' {
            let (valor, k) = cadena(&c, i, false);
            col += k - i;
            i = k;
            out.push((Tok::Cad(valor), inicio));
            continue;
        }
        if ch.is_ascii_digit() {
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.') {
                i += 1;
                col += 1;
            }
            out.push((Tok::Otro, inicio));
            continue;
        }
        if "=!<>".contains(ch) && c.get(i + 1) == Some(&'=') {
            out.push((Tok::Otro, inicio));
            i += 2;
            col += 2;
            continue;
        }
        if "([{".contains(ch) {
            prof += 1;
        } else if ")]}".contains(ch) {
            prof -= 1;
        }
        out.push((Tok::Punt(ch), inicio));
        i += 1;
        col += 1;
    }
    fin(&mut out);
    out
}

/// Reads a literal starting at the quote `c[i]`; `(value, next index)`.
/// An unterminated literal yields `None`.
fn cadena(c: &[char], i: usize, crudo: bool) -> (Option<String>, usize) {
    let q = c[i];
    let triple = c.get(i + 1) == Some(&q) && c.get(i + 2) == Some(&q);
    let mut k = if triple { i + 3 } else { i + 1 };
    let mut v = String::new();
    while k < c.len() {
        let x = c[k];
        if x == '\\' && k + 1 < c.len() {
            let s = c[k + 1];
            if crudo {
                v.push(x);
                v.push(s);
            } else {
                match s {
                    'n' => v.push('\n'),
                    't' => v.push('\t'),
                    '\\' | '\'' | '"' => v.push(s),
                    '\n' => {}
                    _ => {
                        v.push(x);
                        v.push(s);
                    }
                }
            }
            k += 2;
            continue;
        }
        if x == q && (!triple || (c.get(k + 1) == Some(&q) && c.get(k + 2) == Some(&q))) {
            return (Some(v), k + if triple { 3 } else { 1 });
        }
        if x == '\n' && !triple {
            return (None, k);
        }
        v.push(x);
        k += 1;
    }
    (None, k)
}

#[derive(Debug, Clone)]
pub(crate) enum Expr {
    Nombre(Vec<String>),
    Cad(Option<String>),
    Llamada(Box<Expr>, Vec<Expr>, Vec<(String, Expr)>),
    Dict(Vec<(Option<Expr>, Expr)>),
    /// `(kind, elements)` with kind `(`, `[` or `{`.
    Seq(char, Vec<Expr>),
    Otro,
}

struct Lector<'a> {
    t: &'a [Tok],
    i: usize,
}

impl Lector<'_> {
    fn ver(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn es(&self, p: char) -> bool {
        self.ver() == Some(&Tok::Punt(p))
    }
    fn terminal(&self) -> bool {
        match self.ver() {
            None => true,
            Some(Tok::Punt(p)) => ",)]}:=".contains(*p),
            _ => false,
        }
    }
    fn saltar_balanceado(&mut self) {
        let mut prof = 0i32;
        while let Some(t) = self.ver() {
            match t {
                Tok::Punt(p) if "([{".contains(*p) => prof += 1,
                Tok::Punt(p) if ")]}".contains(*p) => {
                    if prof == 0 {
                        return;
                    }
                    prof -= 1;
                }
                Tok::Punt(p) if prof == 0 && ",:=".contains(*p) => return,
                _ => {}
            }
            self.i += 1;
        }
    }
    fn expr(&mut self) -> Expr {
        let e = self.primario();
        if self.terminal() {
            return e;
        }
        self.saltar_balanceado();
        Expr::Otro
    }
    fn lista(&mut self, cierre: char) -> Vec<Expr> {
        let mut v = Vec::new();
        while !self.es(cierre) && self.ver().is_some() {
            v.push(self.expr());
            if self.es(',') {
                self.i += 1;
            } else if !self.es(cierre) {
                self.saltar_balanceado();
                if !self.es(cierre) {
                    self.i += 1;
                }
            }
        }
        self.i += 1;
        v
    }
    fn primario(&mut self) -> Expr {
        match self.ver().cloned() {
            Some(Tok::Nombre(n)) => {
                self.i += 1;
                let mut partes = vec![n];
                while self.es('.') {
                    if let Some(Tok::Nombre(m)) = self.t.get(self.i + 1) {
                        partes.push(m.clone());
                        self.i += 2;
                    } else {
                        break;
                    }
                }
                let mut e = Expr::Nombre(partes);
                while self.es('(') {
                    self.i += 1;
                    let (mut args, mut kw) = (Vec::new(), Vec::new());
                    while !self.es(')') && self.ver().is_some() {
                        let clave = match (self.ver(), self.t.get(self.i + 1)) {
                            (Some(Tok::Nombre(k)), Some(Tok::Punt('='))) => Some(k.clone()),
                            _ => None,
                        };
                        if let Some(k) = clave {
                            self.i += 2;
                            kw.push((k, self.expr()));
                        } else {
                            while self.es('*') {
                                self.i += 1;
                            }
                            args.push(self.expr());
                        }
                        if self.es(',') {
                            self.i += 1;
                        } else if !self.es(')') {
                            self.saltar_balanceado();
                            if !self.es(')') {
                                self.i += 1;
                            }
                        }
                    }
                    self.i += 1;
                    e = Expr::Llamada(Box::new(e), args, kw);
                }
                e
            }
            Some(Tok::Cad(v)) => {
                let mut valor = v;
                self.i += 1;
                while let Some(Tok::Cad(w)) = self.ver().cloned() {
                    valor = match (valor, w) {
                        (Some(a), Some(b)) => Some(a + &b),
                        _ => None,
                    };
                    self.i += 1;
                }
                Expr::Cad(valor)
            }
            Some(Tok::Punt('{')) => {
                self.i += 1;
                if self.es('}') {
                    self.i += 1;
                    return Expr::Dict(Vec::new());
                }
                if self.es('*') {
                    return self.dict(Vec::new());
                }
                let primero = self.expr();
                if self.es(':') {
                    self.i += 1;
                    let v = self.expr();
                    return self.dict(vec![(Some(primero), v)]);
                }
                let mut resto = vec![primero];
                if self.es(',') {
                    self.i += 1;
                }
                resto.extend(self.lista('}'));
                Expr::Seq('{', resto)
            }
            Some(Tok::Punt(p)) if p == '(' || p == '[' => {
                self.i += 1;
                let cierre = if p == '(' { ')' } else { ']' };
                let inicio = self.i;
                let elems = self.lista(cierre);
                let con_coma = self.t[inicio..self.i.saturating_sub(1)].contains(&Tok::Punt(','));
                if p == '(' && elems.len() == 1 && !con_coma {
                    return elems.into_iter().next().unwrap_or(Expr::Otro);
                }
                Expr::Seq(p, elems)
            }
            _ => {
                self.i += 1;
                Expr::Otro
            }
        }
    }
    fn dict(&mut self, mut pares: Vec<(Option<Expr>, Expr)>) -> Expr {
        loop {
            if self.es(',') {
                self.i += 1;
            }
            if self.es('}') || self.ver().is_none() {
                self.i += 1;
                return Expr::Dict(pares);
            }
            if self.es('*') {
                while self.es('*') {
                    self.i += 1;
                }
                pares.push((None, self.expr()));
                continue;
            }
            let k = self.expr();
            if !self.es(':') {
                self.saltar_balanceado();
                continue;
            }
            self.i += 1;
            pares.push((Some(k), self.expr()));
        }
    }
}

/// Top-level `NAME = value` assignments: `(targets, value, value tokens)`.
/// AnnAssign `NAME: <annotation> = value` (`layout.MODULES`): index past `=`.
fn tras_anotacion(t: &[Tok]) -> Option<usize> {
    let mut prof = 0i32;
    for (j, x) in t.iter().enumerate().skip(2) {
        match x {
            Tok::Punt('(' | '[' | '{') => prof += 1,
            Tok::Punt(')' | ']' | '}') => prof -= 1,
            Tok::Punt('=') if prof == 0 => return Some(j + 1),
            _ => {}
        }
    }
    None
}

pub(crate) fn asignaciones(src: &str) -> Vec<(Vec<String>, Expr, Vec<Tok>)> {
    if crate::token::tokenizar(src).error_sintaxis {
        return Vec::new();
    }
    let toks = lexer(src);
    let mut out = Vec::new();
    for st in toks.split(|t| t.0 == Tok::Fin) {
        if st.first().is_none_or(|t| t.1 != 0) {
            continue;
        }
        let t: Vec<Tok> = st.iter().map(|x| x.0.clone()).collect();
        let mut i = 0;
        let mut objetivos = Vec::new();
        while let (Some(Tok::Nombre(n)), Some(Tok::Punt('='))) = (t.get(i), t.get(i + 1)) {
            objetivos.push(n.clone());
            i += 2;
        }
        if let (true, Some(Tok::Nombre(n)), Some(Tok::Punt(':'))) =
            (objetivos.is_empty(), t.first(), t.get(1))
        {
            let Some(j) = tras_anotacion(&t) else {
                continue;
            };
            objetivos.push(n.clone());
            i = j;
        }
        if objetivos.is_empty() {
            continue;
        }
        let mut l = Lector { t: &t[i..], i: 0 };
        let valor = l.expr();
        out.push((objetivos, valor, t[i..].to_vec()));
    }
    out
}

pub(crate) fn literal(e: &Expr) -> Option<String> {
    match e {
        Expr::Cad(v) => v.clone(),
        _ => None,
    }
}
