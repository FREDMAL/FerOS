//! C31: `Intl` mínimo — português do Brasil e inglês (os outros idiomas caem no inglês, com a vírgula decimal de quem
//! a usa). `NumberFormat` (decimal, moeda, porcentagem, unidade, compacto), `DateTimeFormat` (estilos e campos),
//! `Collator` (acentos e maiúsculas por nível, `numeric`), `PluralRules`, `RelativeTimeFormat`, `ListFormat`, e os
//! `toLocaleString` de número, BigInt e data passam por eles. Os textos são os do ICU do Node 22.
use super::*;

// ───────────────────────── idioma ─────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Fam { En, Pt }

const KNOWN: [&str; 30] = ["en", "pt", "es", "fr", "de", "it", "nl", "ja", "zh", "ko", "ru", "pl", "tr", "sv", "da", "nb", "fi", "cs", "el", "hu", "ro", "id", "ar", "he", "hi", "th", "vi", "uk", "ca", "gl"];

fn canonical(tag: &str) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, p) in tag.split(['-', '_']).enumerate() {
        if p.is_empty() || p.len() > 8 || !p.chars().all(|c| c.is_ascii_alphanumeric()) { return None; }
        out.push(if i == 0 { p.to_ascii_lowercase() } else if p.len() == 2 { p.to_ascii_uppercase() } else if p.len() == 4 { let mut s = p.to_ascii_lowercase(); s[..1].make_ascii_uppercase(); s } else { p.to_ascii_lowercase() });
    }
    if out.is_empty() || !(2..=3).contains(&out[0].len()) || !out[0].chars().all(|c| c.is_ascii_alphabetic()) { return None; }
    Some(out.join("-"))
}
fn default_locale(rt: &mut Rt) -> String {
    let nav = rt.get(&Value::Obj(rt.global), "navigator").ok().filter(|v| !v.is_nullish());
    if let Some(n) = nav { if let Ok(Value::Str(l)) = rt.get(&n, "language") { if let Some(c) = canonical(&l) { return c; } } }
    "pt-BR".into()
}
fn locale_list(rt: &mut Rt, v: &Value) -> Res<Vec<String>> {
    let items = match v { Value::Undef => return Ok(Vec::new()), Value::Str(_) => vec![v.clone()], _ => { let o = rt.to_object(v)?; this_vec(rt, &Value::Obj(o))? } };
    let mut out = Vec::new();
    for x in items {
        let s = rt.to_str(&x)?;
        match canonical(&s) { Some(c) => { if !out.contains(&c) { out.push(c); } } None => { let e = rt.protos.range_error; return rt.throw(e, &format!("idioma inválido: {s}")); } }
    }
    Ok(out)
}
fn supported(tag: &str) -> bool { KNOWN.contains(&tag.split('-').next().unwrap_or("")) }
/// Idioma escolhido (o primeiro conhecido da lista; sem lista, o do navegador).
fn resolve(rt: &mut Rt, v: &Value) -> Res<String> {
    let l = locale_list(rt, v)?;
    Ok(match l.into_iter().find(|t| supported(t)) { Some(t) => t, None => default_locale(rt) })
}
fn fam(loc: &str) -> Fam { if loc == "pt" || loc.starts_with("pt-") { Fam::Pt } else { Fam::En } }
fn comma(loc: &str) -> bool { crate::builtins::intl_comma_decimal(loc) }

fn opt_str(rt: &mut Rt, o: &Value, k: &str) -> Res<Option<String>> {
    if o.is_nullish() { return Ok(None); }
    match rt.get(o, k)? { Value::Undef => Ok(None), v => Ok(Some(rt.to_str(&v)?.to_string())) }
}
fn opt_num(rt: &mut Rt, o: &Value, k: &str, lo: f64, hi: f64) -> Res<Option<usize>> {
    if o.is_nullish() { return Ok(None); }
    match rt.get(o, k)? {
        Value::Undef => Ok(None),
        v => { let n = rt.to_number(&v)?; if n.is_nan() || n < lo || n > hi { return rt.range_err(&format!("{k} fora do intervalo")); } Ok(Some(libm::floor(n) as usize)) }
    }
}
fn opt_bool(rt: &mut Rt, o: &Value, k: &str) -> Res<Option<bool>> {
    if o.is_nullish() { return Ok(None); }
    match rt.get(o, k)? { Value::Undef => Ok(None), v => Ok(Some(v.truthy())) }
}
fn hidden(rt: &mut Rt, this: &Value, k: &str) -> Res<Value> {
    let Value::Obj(o) = this else { return rt.type_err("objeto Intl inválido") };
    match rt.obj(*o).props.get(k) { Some(Slot { val: PVal::Data(v), .. }) => Ok(v.clone()), _ => rt.type_err("objeto Intl inválido para este método") }
}
fn store(rt: &mut Rt, this: &Value, k: &str, v: Value) { if let Value::Obj(o) = this { rt.define(*o, k, v, false); } }
fn sget(rt: &mut Rt, this: &Value, k: &str) -> String { match hidden(rt, this, k) { Ok(Value::Str(s)) => s.to_string(), _ => String::new() } }
fn nget(rt: &mut Rt, this: &Value, k: &str) -> Option<usize> { match hidden(rt, this, k) { Ok(Value::Num(n)) => Some(n as usize), _ => None } }

// ───────────────────────── números ─────────────────────────

/// Dígitos decimais de |x| (o texto mais curto que volta ao mesmo número) e a posição do ponto.
fn decimal_digits(x: f64) -> (Vec<u8>, i32) {
    if x == 0.0 { return (vec![0], 1); }
    let s = format!("{:e}", x.abs());
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let digits: Vec<u8> = m.bytes().filter(|b| b.is_ascii_digit()).map(|b| b - b'0').collect();
    (digits, e.parse::<i32>().unwrap_or(0) + 1)
}
/// Arredonda (meio para cima, como o `halfExpand`) para `keep` dígitos.
fn round_digits(mut d: Vec<u8>, mut point: i32, keep: i32) -> (Vec<u8>, i32) {
    if keep < 0 { return (vec![0], 1); }
    let keep = keep as usize;
    if d.len() <= keep { return (d, point); }
    let up = d[keep] >= 5;
    d.truncate(keep);
    if up {
        let mut i = keep;
        loop {
            if i == 0 { d.insert(0, 1); point += 1; break; }
            i -= 1;
            if d[i] == 9 { d[i] = 0; } else { d[i] += 1; break; }
        }
    }
    if d.is_empty() { d.push(0); point = 1; }
    (d, point)
}

#[derive(Clone)]
struct NumOpts { style: String, currency: String, cur_display: String, unit: String, unit_display: String, min_int: usize, min_frac: usize, max_frac: usize, min_sig: Option<usize>, max_sig: Option<usize>, grouping: bool, compact: Option<bool>, sign: String }

fn currency_info(code: &str, f: Fam) -> (&'static str, usize) {
    match (code, f) {
        ("USD", Fam::En) => ("$", 2), ("USD", Fam::Pt) => ("US$", 2), ("BRL", _) => ("R$", 2), ("EUR", _) => ("€", 2), ("GBP", _) => ("£", 2),
        ("JPY", Fam::En) => ("¥", 0), ("JPY", Fam::Pt) => ("JP¥", 0), ("CAD", Fam::En) => ("CA$", 2), ("CAD", Fam::Pt) => ("CA$", 2),
        ("AUD", Fam::En) => ("A$", 2), ("AUD", Fam::Pt) => ("AU$", 2), ("CNY", _) => ("CN¥", 2), ("INR", _) => ("₹", 2), ("KRW", _) => ("₩", 0),
        ("MXN", Fam::En) => ("MX$", 2), ("MXN", Fam::Pt) => ("MX$", 2), ("CHF", _) => ("", 2), ("ARS", _) => ("", 2), ("CLP", _) => ("", 0),
        _ => ("", 2),
    }
}
fn unit_text(unit: &str, f: Fam, display: &str) -> (String, bool) {
    // (texto, colado ao número)
    let long = display == "long";
    let s = match unit {
        "kilometer-per-hour" => "km/h", "kilometer" => "km", "meter" => "m", "centimeter" => "cm", "millimeter" => "mm", "kilogram" => "kg", "gram" => "g",
        "liter" => if f == Fam::Pt { "l" } else { "L" }, "milliliter" => "ml", "mile" => "mi", "mile-per-hour" => "mph", "foot" => "ft", "inch" => "in",
        "celsius" => "°C", "fahrenheit" => "°F", "percent" => "%", "byte" => "byte", "kilobyte" => "kB", "megabyte" => "MB", "gigabyte" => "GB", "terabyte" => "TB",
        "second" => if f == Fam::Pt { "s" } else { "sec" }, "minute" => "min", "hour" => if f == Fam::Pt { "h" } else { "hr" }, "day" => if f == Fam::Pt { "dia" } else { "day" },
        "millisecond" => "ms", "degree" => "deg",
        other => other,
    };
    if long { return (String::from(unit), false); }
    let glued = (s == "°C" || s == "°F") && f == Fam::En || s == "%";
    (String::from(s), glued)
}

/// Partes (tipo, texto) de um número formatado. `exact` = dígitos de um BigInt (sem arredondar).
fn format_parts(x: f64, exact: Option<(&str, bool)>, o: &NumOpts, loc: &str) -> Vec<(&'static str, String)> {
    let f = fam(loc);
    let (dec, grp) = if comma(loc) { (",", ".") } else { (".", ",") };
    let mut parts: Vec<(&'static str, String)> = Vec::new();
    let neg = match exact { Some((_, n)) => n, None => x < 0.0 || (x == 0.0 && x.is_sign_negative() && o.sign != "auto") };
    let special = exact.is_none() && !x.is_finite();
    let mut v = if exact.is_none() { x.abs() } else { 0.0 };
    if o.style == "percent" && exact.is_none() { v *= 100.0; }
    // compacto: 1,2 mil / 1.2K
    let mut compact_suffix: Option<String> = None;
    let mut o = o.clone();
    if let (Some(long), false) = (o.compact, special) {
        let (div, en_s, en_l, pt_s, pt_l1, pt_ln) = if v >= 1e12 { (1e12, "T", "trillion", "tri", "trilhão", "trilhões") } else if v >= 1e9 { (1e9, "B", "billion", "bi", "bilhão", "bilhões") } else if v >= 1e6 { (1e6, "M", "million", "mi", "milhão", "milhões") } else if v >= 1e3 { (1e3, "K", "thousand", "mil", "mil", "mil") } else { (1.0, "", "", "", "", "") };
        if div > 1.0 {
            v /= div;
            if o.max_sig.is_none() && o.max_frac == 3 && o.min_frac == 0 { if v < 100.0 { o.max_sig = Some(2); o.min_sig = Some(1); } else { o.max_frac = 0; } }
            let (dd, pp) = decimal_digits(v);
            let keep = match o.max_sig { Some(s) => s as i32, None => pp + o.max_frac as i32 };
            let (dd, pp) = round_digits(dd, pp, keep.max(pp.min(1)));
            let one = pp == 1 && dd.iter().skip(1).all(|&x| x == 0) && dd[0] == 1;
            compact_suffix = Some(match (f, long) { (Fam::En, false) => String::from(en_s), (Fam::En, true) => format!(" {en_l}"), (Fam::Pt, false) => format!("\u{a0}{pt_s}"), (Fam::Pt, true) => format!(" {}", if one { pt_l1 } else { pt_ln }) });
        } else if o.max_sig.is_none() && o.max_frac == 3 && o.min_frac == 0 { o.max_frac = 0; o.max_sig = Some(2).filter(|_| v < 100.0 && v.fract() != 0.0); }
    }
    // dígitos inteiros e fracionários
    let (int, frac): (String, String) = if special { (String::new(), String::new()) } else if let Some((digits, _)) = exact {
        let mut fr = String::new(); for _ in 0..o.min_frac { fr.push('0'); } (String::from(digits), fr)
    } else {
        let (d, p) = decimal_digits(v);
        let (d, p) = match o.max_sig {
            Some(s) => round_digits(d, p, s as i32),
            None => round_digits(d, p, p + o.max_frac as i32),
        };
        let mut int = String::new(); let mut fr = String::new();
        for i in 0..p.max(0) as usize { int.push((b'0' + *d.get(i).unwrap_or(&0)) as char); }
        if p <= 0 { int.push('0'); for _ in 0..(-p) { fr.push('0'); } }
        for &x in d.iter().skip(p.max(0) as usize) { fr.push((b'0' + x) as char); }
        let min_frac = match o.min_sig { Some(ms) => { let sig = int.trim_start_matches('0').len(); ms.saturating_sub(sig).max(if o.max_sig.is_some() { 0 } else { o.min_frac }) } None => o.min_frac };
        while fr.len() > min_frac && fr.ends_with('0') { fr.pop(); }
        while fr.len() < min_frac { fr.push('0'); }
        if o.max_sig.is_some() && o.min_sig.is_none() { while fr.ends_with('0') { fr.pop(); } }
        (if int.is_empty() { String::from("0") } else { int }, fr)
    };
    let int = if int.len() < o.min_int { format!("{}{int}", "0".repeat(o.min_int - int.len())) } else { int };
    let is_zero = !special && int.chars().all(|c| c == '0') && frac.chars().all(|c| c == '0') && !x.is_nan();
    // sinal
    let sign = match o.sign.as_str() {
        "never" => None,
        "always" => Some(if neg { "-" } else { "+" }),
        "exceptZero" => if is_zero || x.is_nan() { None } else { Some(if neg { "-" } else { "+" }) },
        "negative" => if neg && !is_zero { Some("-") } else { None },
        _ => if neg && !(x.is_nan()) { Some("-") } else { None },
    };
    let push_sign = |parts: &mut Vec<(&'static str, String)>| if let Some(s) = sign { parts.push((if s == "-" { "minusSign" } else { "plusSign" }, String::from(s))); };
    let cur = if o.style == "currency" { Some(if o.cur_display == "code" || o.cur_display == "name" { (o.currency.clone(), true) } else { let (sym, _) = currency_info(&o.currency, f); if sym.is_empty() { (o.currency.clone(), true) } else { (String::from(sym), f == Fam::Pt) } }) } else { None };
    push_sign(&mut parts);
    if let Some((c, spaced)) = &cur { parts.push(("currency", c.clone())); if *spaced { parts.push(("literal", String::from("\u{a0}"))); } }
    if special {
        parts.push(if x.is_nan() { ("nan", String::from("NaN")) } else { ("infinity", String::from("∞")) });
    } else {
        // agrupamento
        if o.grouping && int.len() > 3 {
            let n = int.len();
            let mut start = 0;
            let first = n % 3;
            if first > 0 { parts.push(("integer", String::from(&int[..first]))); start = first; }
            while start < n { if start > 0 { parts.push(("group", String::from(grp))); } parts.push(("integer", String::from(&int[start..start + 3]))); start += 3; }
        } else { parts.push(("integer", int)); }
        if !frac.is_empty() { parts.push(("decimal", String::from(dec))); parts.push(("fraction", frac)); }
    }
    if let Some(s) = compact_suffix { if let Some(r) = s.strip_prefix(' ') { parts.push(("literal", String::from(" "))); parts.push(("compact", String::from(r))); } else if let Some(r) = s.strip_prefix('\u{a0}') { parts.push(("literal", String::from("\u{a0}"))); parts.push(("compact", String::from(r))); } else if !s.is_empty() { parts.push(("compact", s)); } }
    if o.style == "percent" { parts.push(("percentSign", String::from("%"))); }
    if o.style == "unit" { let (u, glued) = unit_text(&o.unit, f, &o.unit_display); if !glued { parts.push(("literal", String::from(" "))); } parts.push(("unit", u)); }
    parts
}

fn read_num_opts(rt: &mut Rt, opts: &Value, loc: &str) -> Res<NumOpts> {
    let f = fam(loc);
    let style = opt_str(rt, opts, "style")?.unwrap_or_else(|| "decimal".into());
    if !matches!(style.as_str(), "decimal" | "percent" | "currency" | "unit") { return rt.range_err("style inválido"); }
    let currency = opt_str(rt, opts, "currency")?.map(|c| c.to_ascii_uppercase()).unwrap_or_default();
    if style == "currency" && currency.len() != 3 { return rt.type_err("style 'currency' precisa de currency"); }
    let unit = opt_str(rt, opts, "unit")?.unwrap_or_default();
    if style == "unit" && unit.is_empty() { return rt.type_err("style 'unit' precisa de unit"); }
    let notation = opt_str(rt, opts, "notation")?.unwrap_or_else(|| "standard".into());
    let compact = if notation == "compact" { Some(opt_str(rt, opts, "compactDisplay")?.as_deref() == Some("long")) } else { None };
    let cur_digits = if style == "currency" { currency_info(&currency, f).1 } else { 0 };
    let (dmin, dmax) = match style.as_str() { "currency" => (cur_digits, cur_digits), "percent" => (0, 0), _ => (0, 3) };
    let min_frac = opt_num(rt, opts, "minimumFractionDigits", 0.0, 100.0)?;
    let max_frac = opt_num(rt, opts, "maximumFractionDigits", 0.0, 100.0)?;
    let min_sig = opt_num(rt, opts, "minimumSignificantDigits", 1.0, 21.0)?;
    let max_sig = opt_num(rt, opts, "maximumSignificantDigits", 1.0, 21.0)?;
    let (mn, mx) = match (min_frac, max_frac) {
        (None, None) => (dmin, dmax),
        (Some(a), None) => (a, a.max(dmax)),
        (None, Some(b)) => (dmin.min(b), b),
        (Some(a), Some(b)) => { if a > b { return rt.range_err("minimumFractionDigits maior que maximumFractionDigits"); } (a, b) }
    };
    let grouping = match rt.get(opts, "useGrouping").unwrap_or(Value::Undef) { Value::Undef | Value::Null if opts.is_nullish() => true, Value::Undef => true, Value::Bool(b) => b, Value::Str(s) => &*s != "false", v => v.truthy() };
    Ok(NumOpts {
        style, currency, cur_display: opt_str(rt, opts, "currencyDisplay")?.unwrap_or_else(|| "symbol".into()), unit, unit_display: opt_str(rt, opts, "unitDisplay")?.unwrap_or_else(|| "short".into()),
        min_int: opt_num(rt, opts, "minimumIntegerDigits", 1.0, 21.0)?.unwrap_or(1), min_frac: mn, max_frac: mx,
        min_sig: if max_sig.is_some() || min_sig.is_some() { Some(min_sig.unwrap_or(1)) } else { None }, max_sig: if max_sig.is_some() || min_sig.is_some() { Some(max_sig.unwrap_or(21)) } else { None },
        grouping, compact, sign: opt_str(rt, opts, "signDisplay")?.unwrap_or_else(|| "auto".into()),
    })
}

fn nf_opts(rt: &mut Rt, this: &Value) -> Res<(NumOpts, String)> {
    let loc = sget(rt, this, "\0locale");
    let o = hidden(rt, this, "\0opts")?;
    Ok((read_num_opts(rt, &o, &loc)?, loc))
}
fn nf_value(rt: &mut Rt, v: &Value) -> Res<(f64, Option<(String, bool)>)> {
    match v {
        Value::Big(b) => Ok((b.to_f64(), Some((b.to_string_radix(10).trim_start_matches('-').to_string(), b.neg)))),
        Value::Str(s) => match crate::bigint::BigInt::from_js_str(s) { Some(b) if !s.contains('.') && !s.contains(['e', 'E']) && b.bit_len() > 53 => Ok((b.to_f64(), Some((b.to_string_radix(10).trim_start_matches('-').to_string(), b.neg)))), _ => Ok((rt.to_number(v)?, None)) },
        _ => { let n = rt.to_numeric(v)?; match n { Value::Big(_) => nf_value(rt, &n), _ => Ok((rt.to_number(&n)?, None)) } }
    }
}
fn join_parts(p: &[(&'static str, String)]) -> String { p.iter().map(|x| x.1.as_str()).collect() }
fn parts_array(rt: &mut Rt, p: Vec<(&'static str, String)>) -> Res {
    let mut items = Vec::new();
    for (t, v) in p { let o = rt.new_object()?; rt.define(o, "type", Value::str(t), true); rt.define(o, "value", Value::str(&v), true); items.push(Value::Obj(o)); }
    rt.new_array(items)
}
/// `n.toLocaleString(idioma, opções)` e afins.
pub(crate) fn format_number_value(rt: &mut Rt, v: &Value, locales: &Value, opts: &Value) -> Res<String> {
    let loc = resolve(rt, locales)?;
    let o = read_num_opts(rt, opts, &loc)?;
    let (x, exact) = nf_value(rt, v)?;
    Ok(join_parts(&format_parts(x, exact.as_ref().map(|(d, n)| (d.as_str(), *n)), &o, &loc)))
}

// ───────────────────────── datas ─────────────────────────

const MONTHS_EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTHS_PT: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
const DAYS_EN: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DAYS_PT: [&str; 7] = ["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"];

fn month_name(m: usize, f: Fam, w: &str) -> String {
    match (f, w) {
        (Fam::En, "long") => MONTHS_EN[m].into(), (Fam::En, "short") => MONTHS_EN[m][..3].into(), (Fam::En, _) => MONTHS_EN[m][..1].into(),
        (Fam::Pt, "long") => MONTHS_PT[m].into(), (Fam::Pt, "short") => format!("{}.", &MONTHS_PT[m].chars().take(3).collect::<String>()), (Fam::Pt, _) => MONTHS_PT[m].chars().take(1).collect::<String>().to_uppercase(),
    }
}
fn day_name(d: usize, f: Fam, w: &str) -> String {
    match (f, w) {
        (Fam::En, "long") => DAYS_EN[d].into(), (Fam::En, "short") => DAYS_EN[d][..3].into(), (Fam::En, _) => DAYS_EN[d][..1].into(),
        (Fam::Pt, "long") => DAYS_PT[d].into(), (Fam::Pt, "short") => format!("{}.", &DAYS_PT[d].chars().take(3).collect::<String>()), (Fam::Pt, _) => DAYS_PT[d].chars().take(1).collect::<String>().to_uppercase(),
    }
}

#[derive(Clone, Default)]
struct DtOpts { weekday: Option<String>, year: Option<String>, month: Option<String>, day: Option<String>, hour: Option<String>, minute: Option<String>, second: Option<String>, frac: Option<usize>, tzname: Option<String>, date_style: Option<String>, time_style: Option<String>, hour12: Option<bool>, tz: String, tz_min: i64 }

fn tz_offset(rt: &Rt, name: &str) -> Option<i64> {
    match name {
        "UTC" | "Etc/UTC" | "GMT" | "Etc/GMT" | "Z" => Some(0),
        "America/Sao_Paulo" | "America/Fortaleza" | "America/Recife" | "America/Bahia" | "America/Belem" | "America/Maceio" | "America/Araguaina" | "America/Argentina/Buenos_Aires" | "America/Montevideo" => Some(-180),
        "America/Manaus" | "America/Porto_Velho" | "America/Boa_Vista" | "America/Cuiaba" | "America/Campo_Grande" | "America/La_Paz" | "America/Caracas" => Some(-240),
        "America/Rio_Branco" | "America/Bogota" | "America/Lima" => Some(-300),
        "America/Noronha" => Some(-120),
        "Asia/Tokyo" => Some(540), "Asia/Kolkata" => Some(330), "Asia/Shanghai" => Some(480),
        _ => { let _ = rt; None }
    }
}
fn local_tz_name(min: i64) -> String {
    match min { 0 => "UTC".into(), -180 => "America/Sao_Paulo".into(), -240 => "America/Manaus".into(), -300 => "America/Rio_Branco".into(), -120 => "America/Noronha".into(), m => { let h = -m / 60; if m % 60 == 0 { format!("Etc/GMT{}{}", if h >= 0 { "+" } else { "-" }, h.abs()) } else { "UTC".into() } } }
}

/// Lê as opções; `defaults`: 0 = data, 1 = hora, 2 = data e hora (quando nenhum campo foi pedido).
fn read_dt_opts(rt: &mut Rt, o: &Value, defaults: u8) -> Res<DtOpts> {
    let mut d = DtOpts::default();
    let pick = |rt: &mut Rt, k: &str, allowed: &[&str]| -> Res<Option<String>> { match opt_str(rt, o, k)? { Some(v) if !allowed.contains(&v.as_str()) => { let e = rt.protos.range_error; rt.throw(e, &format!("valor inválido para {k}: {v}")) } x => Ok(x) } };
    d.weekday = pick(rt, "weekday", &["long", "short", "narrow"])?;
    d.year = pick(rt, "year", &["numeric", "2-digit"])?;
    d.month = pick(rt, "month", &["numeric", "2-digit", "long", "short", "narrow"])?;
    d.day = pick(rt, "day", &["numeric", "2-digit"])?;
    d.hour = pick(rt, "hour", &["numeric", "2-digit"])?;
    d.minute = pick(rt, "minute", &["numeric", "2-digit"])?;
    d.second = pick(rt, "second", &["numeric", "2-digit"])?;
    d.frac = opt_num(rt, o, "fractionalSecondDigits", 1.0, 3.0)?;
    d.tzname = pick(rt, "timeZoneName", &["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"])?;
    d.date_style = pick(rt, "dateStyle", &["full", "long", "medium", "short"])?;
    d.time_style = pick(rt, "timeStyle", &["full", "long", "medium", "short"])?;
    d.hour12 = opt_bool(rt, o, "hour12")?;
    if d.hour12.is_none() { if let Some(hc) = opt_str(rt, o, "hourCycle")? { d.hour12 = Some(hc == "h12" || hc == "h11"); } }
    let fields = d.weekday.is_some() || d.year.is_some() || d.month.is_some() || d.day.is_some() || d.hour.is_some() || d.minute.is_some() || d.second.is_some() || d.frac.is_some();
    if (d.date_style.is_some() || d.time_style.is_some()) && fields { return rt.type_err("dateStyle/timeStyle não combinam com campos avulsos"); }
    if !fields && d.date_style.is_none() && d.time_style.is_none() {
        if defaults != 1 { d.year = Some("numeric".into()); d.month = Some("numeric".into()); d.day = Some("numeric".into()); }
        if defaults != 0 { d.hour = Some("numeric".into()); d.minute = Some("numeric".into()); d.second = Some("numeric".into()); }
    }
    match opt_str(rt, o, "timeZone")? {
        Some(z) => match tz_offset(rt, &z) { Some(m) => { d.tz = if z == "Etc/UTC" || z == "GMT" || z == "Etc/GMT" { "UTC".into() } else { z }; d.tz_min = m; } None => { if rt.host.tz_offset_min == 0 && !z.contains('/') { let e = rt.protos.range_error; return rt.throw(e, &format!("fuso horário inválido: {z}")); } d.tz = z; d.tz_min = rt.host.tz_offset_min as i64; } },
        None => { d.tz_min = rt.host.tz_offset_min as i64; d.tz = local_tz_name(d.tz_min); }
    }
    Ok(d)
}

fn tz_label(d: &DtOpts, f: Fam, long: bool) -> String {
    if d.tz_min == 0 { return if long { if f == Fam::Pt { "Horário Universal Coordenado".into() } else { "Coordinated Universal Time".into() } } else { "UTC".into() }; }
    if f == Fam::Pt && !long { match d.tz_min { -180 => return "BRT".into(), -240 => return "AMT".into(), -300 => return "ACT".into(), -120 => return "FNT".into(), _ => {} } }
    if long && f == Fam::Pt { match d.tz_min { -180 => return "Horário Padrão de Brasília".into(), -240 => return "Horário Padrão do Amazonas".into(), _ => {} } }
    if long && f == Fam::En { match d.tz_min { -180 => return "Brasilia Standard Time".into(), -240 => return "Amazon Standard Time".into(), _ => {} } }
    let h = d.tz_min / 60; let m = (d.tz_min % 60).abs();
    if m == 0 { format!("GMT{}{}", if h >= 0 { "+" } else { "-" }, h.abs()) } else { format!("GMT{}{}:{:02}", if d.tz_min >= 0 { "+" } else { "-" }, h.abs(), m) }
}

/// Partes de uma data formatada.
fn format_date_parts(t: f64, d: &DtOpts, loc: &str) -> Vec<(&'static str, String)> {
    let f = fam(loc);
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let lit = |out: &mut Vec<(&'static str, String)>, s: &str| out.push(("literal", String::from(s)));
    let p = parts(t + d.tz_min as f64 * 60_000.0);
    let (y, mo, da, h, mi, s, ms, wd) = (p[0], p[1] as usize, p[2], p[3], p[4], p[5], p[6], p[7] as usize);
    // estilos viram campos
    let mut d = d.clone();
    let date_style = d.date_style.clone();
    if let Some(ds) = &date_style {
        match ds.as_str() {
            "full" => { d.weekday = Some("long".into()); d.month = Some("long".into()); d.day = Some("numeric".into()); d.year = Some("numeric".into()); }
            "long" => { d.month = Some("long".into()); d.day = Some("numeric".into()); d.year = Some("numeric".into()); }
            "medium" => { d.month = Some("short".into()); d.day = Some("numeric".into()); d.year = Some("numeric".into()); }
            _ => { d.month = Some("numeric".into()); d.day = Some("numeric".into()); d.year = Some(if f == Fam::En { "2-digit".into() } else { "numeric".into() }); }
        }
    }
    if let Some(ts) = &d.time_style {
        d.hour = Some("numeric".into()); d.minute = Some("2-digit".into());
        if ts != "short" { d.second = Some("2-digit".into()); }
        if ts == "full" || ts == "long" { d.tzname = Some(if ts == "full" { "long".into() } else { "short".into() }); }
    }
    let has_date = d.weekday.is_some() || d.year.is_some() || d.month.is_some() || d.day.is_some();
    let has_time = d.hour.is_some() || d.minute.is_some() || d.second.is_some();
    let yv = |w: &str| if w == "2-digit" { format!("{:02}", y.rem_euclid(100)) } else { format!("{y}") };
    if has_date {
        let textual = matches!(d.month.as_deref(), Some("long" | "short" | "narrow"));
        if let Some(w) = &d.weekday { out.push(("weekday", day_name(wd, f, w))); if d.year.is_some() || d.month.is_some() || d.day.is_some() { lit(&mut out, ", "); } }
        let pad_d = |w: &str| if w == "2-digit" || (f == Fam::Pt && !textual) { format!("{:02}", da) } else { format!("{da}") };
        let pad_m = |w: &str| if w == "2-digit" || f == Fam::Pt { format!("{:02}", mo + 1) } else { format!("{}", mo + 1) };
        if textual {
            let mw = d.month.clone().unwrap_or_default();
            match f {
                Fam::En => {
                    out.push(("month", month_name(mo, f, &mw)));
                    if let Some(w) = &d.day { lit(&mut out, " "); out.push(("day", pad_d(w))); }
                    if let Some(w) = &d.year { lit(&mut out, if d.day.is_some() { ", " } else { " " }); out.push(("year", yv(w))); }
                }
                Fam::Pt => {
                    if let Some(w) = &d.day { out.push(("day", pad_d(w))); lit(&mut out, " de "); }
                    out.push(("month", month_name(mo, f, &mw)));
                    if let Some(w) = &d.year { lit(&mut out, " de "); out.push(("year", yv(w))); }
                }
            }
        } else {
            let mut fields: Vec<(&'static str, String)> = Vec::new();
            let md = |fields: &mut Vec<(&'static str, String)>| {
                let mut v: Vec<(&'static str, String)> = Vec::new();
                if let Some(w) = &d.month { v.push(("month", pad_m(w))); }
                if let Some(w) = &d.day { v.push(("day", pad_d(w))); }
                if f == Fam::Pt { v.reverse(); }
                fields.extend(v);
            };
            md(&mut fields);
            if let Some(w) = &d.year { fields.push(("year", yv(w))); }
            for (i, x) in fields.into_iter().enumerate() { if i > 0 { lit(&mut out, "/"); } out.push(x); }
        }
    }
    if has_date && has_time {
        let at = matches!(date_style.as_deref(), Some("full" | "long")) && d.time_style.is_some();
        lit(&mut out, if at { if f == Fam::Pt { " às " } else { " at " } } else { ", " });
    }
    if has_time {
        let h12 = d.hour12.unwrap_or(f == Fam::En);
        let hv = if h12 { let x = h % 12; if x == 0 { 12 } else { x } } else { h };
        if let Some(w) = &d.hour {
            // (o ICU do pt-BR usa "H:mm" quando hour12: false vem escrito; sem ele, "HH:mm")
            let padded = w == "2-digit" || (!h12 && if f == Fam::Pt { d.hour12.is_none() } else { d.minute.is_some() });
            out.push(("hour", if padded { format!("{:02}", hv) } else { format!("{hv}") }));
        }
        if d.minute.is_some() { if d.hour.is_some() { lit(&mut out, ":"); } out.push(("minute", format!("{:02}", mi))); }
        if d.second.is_some() { if d.minute.is_some() || d.hour.is_some() { lit(&mut out, ":"); } out.push(("second", format!("{:02}", s))); }
        if let Some(n) = d.frac { lit(&mut out, if comma(loc) { "," } else { "." }); out.push(("fractionalSecond", format!("{:03}", ms)[..n].into())); }
        if h12 && d.hour.is_some() { lit(&mut out, " "); out.push(("dayPeriod", String::from(if h < 12 { "AM" } else { "PM" }))); }
    }
    if let Some(z) = &d.tzname { if !out.is_empty() { lit(&mut out, " "); } out.push(("timeZoneName", tz_label(&d, f, z == "long"))); }
    out
}

fn dtf_parts(rt: &mut Rt, this: &Value, date: &Value) -> Res<Vec<(&'static str, String)>> {
    let loc = sget(rt, this, "\0locale");
    let o = hidden(rt, this, "\0opts")?;
    let defaults = nget(rt, this, "\0defaults").unwrap_or(0) as u8;
    let d = read_dt_opts(rt, &o, defaults)?;
    let t = match date { Value::Undef => rt.host.epoch_ms as f64, Value::Obj(ob) => match rt.obj(*ob).kind { Kind::Date(t) => t, _ => rt.to_number(date)? }, v => rt.to_number(v)? };
    if t.is_nan() { return rt.range_err("data inválida"); }
    Ok(format_date_parts(t, &d, &loc))
}
/// `date.toLocaleDateString` & cia.
pub(crate) fn format_date_value(rt: &mut Rt, t: f64, locales: &Value, opts: &Value, defaults: u8) -> Res<String> {
    if t.is_nan() { return Ok("Invalid Date".into()); }
    let loc = resolve(rt, locales)?;
    let mut d = read_dt_opts(rt, opts, defaults)?;
    // toLocaleDateString só com hora pedida: a data entra assim mesmo; toLocaleTimeString idem com a hora
    if defaults == 0 && d.year.is_none() && d.month.is_none() && d.day.is_none() && d.weekday.is_none() && d.date_style.is_none() { d.year = Some("numeric".into()); d.month = Some("numeric".into()); d.day = Some("numeric".into()); }
    if defaults == 1 && d.hour.is_none() && d.minute.is_none() && d.second.is_none() && d.time_style.is_none() { d.hour = Some("numeric".into()); d.minute = Some("numeric".into()); d.second = Some("numeric".into()); }
    Ok(join_parts(&format_date_parts(t, &d, &loc)))
}

// ───────────────────────── comparação de texto ─────────────────────────

fn base_char(c: char) -> (char, u8) {
    // (letra-base minúscula, acento: 0 = nenhum)
    let (b, a) = match c {
        'á' | 'Á' => ('a', 1), 'à' | 'À' => ('a', 2), 'â' | 'Â' => ('a', 3), 'ã' | 'Ã' => ('a', 4), 'ä' | 'Ä' => ('a', 5), 'å' | 'Å' => ('a', 6),
        'é' | 'É' => ('e', 1), 'è' | 'È' => ('e', 2), 'ê' | 'Ê' => ('e', 3), 'ë' | 'Ë' => ('e', 5),
        'í' | 'Í' => ('i', 1), 'ì' | 'Ì' => ('i', 2), 'î' | 'Î' => ('i', 3), 'ï' | 'Ï' => ('i', 5),
        'ó' | 'Ó' => ('o', 1), 'ò' | 'Ò' => ('o', 2), 'ô' | 'Ô' => ('o', 3), 'õ' | 'Õ' => ('o', 4), 'ö' | 'Ö' => ('o', 5),
        'ú' | 'Ú' => ('u', 1), 'ù' | 'Ù' => ('u', 2), 'û' | 'Û' => ('u', 3), 'ü' | 'Ü' => ('u', 5),
        'ç' | 'Ç' => ('c', 7), 'ñ' | 'Ñ' => ('n', 4), 'ý' | 'Ý' | 'ÿ' => ('y', 1),
        _ => (c.to_lowercase().next().unwrap_or(c), 0),
    };
    (b, a)
}
/// Classe de ordenação (espaço e pontuação < símbolos < dígitos < letras), como o ICU.
fn class_of(c: char) -> u8 { if c.is_whitespace() { 0 } else if c.is_ascii_punctuation() { 1 } else if c.is_numeric() { 2 } else if c.is_alphabetic() { 3 } else { 1 } }

pub(crate) fn collate(a: &str, b: &str, sensitivity: &str, numeric: bool) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    let ca: Vec<char> = a.chars().collect();
    let cb: Vec<char> = b.chars().collect();
    // nível 1: letras-base (com números inteiros, em `numeric`)
    let key1 = |cs: &[char]| -> Vec<(u8, u64, char)> {
        let mut v = Vec::new();
        let mut i = 0;
        while i < cs.len() {
            let c = cs[i];
            if numeric && c.is_ascii_digit() {
                let mut n: u64 = 0;
                while i < cs.len() && cs[i].is_ascii_digit() { n = n.saturating_mul(10).saturating_add(cs[i] as u64 - '0' as u64); i += 1; }
                v.push((2, n, '0'));
                continue;
            }
            let (bc, _) = base_char(c);
            v.push((class_of(c), 0, bc));
            i += 1;
        }
        v
    };
    let o = key1(&ca).cmp(&key1(&cb));
    if o != Ordering::Equal || sensitivity == "base" { return o; }
    if sensitivity != "case" {
        let ka: Vec<u8> = ca.iter().map(|c| base_char(*c).1).collect();
        let kb: Vec<u8> = cb.iter().map(|c| base_char(*c).1).collect();
        let o = ka.cmp(&kb);
        if o != Ordering::Equal || sensitivity == "accent" { return o; }
    }
    // nível 3: minúscula antes de maiúscula
    let kc = |cs: &[char]| -> Vec<u8> { cs.iter().map(|c| c.is_uppercase() as u8).collect() };
    let o = kc(&ca).cmp(&kc(&cb));
    if o != Ordering::Equal { return o; }
    if sensitivity == "variant" { return a.cmp(b); }
    Ordering::Equal
}

// ───────────────────────── plural, tempo relativo e listas ─────────────────────────

fn plural(n: f64, f: Fam, ordinal: bool) -> &'static str {
    let a = n.abs();
    if ordinal {
        if f == Fam::Pt || a.fract() != 0.0 { return "other"; }
        let i = a as u64;
        return match (i % 10, i % 100) { (1, x) if x != 11 => "one", (2, x) if x != 12 => "two", (3, x) if x != 13 => "few", _ => "other" };
    }
    match f { Fam::En => if a == 1.0 { "one" } else { "other" }, Fam::Pt => if libm::trunc(a) <= 1.0 { "one" } else { "other" } }
}

fn rtf_unit(u: &str) -> Option<&'static str> {
    Some(match u.trim_end_matches('s') { "second" => "second", "minute" => "minute", "hour" => "hour", "day" => "day", "week" => "week", "month" => "month", "quarter" => "quarter", "year" => "year", _ => return None })
}
fn rtf_format(v: f64, unit: &str, f: Fam, auto: bool, loc: &str) -> String {
    if auto && v.fract() == 0.0 {
        let k = v as i64;
        let special: Option<&str> = match (f, unit, k) {
            (Fam::En, "day", -1) => Some("yesterday"), (Fam::En, "day", 0) => Some("today"), (Fam::En, "day", 1) => Some("tomorrow"),
            (Fam::Pt, "day", -2) => Some("anteontem"), (Fam::Pt, "day", -1) => Some("ontem"), (Fam::Pt, "day", 0) => Some("hoje"), (Fam::Pt, "day", 1) => Some("amanhã"), (Fam::Pt, "day", 2) => Some("depois de amanhã"),
            (Fam::En, "second", 0) => Some("now"), (Fam::Pt, "second", 0) => Some("agora"),
            (Fam::En, "minute", 0) => Some("this minute"), (Fam::Pt, "minute", 0) => Some("este minuto"),
            (Fam::En, "hour", 0) => Some("this hour"), (Fam::Pt, "hour", 0) => Some("esta hora"),
            (Fam::En, u, -1) if u != "second" && u != "minute" && u != "hour" => None.or(Some(match u { "week" => "last week", "month" => "last month", "quarter" => "last quarter", _ => "last year" })),
            (Fam::En, u, 0) if u != "second" => Some(match u { "week" => "this week", "month" => "this month", "quarter" => "this quarter", _ => "this year" }),
            (Fam::En, u, 1) if u != "second" && u != "minute" && u != "hour" => Some(match u { "week" => "next week", "month" => "next month", "quarter" => "next quarter", _ => "next year" }),
            (Fam::Pt, "week", -1) => Some("semana passada"), (Fam::Pt, "week", 0) => Some("esta semana"), (Fam::Pt, "week", 1) => Some("próxima semana"),
            (Fam::Pt, "month", -1) => Some("mês passado"), (Fam::Pt, "month", 0) => Some("este mês"), (Fam::Pt, "month", 1) => Some("próximo mês"),
            (Fam::Pt, "quarter", -1) => Some("último trimestre"), (Fam::Pt, "quarter", 0) => Some("este trimestre"), (Fam::Pt, "quarter", 1) => Some("próximo trimestre"),
            (Fam::Pt, "year", -1) => Some("ano passado"), (Fam::Pt, "year", 0) => Some("este ano"), (Fam::Pt, "year", 1) => Some("próximo ano"),
            _ => None,
        };
        if let Some(s) = special { return s.into(); }
    }
    let past = v < 0.0 || (v == 0.0 && v.is_sign_negative());
    let a = v.abs();
    let o = NumOpts { style: "decimal".into(), currency: String::new(), cur_display: String::new(), unit: String::new(), unit_display: String::new(), min_int: 1, min_frac: 0, max_frac: 3, min_sig: None, max_sig: None, grouping: true, compact: None, sign: "never".into() };
    let n = join_parts(&format_parts(a, None, &o, loc));
    let one = plural(a, f, false) == "one";
    match f {
        Fam::En => { let u = if one { String::from(unit) } else { format!("{unit}s") }; if past { format!("{n} {u} ago") } else { format!("in {n} {u}") } }
        Fam::Pt => {
            let (s1, sn) = match unit { "second" => ("segundo", "segundos"), "minute" => ("minuto", "minutos"), "hour" => ("hora", "horas"), "day" => ("dia", "dias"), "week" => ("semana", "semanas"), "month" => ("mês", "meses"), "quarter" => ("trimestre", "trimestres"), _ => ("ano", "anos") };
            let u = if one { s1 } else { sn };
            if past { format!("há {n} {u}") } else { format!("em {n} {u}") }
        }
    }
}

fn list_format(items: &[String], f: Fam, kind: &str) -> String {
    let word = match (f, kind) { (Fam::En, "disjunction") => Some("or"), (Fam::En, "unit") => None, (Fam::En, _) => Some("and"), (Fam::Pt, "disjunction") => Some("ou"), (Fam::Pt, _) => Some("e") };
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => match word { Some(w) => format!("{} {w} {}", items[0], items[1]), None => format!("{}, {}", items[0], items[1]) },
        n => {
            let head = items[..n - 1].join(", ");
            match (word, f) { (Some(w), Fam::En) => format!("{head}, {w} {}", items[n - 1]), (Some(w), Fam::Pt) => format!("{head} {w} {}", items[n - 1]), (None, _) => format!("{head}, {}", items[n - 1]) }
        }
    }
}

// ───────────────────────── instalação ─────────────────────────

/// Construtor de um serviço do Intl: guarda o idioma e as opções (copiadas) no objeto.
fn make(rt: &mut Rt, this: &Value, a: &[Value], name: &str) -> Res<(Value, String)> {
    let obj = match this { Value::Obj(o) if *o != rt.global && matches!(rt.obj(*o).kind, Kind::Plain) && rt.obj(*o).props.get("\0locale").is_none() => this.clone(), _ => {
        // chamado sem `new`: cria
        let c = rt.get(&Value::Obj(rt.global), "Intl")?;
        let ctor = rt.get(&c, name)?;
        let p = rt.get(&ctor, "prototype")?;
        Value::Obj(rt.new_obj_proto(p.as_obj(), Kind::Plain, "Object")?)
    } };
    let loc = resolve(rt, &arg(a, 0))?;
    let opts = match arg(a, 1) { Value::Undef => Value::Undef, v => { let src = rt.to_object(&v)?; let copy = rt.new_object()?; for k in rt.keys(src, true) { let x = rt.get(&Value::Obj(src), &k)?; rt.define(copy, &k, x, true); } Value::Obj(copy) } };
    store(rt, &obj, "\0locale", Value::str(&loc));
    store(rt, &obj, "\0opts", opts);
    Ok((obj, loc))
}
fn supported_of(rt: &mut Rt, a: &[Value]) -> Res {
    let l = locale_list(rt, &arg(a, 0))?;
    let v = l.into_iter().filter(|t| supported(t)).map(|t| Value::str(&t)).collect();
    rt.new_array(v)
}
fn define_ctor(rt: &mut Rt, intl: Oid, name: &str, f: NativeFn) -> Oid {
    let c = rt.native(name, f, 0);
    let op = rt.protos.object;
    let p = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Object" });
    rt.define(c, "prototype", Value::Obj(p), false);
    rt.define(p, "constructor", Value::Obj(c), false);
    rt.define(intl, name, Value::Obj(c), false);
    rt.method(c, "supportedLocalesOf", |rt, _, a, _| supported_of(rt, a), 1);
    let tag = rt.wk.to_string_tag.clone();
    rt.obj_mut(p).props.set(tag, PVal::Data(Value::str(&format!("Intl.{name}"))), false);
    p
}
fn res_obj(rt: &mut Rt, pairs: Vec<(&str, Value)>) -> Res {
    let o = rt.new_object()?;
    for (k, v) in pairs { if !matches!(v, Value::Undef) { rt.define(o, k, v, true); } }
    Ok(Value::Obj(o))
}

pub(super) fn install(rt: &mut Rt) {
    let op = rt.protos.object;
    let intl = rt.alloc(Obj { proto: op, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Object" });
    let g = rt.global;
    rt.define(g, "Intl", Value::Obj(intl), false);
    let tag = rt.wk.to_string_tag.clone();
    rt.obj_mut(intl).props.set(tag, PVal::Data(Value::str("Intl")), false);
    rt.method(intl, "getCanonicalLocales", |rt, _, a, _| { let l = locale_list(rt, &arg(a, 0))?; let v = l.into_iter().map(|t| Value::str(&t)).collect(); rt.new_array(v) }, 1);
    rt.method(intl, "supportedValuesOf", |rt, _, a, _| { let k = s_arg(rt, a, 0)?; let v: Vec<Value> = match &*k { "currency" => ["BRL", "EUR", "GBP", "JPY", "USD"].iter().map(|s| Value::str(s)).collect(), "timeZone" => ["America/Manaus", "America/Sao_Paulo", "UTC"].iter().map(|s| Value::str(s)).collect(), _ => Vec::new() }; rt.new_array(v) }, 1);

    // NumberFormat
    let nfp = define_ctor(rt, intl, "NumberFormat", |rt, this, a, _| {
        let (obj, loc) = make(rt, &this, a, "NumberFormat")?;
        let o = hidden(rt, &obj, "\0opts")?;
        read_num_opts(rt, &o, &loc)?; // valida já no construtor
        Ok(obj)
    });
    rt.getter(nfp, "format", |rt, this, _, _| {
        let (o, loc) = nf_opts(rt, &this)?;
        let _ = (o, loc);
        // `format` vem ligado ao objeto (dá para passar `nf.format` a um `map`)
        let f = rt.native_data("format", |rt, _, a, d| {
            let (o, loc) = nf_opts(rt, d)?;
            let (x, exact) = nf_value(rt, &arg(a, 0))?;
            Ok(Value::str(&join_parts(&format_parts(x, exact.as_ref().map(|(s, n)| (s.as_str(), *n)), &o, &loc))))
        }, this.clone())?;
        Ok(f)
    });
    rt.method(nfp, "formatToParts", |rt, this, a, _| { let (o, loc) = nf_opts(rt, &this)?; let (x, exact) = nf_value(rt, &arg(a, 0))?; let p = format_parts(x, exact.as_ref().map(|(s, n)| (s.as_str(), *n)), &o, &loc); parts_array(rt, p) }, 1);
    rt.method(nfp, "formatRange", |rt, this, a, _| { let (o, loc) = nf_opts(rt, &this)?; let (x, _) = nf_value(rt, &arg(a, 0))?; let (y, _) = nf_value(rt, &arg(a, 1))?; let s = format!("{}–{}", join_parts(&format_parts(x, None, &o, &loc)), join_parts(&format_parts(y, None, &o, &loc))); Ok(Value::str(&s)) }, 2);
    rt.method(nfp, "resolvedOptions", |rt, this, _, _| {
        let (o, loc) = nf_opts(rt, &this)?;
        let cur = o.style == "currency";
        res_obj(rt, vec![("locale", Value::str(&loc)), ("numberingSystem", Value::str("latn")), ("style", Value::str(&o.style)),
            ("currency", if cur { Value::str(&o.currency) } else { Value::Undef }), ("currencyDisplay", if cur { Value::str(&o.cur_display) } else { Value::Undef }), ("currencySign", if cur { Value::str("standard") } else { Value::Undef }),
            ("unit", if o.style == "unit" { Value::str(&o.unit) } else { Value::Undef }), ("unitDisplay", if o.style == "unit" { Value::str(&o.unit_display) } else { Value::Undef }),
            ("minimumIntegerDigits", Value::Num(o.min_int as f64)),
            ("minimumFractionDigits", if o.max_sig.is_none() { Value::Num(o.min_frac as f64) } else { Value::Undef }), ("maximumFractionDigits", if o.max_sig.is_none() { Value::Num(o.max_frac as f64) } else { Value::Undef }),
            ("minimumSignificantDigits", o.min_sig.map(|x| Value::Num(x as f64)).unwrap_or(Value::Undef)), ("maximumSignificantDigits", o.max_sig.map(|x| Value::Num(x as f64)).unwrap_or(Value::Undef)),
            ("useGrouping", if o.grouping { Value::str("auto") } else { Value::Bool(false) }), ("notation", Value::str(if o.compact.is_some() { "compact" } else { "standard" })),
            ("compactDisplay", match o.compact { Some(true) => Value::str("long"), Some(false) => Value::str("short"), None => Value::Undef }),
            ("signDisplay", Value::str(&o.sign)), ("roundingIncrement", Value::Num(1.0)), ("roundingMode", Value::str("halfExpand")), ("roundingPriority", Value::str("auto")), ("trailingZeroDisplay", Value::str("auto"))])
    }, 0);

    // DateTimeFormat
    let dfp = define_ctor(rt, intl, "DateTimeFormat", |rt, this, a, _| {
        let (obj, _) = make(rt, &this, a, "DateTimeFormat")?;
        let o = hidden(rt, &obj, "\0opts")?;
        read_dt_opts(rt, &o, 0)?;
        Ok(obj)
    });
    rt.getter(dfp, "format", |rt, this, _, _| {
        hidden(rt, &this, "\0locale")?;
        rt.native_data("format", |rt, _, a, d| { let p = dtf_parts(rt, d, &arg(a, 0))?; Ok(Value::str(&join_parts(&p))) }, this.clone())
    });
    rt.method(dfp, "formatToParts", |rt, this, a, _| { let p = dtf_parts(rt, &this, &arg(a, 0))?; parts_array(rt, p) }, 1);
    rt.method(dfp, "formatRange", |rt, this, a, _| { let x = dtf_parts(rt, &this, &arg(a, 0))?; let y = dtf_parts(rt, &this, &arg(a, 1))?; let (x, y) = (join_parts(&x), join_parts(&y)); Ok(Value::str(&if x == y { x } else { format!("{x} – {y}") })) }, 2);
    rt.method(dfp, "resolvedOptions", |rt, this, _, _| {
        let loc = sget(rt, &this, "\0locale");
        let o = hidden(rt, &this, "\0opts")?;
        let d = read_dt_opts(rt, &o, 0)?;
        let f = fam(&loc);
        let has_hour = d.hour.is_some() || d.time_style.is_some();
        let h12 = d.hour12.unwrap_or(f == Fam::En);
        let s = |x: &Option<String>| x.as_ref().map(|v| Value::str(v)).unwrap_or(Value::Undef);
        // o pt-BR escreve dia e mês numéricos com dois dígitos
        let textual = matches!(d.month.as_deref(), Some("long" | "short" | "narrow"));
        let mut d = d.clone();
        if f == Fam::Pt && !textual { if d.month.as_deref() == Some("numeric") { d.month = Some("2-digit".into()); } if d.day.as_deref() == Some("numeric") { d.day = Some("2-digit".into()); } }
        res_obj(rt, vec![("locale", Value::str(&loc)), ("calendar", Value::str("gregory")), ("numberingSystem", Value::str("latn")), ("timeZone", Value::str(&d.tz)),
            ("hourCycle", if has_hour { Value::str(if h12 { "h12" } else { "h23" }) } else { Value::Undef }), ("hour12", if has_hour { Value::Bool(h12) } else { Value::Undef }),
            ("weekday", s(&d.weekday)), ("year", s(&d.year)), ("month", s(&d.month)), ("day", s(&d.day)), ("hour", s(&d.hour)), ("minute", s(&d.minute)), ("second", s(&d.second)),
            ("timeZoneName", s(&d.tzname)), ("dateStyle", s(&d.date_style)), ("timeStyle", s(&d.time_style))])
    }, 0);

    // Collator
    let cop = define_ctor(rt, intl, "Collator", |rt, this, a, _| { let (obj, _) = make(rt, &this, a, "Collator")?; Ok(obj) });
    fn coll_opts(rt: &mut Rt, this: &Value) -> Res<(String, bool)> {
        let o = hidden(rt, this, "\0opts")?;
        let s = opt_str(rt, &o, "sensitivity")?.unwrap_or_else(|| "variant".into());
        let n = opt_bool(rt, &o, "numeric")?.unwrap_or(false);
        Ok((s, n))
    }
    rt.getter(cop, "compare", |rt, this, _, _| {
        hidden(rt, &this, "\0locale")?;
        rt.native_data("compare", |rt, _, a, d| {
            let (s, n) = coll_opts(rt, d)?;
            let (x, y) = (rt.to_str(&arg(a, 0))?, rt.to_str(&arg(a, 1))?);
            Ok(Value::Num(match collate(&x, &y, &s, n) { core::cmp::Ordering::Less => -1.0, core::cmp::Ordering::Equal => 0.0, _ => 1.0 }))
        }, this.clone())
    });
    rt.method(cop, "resolvedOptions", |rt, this, _, _| { let loc = sget(rt, &this, "\0locale"); let (s, n) = coll_opts(rt, &this)?; res_obj(rt, vec![("locale", Value::str(&loc)), ("usage", Value::str("sort")), ("sensitivity", Value::str(&s)), ("ignorePunctuation", Value::Bool(false)), ("collation", Value::str("default")), ("numeric", Value::Bool(n)), ("caseFirst", Value::str("false"))]) }, 0);

    // PluralRules
    let prp = define_ctor(rt, intl, "PluralRules", |rt, this, a, _| { let (obj, _) = make(rt, &this, a, "PluralRules")?; Ok(obj) });
    rt.method(prp, "select", |rt, this, a, _| {
        let loc = sget(rt, &this, "\0locale");
        let o = hidden(rt, &this, "\0opts")?;
        let ord = opt_str(rt, &o, "type")?.as_deref() == Some("ordinal");
        let n = rt.to_number(&arg(a, 0))?;
        Ok(Value::str(plural(n, fam(&loc), ord)))
    }, 1);
    rt.method(prp, "resolvedOptions", |rt, this, _, _| {
        let loc = sget(rt, &this, "\0locale");
        let o = hidden(rt, &this, "\0opts")?;
        let ord = opt_str(rt, &o, "type")?.as_deref() == Some("ordinal");
        let cats: Vec<Value> = match (fam(&loc), ord) { (Fam::En, true) => vec!["few", "one", "two", "other"], (Fam::Pt, true) => vec!["other"], _ => vec!["one", "other"] }.into_iter().map(Value::str).collect();
        let cats = rt.new_array(cats)?;
        res_obj(rt, vec![("locale", Value::str(&loc)), ("type", Value::str(if ord { "ordinal" } else { "cardinal" })), ("minimumIntegerDigits", Value::Num(1.0)), ("minimumFractionDigits", Value::Num(0.0)), ("maximumFractionDigits", Value::Num(3.0)), ("pluralCategories", cats)])
    }, 0);

    // RelativeTimeFormat
    let rtp = define_ctor(rt, intl, "RelativeTimeFormat", |rt, this, a, _| { let (obj, _) = make(rt, &this, a, "RelativeTimeFormat")?; Ok(obj) });
    rt.method(rtp, "format", |rt, this, a, _| {
        let loc = sget(rt, &this, "\0locale");
        let o = hidden(rt, &this, "\0opts")?;
        let auto = opt_str(rt, &o, "numeric")?.as_deref() == Some("auto");
        let v = rt.to_number(&arg(a, 0))?;
        if !v.is_finite() { return rt.range_err("valor inválido para RelativeTimeFormat"); }
        let u = rt.to_str(&arg(a, 1))?;
        let Some(unit) = rtf_unit(&u) else { return rt.range_err(&format!("unidade inválida: {u}")) };
        Ok(Value::str(&rtf_format(v, unit, fam(&loc), auto, &loc)))
    }, 2);
    rt.method(rtp, "resolvedOptions", |rt, this, _, _| { let loc = sget(rt, &this, "\0locale"); let o = hidden(rt, &this, "\0opts")?; let n = opt_str(rt, &o, "numeric")?.unwrap_or_else(|| "always".into()); let st = opt_str(rt, &o, "style")?.unwrap_or_else(|| "long".into()); res_obj(rt, vec![("locale", Value::str(&loc)), ("style", Value::str(&st)), ("numeric", Value::str(&n)), ("numberingSystem", Value::str("latn"))]) }, 0);

    // ListFormat
    let lfp = define_ctor(rt, intl, "ListFormat", |rt, this, a, _| { let (obj, _) = make(rt, &this, a, "ListFormat")?; Ok(obj) });
    rt.method(lfp, "format", |rt, this, a, _| {
        let loc = sget(rt, &this, "\0locale");
        let o = hidden(rt, &this, "\0opts")?;
        let kind = opt_str(rt, &o, "type")?.unwrap_or_else(|| "conjunction".into());
        let items = rt.iterate(&arg(a, 0))?;
        let mut v = Vec::new();
        for x in items { match x { Value::Str(s) => v.push(s.to_string()), _ => return rt.type_err("ListFormat só aceita textos") } }
        Ok(Value::str(&list_format(&v, fam(&loc), &kind)))
    }, 1);

    // os toLocaleString da biblioteca passam pelo Intl
    if let Some(np) = rt.protos.number {
        rt.method(np, "toLocaleString", |rt, this, a, _| {
            let n = match &this { Value::Num(n) => *n, Value::Obj(o) => match rt.obj(*o).kind { Kind::Prim(Value::Num(n)) => n, _ => return rt.type_err("não é um número") }, _ => return rt.type_err("não é um número") };
            Ok(Value::str(&format_number_value(rt, &Value::Num(n), &arg(a, 0), &arg(a, 1))?))
        }, 0);
    }
    if let Some(bp) = rt.protos.bigint {
        rt.method(bp, "toLocaleString", |rt, this, a, _| {
            let b = match &this { Value::Big(b) => b.clone(), Value::Obj(o) => match &rt.obj(*o).kind { Kind::Prim(Value::Big(b)) => b.clone(), _ => return rt.type_err("não é um BigInt") }, _ => return rt.type_err("não é um BigInt") };
            Ok(Value::str(&format_number_value(rt, &Value::Big(b), &arg(a, 0), &arg(a, 1))?))
        }, 0);
    }
    if let Some(dp) = rt.protos.date {
        fn dt(rt: &mut Rt, this: &Value, a: &[Value], d: u8) -> Res {
            let t = match this { Value::Obj(o) => match rt.obj(*o).kind { Kind::Date(t) => t, _ => return rt.type_err("não é uma Date") }, _ => return rt.type_err("não é uma Date") };
            Ok(Value::str(&format_date_value(rt, t, &arg(a, 0), &arg(a, 1), d)?))
        }
        rt.method(dp, "toLocaleDateString", |rt, this, a, _| dt(rt, &this, a, 0), 0);
        rt.method(dp, "toLocaleTimeString", |rt, this, a, _| dt(rt, &this, a, 1), 0);
        rt.method(dp, "toLocaleString", |rt, this, a, _| dt(rt, &this, a, 2), 0);
    }
    if let Some(sp) = rt.protos.string {
        rt.method(sp, "localeCompare", |rt, this, a, _| {
            let x = this_str(rt, &this)?;
            let y = s_arg(rt, a, 0)?;
            let o = arg(a, 2);
            let s = opt_str(rt, &o, "sensitivity")?.unwrap_or_else(|| "variant".into());
            let n = opt_bool(rt, &o, "numeric")?.unwrap_or(false);
            if !arg(a, 1).is_nullish() { locale_list(rt, &arg(a, 1))?; }
            Ok(Value::Num(match collate(&x, &y, &s, n) { core::cmp::Ordering::Less => -1.0, core::cmp::Ordering::Equal => 0.0, _ => 1.0 }))
        }, 1);
    }
    if let Some(ap) = rt.protos.array {
        rt.method(ap, "toLocaleString", |rt, this, a, _| {
            let v = this_vec(rt, &this)?;
            let sep = ",";
            let mut out = String::new();
            for (i, x) in v.iter().enumerate() {
                if i > 0 { out.push_str(sep); }
                if !x.is_nullish() { let f = rt.get(x, "toLocaleString")?; let r = rt.call(&f, x.clone(), a)?; out.push_str(&rt.to_str(&r)?); }
            }
            Ok(Value::str(&out))
        }, 0);
    }
}
