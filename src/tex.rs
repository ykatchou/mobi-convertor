//! Découpage de formules LaTeX trop larges pour l'écran d'une liseuse.

const RELATIONS: &[&str] = &[
    "=", "<", ">", "\\le", "\\leq", "\\leqslant", "\\ge", "\\geq", "\\geqslant", "\\in", "\\sim",
    "\\approx", "\\equiv", "\\to", "\\rightarrow", "\\longrightarrow", "\\Rightarrow", "\\implies",
    "\\Longrightarrow", "\\iff", "\\Leftrightarrow", "\\subset", "\\subseteq", "\\propto", "\\ll",
    "\\gg", "\\coloneqq", "\\lesssim", "\\gtrsim", "\\mapsto", "\\neq", "\\ne", "\\cong",
    "\\simeq", "\\preceq", "\\succeq", "\\leftarrow",
];
const BINARIES: &[&str] = &[
    "+", "-", "\\pm", "\\mp", "\\cdot", "\\times", "\\cup", "\\cap", "\\wedge", "\\vee", "\\land",
    "\\lor", "\\oplus", "\\otimes",
];

/// Uniformise les particularités du LaTeX produit par LaTeXML.
pub fn normalize(tex: &str) -> String {
    let mut s = tex.replace("%\n", "").replace('\n', " ");
    for pos in ["[]", "[c]", "[t]", "[b]"] {
        s = s.replace(&format!("\\begin{{array}}{pos}"), "\\begin{array}");
    }
    let mut s = s.trim();
    while let Some(rest) = s.strip_prefix("\\displaystyle") {
        if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            break;
        }
        s = rest.trim_start();
    }
    s.to_string()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// Grand blanc (`\quad`) : sépare deux énoncés, la meilleure coupure possible.
    Gap,
    Relation,
    Separator,
    Binary,
}

#[derive(Debug)]
struct Break {
    /// Fin de la ligne si l'on coupe ici, et début de la suivante.
    end: usize,
    start: usize,
    kind: Kind,
    /// La coupure tombe entre parenthèses : dernier recours.
    nested: bool,
}

fn tokens(s: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c.is_whitespace() {
            continue;
        }
        let mut end = i + c.len_utf8();
        if c == '\\'
            && let Some(&(j, n)) = it.peek() {
                it.next();
                end = j + n.len_utf8();
                while n.is_ascii_alphabetic() {
                    match it.peek() {
                        Some(&(j, a)) if a.is_ascii_alphabetic() => {
                            it.next();
                            end = j + 1;
                        }
                        _ => break,
                    }
                }
            }
        out.push((i, &s[i..end]));
    }
    out
}

/// `after` : couper après l'opérateur (formule dans le texte) plutôt qu'avant (hors-texte).
fn breaks(s: &str, after: bool) -> Vec<Break> {
    let toks = tokens(s);
    let (mut hard, mut paren) = (0i32, 0i32);
    let mut out = Vec::new();
    for (k, &(pos, t)) in toks.iter().enumerate() {
        let prev = if k > 0 { toks[k - 1].1 } else { "" };
        match t {
            "{" | "\\left" | "\\begin" => hard += 1,
            "}" | "\\right" | "\\end" => hard -= 1,
            "(" | "[" | "\\{" | "\\lbrace" | "\\langle" => paren += 1,
            ")" | "]" | "\\}" | "\\rbrace" | "\\rangle" => paren = (paren - 1).max(0),
            _ => {}
        }
        if hard != 0 || k == 0 || ["^", "_", "\\not", "\\left", "\\right"].contains(&prev) {
            continue;
        }
        let next = toks.get(k + 1).map_or("", |t| t.1);
        let after_rel = RELATIONS.contains(&prev) || prev == ":";
        let end = pos + t.len();
        let kind = if RELATIONS.contains(&t) || (t == ":" && next == "=") {
            let ok = if after { !RELATIONS.contains(&next) && t != ":" } else { !after_rel };
            ok.then_some(Kind::Relation)
        } else if BINARIES.contains(&t) {
            let unary = after_rel
                || BINARIES.contains(&prev)
                || ["(", "[", "\\{", ",", "\\bigl", "\\bigr", "&"].contains(&prev);
            (!unary).then_some(Kind::Binary)
        } else if matches!(t, "\\quad" | "\\qquad") {
            Some(Kind::Gap)
        } else if matches!(t, "," | ";") {
            Some(Kind::Separator)
        } else {
            None
        };
        let Some(kind) = kind else { continue };
        if kind == Kind::Gap {
            if !s[end..].trim().is_empty() {
                out.push(Break { end: pos, start: end, kind, nested: paren > 0 });
            }
            continue;
        }
        let at = if after || kind == Kind::Separator { end } else { pos };
        if s[at..].trim().is_empty() {
            continue;
        }
        out.push(Break { end: at, start: at, kind, nested: paren > 0 });
    }
    out
}

/// Coupe `s` en morceaux d'au plus `max` em lorsque c'est possible.
/// On ne coupe entre parenthèses que ce qui dépasse la largeur de ligne `line`.
/// `width` renvoie `None` si un fragment n'est pas affichable seul.
pub fn split(s: &str, max: f64, line: f64, after: bool, width: impl Fn(&str) -> Option<f64>) -> Vec<String> {
    let brks = breaks(s, after);
    let mut parts = Vec::new();
    let mut from = 0;
    let mut lead = "";
    let piece = |lead: &str, a: usize, b: &Break| {
        let tail = if after && b.kind == Kind::Binary { "{}" } else { "" };
        format!("{lead}{}{tail}", s[a..b.end].trim())
    };
    loop {
        let rest = format!("{lead}{}", s[from..].trim());
        let rest_width = width(&rest);
        if rest_width.is_none_or(|w| w <= max) {
            parts.push(rest);
            return parts;
        }
        let cands: Vec<(&Break, f64)> = brks
            .iter()
            .filter(|b| b.end > from && (!b.nested || rest_width.is_some_and(|w| w > line)))
            .filter_map(|b| Some((b, width(&piece(lead, from, b))?)))
            .collect();
        let fits = |b: &(&Break, f64)| b.1 <= max;
        // Un grand blanc, une relation bien placée, puis la coupure la plus longue, hors parenthèses si possible.
        let best = cands
            .iter().rfind(|c| fits(c) && !c.0.nested && c.0.kind == Kind::Gap && c.1 >= 0.2 * max)
            .or_else(|| {
                let good = |c: &&(&Break, f64)| fits(c) && !c.0.nested && c.0.kind == Kind::Relation && c.1 >= 0.35 * max;
                cands.iter().rfind(good)
            })
            .or_else(|| cands.iter().rfind(|c| fits(c) && !c.0.nested && c.1 >= 0.2 * max))
            .or_else(|| cands.iter().rfind(|c| fits(c) && c.1 >= 0.35 * max))
            .or_else(|| cands.iter().find(|c| !fits(c)));
        let Some(&(b, _)) = best else {
            parts.push(rest);
            return parts;
        };
        parts.push(piece(lead, from, b));
        from = b.start;
        lead = if !after && b.kind == Kind::Binary { "{}" } else { "" };
    }
}

/// Remplace `\\left…\\right` par des délimiteurs de taille fixe, entre lesquels on peut couper.
pub fn unfence(s: &str) -> String {
    let tall = ["\\frac", "\\sum", "\\prod", "\\int", "\\begin"].iter().any(|t| s.contains(t));
    let size = if tall { "\\Bigg" } else { "\\big" };
    let mut out = String::new();
    let mut last = 0;
    let toks = tokens(s);
    for (k, &(pos, t)) in toks.iter().enumerate() {
        let suffix = match t {
            "\\left" => "l",
            "\\right" => "r",
            "\\middle" => "",
            _ => continue,
        };
        out.push_str(&s[last..pos]);
        last = pos + t.len();
        match toks.get(k + 1) {
            // Délimiteur vide.
            Some(&(p, ".")) => last = p + 1,
            _ => out.push_str(&format!("{size}{suffix}")),
        }
    }
    out + &s[last..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Option<f64> {
        Some(s.chars().filter(|c| !c.is_whitespace()).count() as f64)
    }

    #[test]
    fn short_formula_is_untouched() {
        assert_eq!(split("a = b + c", 20.0, 20.0, false, w), ["a = b + c"]);
    }

    #[test]
    fn display_breaks_before_relations() {
        assert_eq!(split("aaaa = bbbb = cccc", 10.0, 10.0, false, w), ["aaaa = bbbb", "= cccc"]);
    }

    #[test]
    fn prefers_wide_gaps() {
        assert_eq!(split("aaaa = b, \\qquad c = d", 9.0, 9.0, false, |s| w(&s.replace("\\qquad", ""))), ["aaaa = b,", "c = d"]);
    }

    #[test]
    fn inline_breaks_after_operators() {
        assert_eq!(split("aaaa = bbbb = cccc", 10.0, 10.0, true, w), ["aaaa = bbbb =", "cccc"]);
        assert_eq!(split("aaaa + bbbb", 8.0, 8.0, true, w), ["aaaa +{}", "bbbb"]);
    }

    #[test]
    fn never_breaks_inside_groups() {
        for s in split("\\frac{a=b}{c=d} = \\left( x = y \\right) + z_{i=1}", 4.0, 4.0, false, w) {
            assert_eq!(s.matches('{').count(), s.matches('}').count(), "{s}");
            assert_eq!(s.matches("\\left").count(), s.matches("\\right").count(), "{s}");
        }
    }

    #[test]
    fn keeps_colon_equals_together() {
        assert_eq!(split("aaaaa := bbbbb", 8.0, 8.0, false, w), ["aaaaa", ":= bbbbb"]);
        assert_eq!(split("aaaaa := bbbbb", 8.0, 8.0, true, w), ["aaaaa :=", "bbbbb"]);
    }

    #[test]
    fn unfences_only_delimiters() {
        assert_eq!(unfence("\\left(a\\right. \\leftarrow b"), "\\bigl(a \\leftarrow b");
        assert_eq!(unfence("\\left[\\frac{a}{b}\\right]"), "\\Biggl[\\frac{a}{b}\\Biggr]");
    }

    #[test]
    fn normalizes_latexml_quirks() {
        assert_eq!(normalize("\\displaystyle a%\nb"), "ab");
        assert_eq!(normalize("\\begin{array}[]{l}x\\end{array}"), "\\begin{array}{l}x\\end{array}");
    }
}
