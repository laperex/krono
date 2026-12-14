use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::theme::hex_to_rgb;
use std::f64::consts::{E, PI};

pub fn query_calc(raw: &str, explicit_mode: bool) -> Vec<SearchItem> {
    let trimmed = raw.trim();
    let expr = trimmed
        .strip_prefix('=')
        .map(str::trim)
        .unwrap_or(trimmed);

    if expr.is_empty() {
        if explicit_mode {
            return vec![SearchItem {
                id: "calc:help".into(),
                provider_id: "calc",
                badge: "CALC",
                title: "Calculator, Unit & Color Converter".into(),
                subtitle: "Examples: (1024*1.15)  |  0xff to dec  |  10 km to mi  |  #cba6f7".into(),
                icon: IconSource::Glyph("󰃬".into()),
                copy_value: None,
                payload: String::new(),
                score: 500,
                preview: PreviewContent::Text {
                    heading: "Supported Syntax".into(),
                    body: "• Math: +, -, *, /, %, ^, sqrt(), sin(), cos(), tan(), ln(), log(), abs()\n• Percentages: 20% of 450, 100 + 15%\n• Bases: 0xff to dec, 255 to hex, 0b10101 to dec, 42 to bin\n• Units: km/mi, m/ft, kg/lb, c/f, mb/gb/gib/mib/tb/tib\n• Colors: #cba6f7, #f38ba8, rgb(203, 166, 247)".into(),
                    meta: vec![],
                },
                actions: vec![],
            }];
        }
        return Vec::new();
    }

    // 1. Color swatch detection
    if let Some(color_item) = try_color(expr) {
        return vec![color_item];
    }

    // 2. Base / Unit conversion ("X to Y" or "X in Y")
    if let Some(conv_item) = try_conversion(expr) {
        return vec![conv_item];
    }

    // 3. Percentage phrases ("20% of 500")
    if let Some(pct_item) = try_percentage_of(expr) {
        return vec![pct_item];
    }

    // 4. Math expression
    let looks_math = explicit_mode
        || trimmed.starts_with('=')
        || (expr.chars().any(|c| c.is_ascii_digit())
            && (expr.contains('+')
                || expr.contains('-')
                || expr.contains('*')
                || expr.contains('/')
                || expr.contains('^')
                || expr.contains('%')
                || expr.contains('(')
                || expr.starts_with("0x")
                || expr.starts_with("0b")));

    if looks_math {
        if let Ok(val) = eval_expr(expr) {
            let formatted = format_num(val);
            let mut meta = vec![("Expression".into(), expr.to_string())];
            if val.fract().abs() < 1e-9 && val >= 0.0 && val <= (u64::MAX as f64) {
                let iv = val as u64;
                meta.push(("Hex".into(), format!("0x{iv:X}")));
                meta.push(("Binary".into(), format!("0b{iv:b}")));
            }
            return vec![SearchItem {
                id: format!("calc:{formatted}"),
                provider_id: "calc",
                badge: "CALC",
                title: format!("= {formatted}"),
                subtitle: format!("{expr}  (Enter to copy result)"),
                icon: IconSource::Glyph("󰃬".into()),
                copy_value: Some(formatted.clone()),
                payload: formatted.clone(),
                score: 1050,
                preview: PreviewContent::Text {
                    heading: formatted,
                    body: format!("Evaluated from: {expr}"),
                    meta,
                },
                actions: vec![ActionSpec {
                    id: "copy".into(),
                    label: "Copy Result".into(),
                    shortcut: "Enter".into(),
                    closes_launcher: true,
                }],
            }];
        }
    }

    Vec::new()
}

fn try_color(expr: &str) -> Option<SearchItem> {
    let s = expr.trim();
    let (r, g, b) = if s.starts_with('#') && (s.len() == 4 || s.len() == 7) {
        let hex = s.trim_start_matches('#');
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        hex_to_rgb(s)
    } else if let Some(inner) = s.strip_prefix("rgb(").and_then(|x| x.strip_suffix(')')) {
        let parts: Vec<u8> = inner
            .split(',')
            .filter_map(|p| p.trim().parse::<u8>().ok())
            .collect();
        if parts.len() != 3 {
            return None;
        }
        (parts[0], parts[1], parts[2])
    } else {
        return None;
    };

    let hex = format!("#{r:02x}{g:02x}{b:02x}");
    let hsl = rgb_to_hsl_string(r, g, b);
    let rgb_str = format!("rgb({r}, {g}, {b})");

    Some(SearchItem {
        id: format!("color:{hex}"),
        provider_id: "calc",
        badge: "COLOR",
        title: format!("{hex}  ·  {rgb_str}"),
        subtitle: hsl.clone(),
        icon: IconSource::Glyph("󰏘".into()),
        copy_value: Some(hex.clone()),
        payload: hex.clone(),
        score: 1040,
        preview: PreviewContent::Color {
            hex,
            rgb: (r, g, b),
            hsl,
        },
        actions: vec![
            ActionSpec {
                id: "copy".into(),
                label: "Copy Hex".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy_rgb".into(),
                label: "Copy rgb(...)".into(),
                shortcut: "Alt+C".into(),
                closes_launcher: true,
            },
        ],
    })
}

fn rgb_to_hsl_string(r: u8, g: u8, b: u8) -> String {
    let rf = r as f64 / 255.0;
    let gf = g as f64 / 255.0;
    let bf = b as f64 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-9 {
        return format!("hsl(0, 0%, {:.0}%)", l * 100.0);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - rf).abs() < 1e-9 {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < 1e-9 {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h /= 6.0;
    format!("hsl({:.0}, {:.0}%, {:.0}%)", h * 360.0, s * 100.0, l * 100.0)
}

fn try_percentage_of(expr: &str) -> Option<SearchItem> {
    let low = expr.to_ascii_lowercase();
    let (left, right) = low.split_once("% of ")?;
    let pct = eval_expr(left.trim()).ok()?;
    let base = eval_expr(right.trim()).ok()?;
    let res = (pct / 100.0) * base;
    let formatted = format_num(res);
    Some(SearchItem {
        id: format!("calc:{formatted}"),
        provider_id: "calc",
        badge: "CALC",
        title: format!("= {formatted}"),
        subtitle: format!("{pct}% of {base}"),
        icon: IconSource::Glyph("󰃬".into()),
        copy_value: Some(formatted.clone()),
        payload: formatted.clone(),
        score: 1045,
        preview: PreviewContent::Text {
            heading: formatted,
            body: format!("{pct}% of {base}"),
            meta: vec![],
        },
        actions: vec![ActionSpec {
            id: "copy".into(),
            label: "Copy Result".into(),
            shortcut: "Enter".into(),
            closes_launcher: true,
        }],
    })
}

fn try_conversion(expr: &str) -> Option<SearchItem> {
    let low = expr.to_ascii_lowercase();
    let (lhs, rhs) = low.split_once(" to ").or_else(|| low.split_once(" in "))?;
    let target = rhs.trim();
    let lhs = lhs.trim();

    // Base conversion: e.g. "0xff to dec" or "255 to hex"
    if matches!(target, "hex" | "bin" | "oct" | "dec") {
        let val = eval_expr(lhs).ok()?;
        if val >= 0.0 && val <= (u64::MAX as f64) {
            let n = val.round() as u64;
            let formatted = match target {
                "hex" => format!("0x{n:X}"),
                "bin" => format!("0b{n:b}"),
                "oct" => format!("0o{n:o}"),
                _ => format!("{n}"),
            };
            return Some(SearchItem {
                id: format!("calc:{formatted}"),
                provider_id: "calc",
                badge: "CONV",
                title: format!("= {formatted}"),
                subtitle: format!("{lhs} -> {target}"),
                icon: IconSource::Glyph("󰃬".into()),
                copy_value: Some(formatted.clone()),
                payload: formatted.clone(),
                score: 1045,
                preview: PreviewContent::Text {
                    heading: formatted,
                    body: format!("Decimal: {n}\nHex: 0x{n:X}\nBinary: 0b{n:b}\nOctal: 0o{n:o}"),
                    meta: vec![],
                },
                actions: vec![ActionSpec {
                    id: "copy".into(),
                    label: "Copy Result".into(),
                    shortcut: "Enter".into(),
                    closes_launcher: true,
                }],
            });
        }
    }

    // Split numeric prefix + source unit, e.g. "10 km" or "10km"
    let split_idx = lhs
        .char_indices()
        .find(|(_, c)| c.is_ascii_alphabetic())
        .map(|(i, _)| i)?;
    let num_part = lhs[..split_idx].trim();
    let src_unit = lhs[split_idx..].trim();
    let val = eval_expr(num_part).ok()?;
    let converted = convert_unit(val, src_unit, target)?;
    let formatted = format!("{} {}", format_num(converted), target);

    Some(SearchItem {
        id: format!("calc:{formatted}"),
        provider_id: "calc",
        badge: "UNIT",
        title: format!("= {formatted}"),
        subtitle: format!("{val} {src_unit} -> {target}"),
        icon: IconSource::Glyph("󰃬".into()),
        copy_value: Some(format_num(converted)),
        payload: format_num(converted),
        score: 1040,
        preview: PreviewContent::Text {
            heading: formatted,
            body: format!("{val} {src_unit} = {} {target}", format_num(converted)),
            meta: vec![],
        },
        actions: vec![ActionSpec {
            id: "copy".into(),
            label: "Copy Number".into(),
            shortcut: "Enter".into(),
            closes_launcher: true,
        }],
    })
}

fn convert_unit(val: f64, from: &str, to: &str) -> Option<f64> {
    // Temperature
    match (from, to) {
        ("c" | "celsius", "f" | "fahrenheit") => return Some(val * 9.0 / 5.0 + 32.0),
        ("f" | "fahrenheit", "c" | "celsius") => return Some((val - 32.0) * 5.0 / 9.0),
        ("c" | "celsius", "k" | "kelvin") => return Some(val + 273.15),
        ("k" | "kelvin", "c" | "celsius") => return Some(val - 273.15),
        _ => {}
    }

    // Length -> meters
    let len_factor = |u: &str| -> Option<f64> {
        match u {
            "mm" => Some(0.001),
            "cm" => Some(0.01),
            "m" => Some(1.0),
            "km" => Some(1000.0),
            "in" | "inch" | "inches" => Some(0.0254),
            "ft" | "foot" | "feet" => Some(0.3048),
            "yd" => Some(0.9144),
            "mi" | "mile" | "miles" => Some(1609.344),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (len_factor(from), len_factor(to)) {
        return Some(val * a / b);
    }

    // Weight -> grams
    let mass_factor = |u: &str| -> Option<f64> {
        match u {
            "mg" => Some(0.001),
            "g" => Some(1.0),
            "kg" => Some(1000.0),
            "oz" => Some(28.349523125),
            "lb" | "lbs" => Some(453.59237),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (mass_factor(from), mass_factor(to)) {
        return Some(val * a / b);
    }

    // Data -> bytes
    let data_factor = |u: &str| -> Option<f64> {
        match u {
            "b" | "bytes" => Some(1.0),
            "kb" => Some(1_000.0),
            "mb" => Some(1_000_000.0),
            "gb" => Some(1_000_000_000.0),
            "tb" => Some(1_000_000_000_000.0),
            "kib" => Some(1024.0),
            "mib" => Some(1024.0 * 1024.0),
            "gib" => Some(1024.0 * 1024.0 * 1024.0),
            "tib" => Some(1024.0 * 1024.0 * 1024.0 * 1024.0),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (data_factor(from), data_factor(to)) {
        return Some(val * a / b);
    }

    // Angles
    match (from, to) {
        ("deg", "rad") => Some(val * PI / 180.0),
        ("rad", "deg") => Some(val * 180.0 / PI),
        _ => None,
    }
}

pub fn format_num(v: f64) -> String {
    if !v.is_finite() {
        return "NaN".into();
    }
    if (v - v.round()).abs() < 1e-10 && v.abs() < 1e15 {
        return format!("{}", v.round() as i64);
    }
    let s = format!("{v:.8}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn execute_calc(payload: &str, action: &str) -> Result<ExecOutcome, String> {
    if action == "copy_rgb" && payload.starts_with('#') {
        let (r, g, b) = hex_to_rgb(payload);
        return Ok(ExecOutcome::CopyText(format!("rgb({r}, {g}, {b})")));
    }
    Ok(ExecOutcome::CopyText(payload.to_string()))
}

// --- Pure Rust recursive-descent math parser ---

#[derive(Debug, Clone)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(char),
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let mut toks = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '0' && i + 1 < chars.len() && matches!(chars[i + 1], 'x' | 'X' | 'b' | 'B' | 'o' | 'O') {
            let radix = match chars[i + 1] {
                'x' | 'X' => 16,
                'b' | 'B' => 2,
                _ => 8,
            };
            i += 2;
            let start = i;
            while i < chars.len() && (chars[i].is_digit(radix) || chars[i] == '_') {
                i += 1;
            }
            let digits: String = chars[start..i].iter().filter(|&&x| x != '_').collect();
            let v = u64::from_str_radix(&digits, radix).map_err(|e| e.to_string())?;
            toks.push(Tok::Num(v as f64));
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == '_') {
                i += 1;
            }
            let raw: String = chars[start..i].iter().filter(|&&x| x != '_').collect();
            let v: f64 = raw.parse().map_err(|_| "invalid number".to_string())?;
            toks.push(Tok::Num(v));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            toks.push(Tok::Ident(ident.to_ascii_lowercase()));
            continue;
        }
        match c {
            '+' | '-' | '*' | '/' | '%' | '^' => toks.push(Tok::Op(c)),
            '(' => toks.push(Tok::LParen),
            ')' => toks.push(Tok::RParen),
            _ => return Err(format!("unexpected char '{c}'")),
        }
        i += 1;
    }
    Ok(toks)
}

pub fn eval_expr(s: &str) -> Result<f64, String> {
    let toks = tokenize(s)?;
    if toks.is_empty() {
        return Err("empty".into());
    }
    let mut pos = 0;
    let val = parse_add(&toks, &mut pos)?;
    if pos != toks.len() {
        return Err("unexpected trailing tokens".into());
    }
    Ok(val)
}

fn parse_add(toks: &[Tok], pos: &mut usize) -> Result<f64, String> {
    let mut v = parse_mul(toks, pos)?;
    while *pos < toks.len() {
        match toks[*pos] {
            Tok::Op('+') => {
                *pos += 1;
                v += parse_mul(toks, pos)?;
            }
            Tok::Op('-') => {
                *pos += 1;
                v -= parse_mul(toks, pos)?;
            }
            _ => break,
        }
    }
    Ok(v)
}

fn parse_mul(toks: &[Tok], pos: &mut usize) -> Result<f64, String> {
    let mut v = parse_pow(toks, pos)?;
    while *pos < toks.len() {
        match toks[*pos] {
            Tok::Op('*') => {
                *pos += 1;
                v *= parse_pow(toks, pos)?;
            }
            Tok::Op('/') => {
                *pos += 1;
                let d = parse_pow(toks, pos)?;
                v /= d;
            }
            Tok::Op('%') => {
                *pos += 1;
                let d = parse_pow(toks, pos)?;
                v %= d;
            }
            _ => break,
        }
    }
    Ok(v)
}

fn parse_pow(toks: &[Tok], pos: &mut usize) -> Result<f64, String> {
    let base = parse_unary(toks, pos)?;
    if *pos < toks.len() {
        if let Tok::Op('^') = toks[*pos] {
            *pos += 1;
            let exp = parse_pow(toks, pos)?;
            return Ok(base.powf(exp));
        }
    }
    Ok(base)
}

fn parse_unary(toks: &[Tok], pos: &mut usize) -> Result<f64, String> {
    if *pos < toks.len() {
        match toks[*pos] {
            Tok::Op('-') => {
                *pos += 1;
                return Ok(-parse_unary(toks, pos)?);
            }
            Tok::Op('+') => {
                *pos += 1;
                return parse_unary(toks, pos);
            }
            _ => {}
        }
    }
    parse_primary(toks, pos)
}

fn parse_primary(toks: &[Tok], pos: &mut usize) -> Result<f64, String> {
    if *pos >= toks.len() {
        return Err("unexpected end".into());
    }
    match &toks[*pos] {
        Tok::Num(n) => {
            *pos += 1;
            if *pos < toks.len() {
                if let Tok::Op('%') = toks[*pos] {
                    // Check if followed by nothing or + / - / ) -> percent literal
                    if *pos + 1 == toks.len()
                        || matches!(toks[*pos + 1], Tok::Op('+') | Tok::Op('-') | Tok::RParen)
                    {
                        *pos += 1;
                        return Ok(*n / 100.0);
                    }
                }
            }
            Ok(*n)
        }
        Tok::LParen => {
            *pos += 1;
            let v = parse_add(toks, pos)?;
            match toks.get(*pos) {
                Some(Tok::RParen) => {
                    *pos += 1;
                    Ok(v)
                }
                _ => Err("missing ')'".into()),
            }
        }
        Tok::Ident(name) => {
            let name = name.clone();
            *pos += 1;
            if matches!(toks.get(*pos), Some(Tok::LParen)) {
                *pos += 1;
                let arg = parse_add(toks, pos)?;
                if !matches!(toks.get(*pos), Some(Tok::RParen)) {
                    return Err("missing ')' after fn arg".into());
                }
                *pos += 1;
                match name.as_str() {
                    "sqrt" => Ok(arg.sqrt()),
                    "sin" => Ok(arg.sin()),
                    "cos" => Ok(arg.cos()),
                    "tan" => Ok(arg.tan()),
                    "ln" => Ok(arg.ln()),
                    "log" | "log10" => Ok(arg.log10()),
                    "log2" => Ok(arg.log2()),
                    "abs" => Ok(arg.abs()),
                    "floor" => Ok(arg.floor()),
                    "ceil" => Ok(arg.ceil()),
                    "round" => Ok(arg.round()),
                    _ => Err(format!("unknown fn {name}")),
                }
            } else {
                match name.as_str() {
                    "pi" => Ok(PI),
                    "e" => Ok(E),
                    _ => Err(format!("unknown ident {name}")),
                }
            }
        }
        _ => Err("unexpected token".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_and_conversions_work() {
        assert_eq!(format_num(eval_expr("2^10 * 3.5").unwrap()), "3584");
        assert_eq!(format_num(eval_expr("sqrt(144) + 0x10").unwrap()), "28");
        assert!(!query_calc("0xff to dec", false).is_empty());
        assert!(!query_calc("#cba6f7", false).is_empty());
        assert!(!query_calc("10 km to mi", false).is_empty());
    }
}
